// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where updates come from and how one is put in: the release lists, the
//! checked file, and what takes this program's place with it. All of it
//! waits for the network or the disk, never on the window's thread.

use super::list::{Latest, clean, download, here, latest, newer, offered, older, platform_key};
use super::own::{self, Package};
use super::{Channel, Update, failed};
use crate::session::{self, Failure};

/// How far a download is: the bytes so far, and the size when it is known.
pub type Progress = (u64, Option<u64>);

/// What the updates ask for, which a test answers in its place.
pub trait Source: Send + Sync {
    /// The newest version of the channel's list, downloading nothing. With
    /// `back`, an older one too, whatever notes it reads.
    fn latest(&self, channel: Channel, back: bool) -> Result<Option<Update>, Failure>;

    /// Downloads that version and checks it, an older one only with `back`
    /// and when it reads these notes.
    fn download(
        &self,
        channel: Channel,
        back: bool,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Option<(Update, Vec<u8>)>, Failure>;

    /// Puts the file of `version` in this program's place, `said` told what
    /// pacman says. The app has to leave after it.
    fn install(
        &self,
        file: &[u8],
        version: &str,
        said: &(dyn Fn(&str) + Sync),
    ) -> Result<(), Failure>;
}

/// The real one.
pub struct System;

fn found(latest: &Latest) -> Update {
    let page = (own::package() == Package::Portable).then(|| own::release_page(&latest.version));
    Update {
        version: clean(&latest.version).to_owned(),
        notes: latest.notes.clone(),
        messages: latest.messages.clone(),
        changelog: latest.changelog.clone(),
        page,
        critical: latest.critical,
        older: older(latest, here()),
        same_schema: super::list::same_schema(latest.schema),
    }
}

impl Source for System {
    fn latest(&self, channel: Channel, back: bool) -> Result<Option<Update>, Failure> {
        let list = latest(channel)?;
        let shown = newer(&list, here()) || (back && older(&list, here()));
        Ok(shown.then(|| found(&list)))
    }

    fn download(
        &self,
        channel: Channel,
        back: bool,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Option<(Update, Vec<u8>)>, Failure> {
        let list = latest(channel)?;
        if !offered(&list, here(), back) {
            return Ok(None);
        }
        let Some(file) = list.platforms.get(&platform_key()) else {
            return Ok(None);
        };
        let dir = session::cache_dir().join("updates");
        std::fs::create_dir_all(&dir).map_err(|e| failed("file", e))?;
        let part = dir.join(format!("{}-{}.part", app_brand::SLUG, clean(&list.version)));
        // only this version's download is gone on from
        for entry in std::fs::read_dir(&dir)
            .map_err(|e| failed("file", e))?
            .flatten()
        {
            if entry.path() != part {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        let bytes = download(file, &list.version, &part, &mut |done, total| {
            progress((done, total));
        })?;
        let _ = std::fs::remove_file(&part);
        Ok(Some((found(&list), bytes)))
    }

    /// The installer, silent (no window, no questions), as an update,
    /// starting the app after.
    #[cfg(windows)]
    fn install(
        &self,
        file: &[u8],
        version: &str,
        _: &(dyn Fn(&str) + Sync),
    ) -> Result<(), Failure> {
        use std::process::Command;

        let dir = std::env::temp_dir().join(format!("{}-update", app_brand::SLUG));
        std::fs::create_dir_all(&dir).map_err(|e| failed("file", e))?;
        let setup = dir.join(format!("{}_{version}_setup.exe", app_brand::SLUG));
        std::fs::write(&setup, file).map_err(|e| failed("file", e))?;
        // read back right before it starts: the file checked is the one run
        if std::fs::read(&setup).map_err(|e| failed("file", e))? != file {
            let _ = std::fs::remove_file(&setup);
            return Err(failed(
                "update",
                "the installer changed after it was checked",
            ));
        }
        let args = ["/S", "/UPDATE", "/R", "/ARGS"];
        match Command::new(&setup).args(args).spawn() {
            Ok(_) => Ok(()),
            // an installer that asks for administrator rights only starts
            // through the shell, which shows the prompt
            Err(e) if e.raw_os_error() == Some(740) => {
                use std::os::windows::process::CommandExt;
                const NO_WINDOW: u32 = 0x0800_0000;
                Command::new("cmd")
                    .raw_arg(format!(
                        "/C start \"\" \"{}\" {}",
                        setup.display(),
                        args.join(" ")
                    ))
                    .creation_flags(NO_WINDOW)
                    .spawn()
                    .map_err(|e| failed("update", e))?;
                Ok(())
            }
            Err(e) => Err(failed("update", e)),
        }
    }

    /// The AppImage this runs from, replaced in place: written beside it
    /// first, then renamed over it, which the running app does not mind. The
    /// Arch package is installed by pacman instead.
    #[cfg(not(windows))]
    fn install(
        &self,
        file: &[u8],
        version: &str,
        said: &(dyn Fn(&str) + Sync),
    ) -> Result<(), Failure> {
        if own::package() == Package::Pacman {
            return super::pacman::install(file, version, said);
        }
        let appimage = own::appimage().filter(|_| own::package() == Package::AppImage);
        let Some(current) = appimage else {
            return Err(failed(
                "unsupported",
                "only the AppImage updates itself, a package updates with the system",
            ));
        };
        replace_appimage(&current, file)
    }
}

#[cfg(not(windows))]
pub(super) fn replace_appimage(current: &std::path::Path, file: &[u8]) -> Result<(), Failure> {
    // an AppImage is an ELF program
    if !file.starts_with(b"\x7fELF") {
        return Err(failed("update", "the download is not an AppImage"));
    }
    let name = current
        .file_name()
        .map_or_default(|n| n.to_string_lossy().into_owned());
    let next = current.with_file_name(format!(".{name}.update"));
    let permissions = std::fs::metadata(current)
        .map_err(|e| failed("file", e))?
        .permissions();
    std::fs::write(&next, file)
        .and_then(|()| std::fs::set_permissions(&next, permissions))
        .and_then(|()| std::fs::rename(&next, current))
        .map_err(|e| {
            let _ = std::fs::remove_file(&next);
            failed("file", e)
        })
}
