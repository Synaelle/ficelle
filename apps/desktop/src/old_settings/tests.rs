// SPDX-License-Identifier: AGPL-3.0-or-later

use app_core::model::NoteSort;

use super::*;
use crate::settings::{Mode, Prefs, UiSize};
use crate::updates::Channel;

/// Storages made by the web views themselves, small ones.
fn made(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/old-settings")
        .join(name)
}

fn brought(kept: &Kept) -> Prefs {
    let choices = translated(kept).unwrap();
    Prefs::read(&serde_json::to_string(&choices).unwrap())
}

/// What the storage of WebView2 has after four runs: three tables, a log,
/// and a name that was deleted.
#[test]
fn choices_come_out_of_the_windows_storage() {
    let kept = of_the_app(leveldb::read(&made("leveldb")).unwrap());
    assert_eq!(kept["updateSkipped"], "0.9.2");
    assert!(!kept.contains_key("criticalRefused"), "it was deleted");
    let prefs = brought(&kept);
    assert_eq!(prefs.mode, Mode::Light);
    assert_eq!(prefs.ui_size, UiSize::Huge);
    assert_eq!(prefs.language.as_deref(), Some("fr"));
    assert_eq!(prefs.sort, NoteSort::FolderAsc);
    assert_eq!(prefs.arrow, "→");
    assert_eq!(prefs.shortcuts["newNote"], "Ctrl+M");
    assert!(
        (prefs.list_width - 302.).abs() < 0.1,
        "the one written last"
    );
    // Beta, before nightlies replaced it
    assert_eq!(prefs.channel, Channel::Stable);
    assert_eq!(prefs.update_skipped.as_deref(), Some("0.9.2"));
}

#[cfg(not(windows))]
#[test]
fn choices_come_out_of_the_linux_storage() {
    let kept = read(&made("webkit.localstorage")).unwrap();
    let prefs = brought(&kept);
    assert_eq!(prefs.mode, Mode::Light);
    assert_eq!(prefs.arrow, "→");
    assert_eq!(prefs.channel, Channel::Nightly);
    assert!(
        (prefs.list_width - 301.).abs() < 0.1,
        "the one written last"
    );
    assert_eq!(prefs.update_skipped.as_deref(), Some("0.9.0"));
}

fn kept(prefs: &str) -> Kept {
    Kept::from([("prefs".to_owned(), prefs.to_owned())])
}

#[test]
fn what_is_not_known_any_more_is_the_default() {
    let old = r#"{"mode":"system","arrow":"=>","language":"de","sort":"byMood",
        "lineSpacing":"huge","font":"comic","trialFont":"ubuntu","listWidth":300}"#;
    let prefs = brought(&kept(old));
    let default = Prefs::default();
    assert_eq!(prefs.mode, Mode::Dark);
    assert_eq!(prefs.arrow, default.arrow);
    assert_eq!(prefs.language, None);
    assert_eq!(prefs.sort, default.sort);
    assert_eq!(prefs.line_spacing, default.line_spacing);
    assert!((prefs.list_width - 300.).abs() < 0.1, "the others stay");
}

#[test]
fn the_font_a_nightly_tried_stays() {
    let choices = translated(&kept(r#"{"trialFont":"ubuntu"}"#)).unwrap();
    assert_eq!(choices["font"], "ubuntu");
    assert!(!choices.contains_key("trialFont"));
}

#[test]
fn nothing_is_brought_from_nothing() {
    assert!(translated(&Kept::new()).is_none());
    assert!(translated(&kept("not json")).is_none());
    let dir = tempfile::tempdir().unwrap();
    let settings = dir.path().join("settings.json");
    bring(&settings, dir.path(), dir.path());
    assert!(!settings.exists());
}

#[cfg(windows)]
#[test]
fn choices_are_brought_over_once_and_the_storage_stays() {
    let dir = tempfile::tempdir().unwrap();
    let old = dir
        .path()
        .join("webview/EBWebView/Default/Local Storage/leveldb");
    std::fs::create_dir_all(&old).unwrap();
    for file in std::fs::read_dir(made("leveldb")).unwrap() {
        let file = file.unwrap();
        std::fs::copy(file.path(), old.join(file.file_name())).unwrap();
    }
    let settings = dir.path().join("settings.json");
    bring(&settings, dir.path(), Path::new("nowhere"));
    let prefs = Prefs::read(&std::fs::read_to_string(&settings).unwrap());
    assert_eq!(prefs.mode, Mode::Light);
    let left = std::fs::read_dir(&old).unwrap().count();
    assert_eq!(left, std::fs::read_dir(made("leveldb")).unwrap().count());
    // chosen here since
    std::fs::write(&settings, r#"{"mode":"dark"}"#).unwrap();
    bring(&settings, dir.path(), Path::new("nowhere"));
    let prefs = Prefs::read(&std::fs::read_to_string(&settings).unwrap());
    assert_eq!(prefs.mode, Mode::Dark);
}

#[cfg(windows)]
#[test]
fn choices_that_could_not_be_read_come_with_the_next_start() {
    let dir = tempfile::tempdir().unwrap();
    let old = dir
        .path()
        .join("webview/EBWebView/Default/Local Storage/leveldb");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join("000005.ldb"), "not a table").unwrap();
    let settings = dir.path().join("settings.json");
    bring(&settings, dir.path(), Path::new("nowhere"));
    assert!(!settings.exists());
    // the app wrote its own meanwhile
    std::fs::write(&settings, "{}").unwrap();
    for file in std::fs::read_dir(made("leveldb")).unwrap() {
        let file = file.unwrap();
        std::fs::copy(file.path(), old.join(file.file_name())).unwrap();
    }
    bring(&settings, dir.path(), Path::new("nowhere"));
    let prefs = Prefs::read(&std::fs::read_to_string(&settings).unwrap());
    assert_eq!(prefs.mode, Mode::Light);
}
