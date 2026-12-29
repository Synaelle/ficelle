// SPDX-License-Identifier: AGPL-3.0-or-later

//! What this build is, for its updates: its version, the lists it reads, the
//! key they are checked with, and the package it came in. A build made for
//! tests takes the first ones from its environment.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::Channel;
use crate::portable::PORTABLE;

/// How this build was installed, and so how it is updated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Package {
    /// By the Windows installer, which runs again.
    Installer,
    /// The exe that is not installed: its release page has the next one.
    Portable,
    /// One file, which is replaced.
    AppImage,
    /// The Arch package, which pacman installs.
    Pacman,
    /// Any other package, the system updates it.
    System,
}

/// The program as it was started. Read once: on Linux it has another name
/// after an update replaced its file.
pub fn program() -> Option<&'static Path> {
    static PROGRAM: LazyLock<Option<PathBuf>> = LazyLock::new(|| std::env::current_exe().ok());
    PROGRAM.as_deref()
}

/// The AppImage this runs from.
pub fn appimage() -> Option<PathBuf> {
    std::env::var_os("APPIMAGE")
        .filter(|_| cfg!(target_os = "linux"))
        .map(PathBuf::from)
}

/// How this build was installed. A Flatpak is never an AppImage, even when
/// `APPIMAGE` came in from the environment of what started it: its files are
/// read-only. Nor is the Arch package, for the same reason.
pub fn package() -> Package {
    static PACKAGE: LazyLock<Package> = LazyLock::new(|| {
        if cfg!(windows) {
            return if PORTABLE {
                Package::Portable
            } else {
                Package::Installer
            };
        }
        if program().is_some_and(|program| installed_by_pacman(program, Path::new("/"))) {
            Package::Pacman
        } else if appimage().is_some() && std::env::var_os("FLATPAK_ID").is_none() {
            Package::AppImage
        } else {
            Package::System
        }
    });
    *PACKAGE
}

/// `exe` is the Arch package's program under `root`, its mark beside it.
pub fn installed_by_pacman(exe: &Path, root: &Path) -> bool {
    exe == root.join("usr/bin").join(app_brand::SLUG)
        && root
            .join("usr/lib")
            .join(app_brand::SLUG)
            .join("arch-package")
            .is_file()
}

/// What a test says in place of the build's own. A build for people has the
/// list and the key it was made with, whatever its environment says.
fn given(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .filter(|_| crate::session::tested())
}

/// This build's version.
pub fn version() -> &'static str {
    static VERSION: LazyLock<String> =
        LazyLock::new(|| given("UPDATES_VERSION").unwrap_or_else(|| app_brand::VERSION.to_owned()));
    &VERSION
}

/// Where it stands among releases and nightlies, see [`super::list::rank`].
pub fn build() -> Option<u64> {
    let build = given("UPDATES_BUILD");
    build
        .as_deref()
        .unwrap_or(app_brand::BUILD)
        .parse()
        .ok()
        // the number of a release is in its name
        .filter(|_| given("UPDATES_VERSION").is_none() || build.is_some())
}

/// The minisign public key the files are signed with. Empty: no updates.
pub fn key() -> &'static str {
    static KEY: LazyLock<String> = LazyLock::new(|| {
        given("UPDATES_KEY").unwrap_or_else(|| app_brand::APP_UPDATES_KEY.to_owned())
    });
    &KEY
}

/// The channel's `latest.json`. A test names the folder of both.
pub fn list(channel: Channel) -> String {
    let (name, address) = match channel {
        Channel::Stable => ("stable", app_brand::APP_UPDATES_URL),
        Channel::Nightly => ("nightly", app_brand::APP_NIGHTLY_UPDATES_URL),
    };
    given("UPDATES_FROM").map_or_else(
        || address.to_owned(),
        |from| format!("{from}/{name}/latest.json"),
    )
}

/// The repository's releases, `https://github.com/<owner>/<repo>/releases`,
/// from the address of an update list.
pub fn releases_in(url: &str) -> &str {
    url.find("/releases/")
        .map_or(url, |at| &url[..at + "/releases".len()])
}

/// The GitHub page of `version`'s release, in the repository the update
/// lists are in. `version` is one that ranked: digits, dots and a beta's
/// number, nothing that could change the address.
pub fn release_page(version: &str) -> String {
    format!(
        "{}/tag/v{}",
        releases_in(app_brand::APP_UPDATES_URL),
        super::list::clean(version)
    )
}
