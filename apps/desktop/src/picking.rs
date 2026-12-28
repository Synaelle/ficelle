// SPDX-License-Identifier: AGPL-3.0-or-later

//! The system's dialogs for choosing files and folders. What the person
//! backs out of is `None`.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use gpui_kit::{App, PathPromptOptions, SharedString, Task};

use crate::session::Failure;

type Picked<T> = Task<Result<Option<T>, Failure>>;

/// What a script answers in place of the person: the paths in the file that
/// `PICKED` names, one a line. An empty file is Cancel.
fn answered() -> Option<Vec<PathBuf>> {
    let file = std::env::var_os("PICKED").filter(|_| cfg!(feature = "driver"))?;
    let lines = std::fs::read_to_string(file).unwrap_or_default();
    Some(lines.lines().map(PathBuf::from).collect())
}

/// The dialog itself did not come up, as on a Linux desktop without portals.
fn no_dialog(err: impl std::fmt::Display) -> Failure {
    Failure::new("unknown", format!("{err:#}"))
}

/// Asks for files to open.
pub fn files(prompt: SharedString, cx: &App) -> Picked<Vec<PathBuf>> {
    paths(prompt, false, true, cx)
}

/// Asks for one file to open.
pub fn file(prompt: SharedString, cx: &App) -> Picked<PathBuf> {
    one(paths(prompt, false, false, cx), cx)
}

/// Asks for a folder.
pub fn folder(prompt: SharedString, cx: &App) -> Picked<PathBuf> {
    one(paths(prompt, true, false, cx), cx)
}

fn one(picked: Picked<Vec<PathBuf>>, cx: &App) -> Picked<PathBuf> {
    cx.spawn(async move |_| Ok(picked.await?.and_then(|paths| paths.into_iter().next())))
}

fn paths(prompt: SharedString, folders: bool, several: bool, cx: &App) -> Picked<Vec<PathBuf>> {
    if let Some(paths) = answered() {
        return Task::ready(Ok(Some(paths).filter(|paths| !paths.is_empty())));
    }
    let picked = cx.prompt_for_paths(PathPromptOptions {
        files: !folders,
        directories: folders,
        multiple: several,
        prompt: Some(prompt),
    });
    cx.spawn(async move |_| match picked.await {
        Ok(picked) => picked.map_err(no_dialog),
        // the app is closing
        Err(_) => Ok(None),
    })
}

/// Asks where to write a new file, named `name` unless the person changes
/// it. The ending of `name` is put back when it was taken away.
pub fn new_file(name: &str, cx: &App) -> Picked<PathBuf> {
    if let Some(paths) = answered() {
        return Task::ready(Ok(paths.into_iter().next()));
    }
    let home = std::env::home_dir().unwrap_or_default();
    let folder = dirs::document_dir()
        .filter(|own| own.is_dir())
        .unwrap_or(home);
    let picked = cx.prompt_for_new_path(&folder, Some(name));
    let ending = Path::new(name).extension().unwrap_or_default().to_owned();
    cx.spawn(async move |_| {
        let Ok(picked) = picked.await else {
            return Ok(None);
        };
        Ok(picked.map_err(no_dialog)?.map(|path| ended(path, &ending)))
    })
}

fn ended(path: PathBuf, ending: &OsStr) -> PathBuf {
    let own = path.extension();
    if own.is_some_and(|own| own.eq_ignore_ascii_case(ending)) {
        return path;
    }
    let mut full = path.clone().into_os_string();
    full.push(".");
    full.push(ending);
    let full = PathBuf::from(full);
    // the system asked whether to write over the other name only
    if full.exists() { path } else { full }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_file_keeps_its_ending() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| ended(dir.path().join(name), "zip".as_ref());
        assert!(at("notes.zip").ends_with("notes.zip"));
        assert!(at("notes.ZIP").ends_with("notes.ZIP"));
        assert!(at("notes v1.2").ends_with("notes v1.2.zip"));
        std::fs::write(dir.path().join("mine.zip"), "").unwrap();
        assert!(at("mine").ends_with("mine"));
    }
}
