// SPDX-License-Identifier: AGPL-3.0-or-later

//! The portable Windows exe: everything it keeps is in a folder beside the
//! exe, so that it moves with it. Windows Hello and the PIN stay with the
//! computer they were set on, elsewhere the password opens the notes. It does
//! not update itself, it says when a newer one is out.

use std::path::PathBuf;

/// This build is the portable exe: `APP_PORTABLE` was set as it was built.
pub const PORTABLE: bool = cfg!(windows) && option_env!("APP_PORTABLE").is_some();

/// The folder beside a portable exe, made when it is not there. `None` where
/// it cannot be written in: the system's folders are better than no notes.
pub fn beside_exe() -> Option<PathBuf> {
    if !PORTABLE {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    let dir = exe
        .parent()?
        .join(format!("{} data", app_brand::DISPLAY_NAME));
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}
