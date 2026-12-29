// SPDX-License-Identifier: AGPL-3.0-or-later

//! How the desktop knows the app on Linux. Wayland has no window icons: a
//! compositor shows the icon of the desktop entry named like the window's app
//! id. The AppImage installs nothing, so it writes that entry and its icons
//! itself, in the user's own folders. The Arch package installs the entry
//! under the same name, and removes the one an AppImage left, which would
//! come first and start the AppImage.

use std::fs;
use std::path::{Path, PathBuf};

use crate::updates::{appimage, by_pacman};

/// When running as an AppImage, its desktop entry and icons, written again
/// only when they change (the AppImage moved, a new icon). Before the first
/// window: the desktop looks its icon up once, when it maps.
pub fn integrate() {
    let Some(data) = data_home() else {
        return;
    };
    let Some(appimage) = appimage() else {
        if by_pacman() {
            remove_appimage_entry(&data);
        }
        return;
    };
    // every size the AppImage carries, sharp in a taskbar or a dock
    if let Some(dir) = std::env::var_os("APPDIR") {
        copy_bundled_icons(&PathBuf::from(dir), &data);
    }
    write_if_changed(
        &data
            .join("applications")
            .join(format!("{}.desktop", app_brand::IDENTIFIER)),
        desktop_entry(&appimage).as_bytes(),
    );
}

/// `usr/share/icons/hicolor/<size>/apps/<slug>.png` inside the AppImage, under
/// the app id in the user's icons.
fn copy_bundled_icons(appdir: &Path, data: &Path) {
    let Ok(sizes) = fs::read_dir(appdir.join("usr/share/icons/hicolor")) else {
        return;
    };
    for size in sizes.flatten() {
        let Ok(png) = fs::read(size.path().join(format!("apps/{}.png", app_brand::SLUG))) else {
            continue;
        };
        write_if_changed(
            &data.join(format!(
                "icons/hicolor/{}/apps/{}.png",
                size.file_name().to_string_lossy(),
                app_brand::IDENTIFIER
            )),
            &png,
        );
    }
}

fn data_home() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| Some(std::env::home_dir()?.join(".local/share")))
}

fn desktop_entry(appimage: &Path) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName={name}\nExec={exec} %F\nIcon={id}\nStartupWMClass={id}\nTerminal=false\nCategories=Office;Utility;\nMimeType=text/markdown;text/x-markdown;text/plain;\n",
        name = app_brand::DISPLAY_NAME,
        exec = quote_exec(&appimage.to_string_lossy()),
        id = app_brand::IDENTIFIER,
    )
}

/// A path as one argument of `Exec`, quoted the way the desktop entry
/// specification asks.
fn quote_exec(path: &str) -> String {
    let mut out = String::from("\"");
    for c in path.chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    // `%` starts a field code, even inside quotes
    out.replace('%', "%%")
}

/// The entry and icons an AppImage wrote under `data`: only an entry this
/// file wrote, whose `Exec` is a quoted path, never one the person made.
fn remove_appimage_entry(data: &Path) {
    let entry = data
        .join("applications")
        .join(format!("{}.desktop", app_brand::IDENTIFIER));
    let ours = fs::read_to_string(&entry).is_ok_and(|text| {
        text.lines().any(|line| line.starts_with("Exec=\""))
            && text.contains(&format!("StartupWMClass={}\n", app_brand::IDENTIFIER))
    });
    if !ours {
        return;
    }
    let _ = fs::remove_file(&entry);
    let Ok(sizes) = fs::read_dir(data.join("icons/hicolor")) else {
        return;
    };
    for size in sizes.flatten() {
        let _ = fs::remove_file(
            size.path()
                .join(format!("apps/{}.png", app_brand::IDENTIFIER)),
        );
    }
}

/// Best effort: a desktop entry that cannot be written only costs the icon.
fn write_if_changed(path: &Path, bytes: &[u8]) {
    if fs::read(path).is_ok_and(|old| old == bytes) {
        return;
    }
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(path, bytes);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_paths_are_quoted() {
        assert_eq!(
            quote_exec("/home/a/Ficelle.AppImage"),
            "\"/home/a/Ficelle.AppImage\""
        );
        assert_eq!(quote_exec("/x/a b$c\"d"), "\"/x/a b\\$c\\\"d\"");
        assert_eq!(quote_exec("/x/100%"), "\"/x/100%%\"");
    }

    #[test]
    fn the_appimage_entry_goes_and_others_stay() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        let entry = data
            .join("applications")
            .join(format!("{}.desktop", app_brand::IDENTIFIER));
        let icon = data.join(format!(
            "icons/hicolor/128x128/apps/{}.png",
            app_brand::IDENTIFIER
        ));
        let other = data.join("icons/hicolor/128x128/apps/other.png");
        write_if_changed(&icon, b"png");
        write_if_changed(&other, b"png");
        // one the person wrote stays, with the icons
        write_if_changed(&entry, b"[Desktop Entry]\nExec=ficelle\n");
        remove_appimage_entry(data);
        assert!(entry.exists() && icon.exists());
        write_if_changed(
            &entry,
            desktop_entry(Path::new("/opt/F.AppImage")).as_bytes(),
        );
        remove_appimage_entry(data);
        assert!(!entry.exists() && !icon.exists() && other.exists());
    }

    #[test]
    fn the_icons_of_the_appimage_go_under_the_app_id() {
        let dir = tempfile::tempdir().unwrap();
        let (appdir, data) = (dir.path().join("app"), dir.path().join("data"));
        let icon = format!("apps/{}.png", app_brand::SLUG);
        write_if_changed(
            &appdir.join("usr/share/icons/hicolor/256x256").join(icon),
            b"png",
        );
        copy_bundled_icons(&appdir, &data);
        let icon = format!("apps/{}.png", app_brand::IDENTIFIER);
        let copied = data.join("icons/hicolor/256x256").join(icon);
        assert_eq!(fs::read(copied).unwrap(), b"png");
    }

    #[test]
    fn entry_names_the_app_id() {
        let entry = desktop_entry(Path::new("/opt/F.AppImage"));
        assert!(entry.contains(&format!("StartupWMClass={}\n", app_brand::IDENTIFIER)));
        assert!(entry.contains(&format!("Icon={}\n", app_brand::IDENTIFIER)));
    }
}
