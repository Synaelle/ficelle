// SPDX-License-Identifier: AGPL-3.0-or-later

use std::time::Duration;

use app_core::store::NewNote;
use gpui_kit::TestAppContext;
use tempfile::TempDir;

use super::*;
use crate::session::Notes;
use crate::settings::{self, prefs};
use crate::{look, quick_note};

/// The app as it starts, on notes of its own.
fn app(cx: &mut TestAppContext) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().to_owned();
    cx.update(|cx| {
        settings::init(None, cx);
        look::add_fonts(cx);
        gpui_kit::init(cx);
        look::apply(cx);
        crate::hub::init(Some(data), cx);
        crate::updates::init(cx);
        watch(cx);
        quick_note::watch(cx);
    });
    dir
}

fn settle(cx: &mut TestAppContext) {
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(4));
    cx.run_until_parked();
}

fn notes(cx: &mut TestAppContext) -> Notes {
    cx.update(|cx| hub(cx).read(cx).notes()).unwrap()
}

fn note(notes: &Notes, title: &str, body: &str) -> NoteId {
    let new = NewNote {
        title: title.into(),
        body: body.into(),
        ..NewNote::default()
    };
    notes.with(|s| s.store.create_note(&new)).unwrap().id
}

fn count(cx: &mut TestAppContext) -> usize {
    cx.update(|cx| cx.windows().len())
}

/// The notes in sight, by window.
fn shown(cx: &mut TestAppContext) -> Vec<NoteId> {
    cx.update(|cx| {
        let shown = &cx.default_global::<Open>().shown;
        shown.values().filter_map(|(_, note)| *note).collect()
    })
}

#[gpui_kit::test]
fn a_note_is_open_in_one_window(cx: &mut TestAppContext) {
    let _dir = app(cx);
    cx.update(|cx| started(&["ficelle".into()], Path::new("."), cx));
    settle(cx);
    assert_eq!(count(cx), 1);
    let notes = notes(cx);
    let (one, two) = (note(&notes, "One", "see [[Two]]"), note(&notes, "Two", ""));
    cx.update(|cx| note_window(one, "One".into(), cx));
    settle(cx);
    assert_eq!((count(cx), shown(cx)), (2, vec![one]));
    // asked for again, in either way, it is not opened twice
    cx.update(|cx| note_window(one, "One".into(), cx));
    cx.update(|cx| show_note(one, cx));
    settle(cx);
    assert_eq!((count(cx), shown(cx)), (2, vec![one]));
    cx.update(|cx| show_note(two, cx));
    settle(cx);
    // twice at once
    cx.update(|cx| {
        main_window(cx, |_, _| {});
        note_window(two, "Two".into(), cx);
        note_window(two, "Two".into(), cx);
    });
    settle(cx);
    assert_eq!(count(cx), 2);
    let mut both = shown(cx);
    both.sort_unstable();
    assert_eq!(both, [one, two]);
    // its note gone, the window goes
    notes.with(|s| s.store.trash_note(one)).unwrap();
    cx.update(|cx| hub(cx).update(cx, crate::hub::Hub::changed));
    settle(cx);
    assert_eq!((count(cx), shown(cx)), (1, vec![two]));
}

#[gpui_kit::test]
fn the_windows_of_notes_go_with_the_main_one(cx: &mut TestAppContext) {
    let dir = app(cx);
    cx.update(|cx| started(&["ficelle".into()], Path::new("."), cx));
    settle(cx);
    let notes = notes(cx);
    let one = note(&notes, "One", "");
    cx.update(|cx| note_window(one, "One".into(), cx));
    let file = dir.path().join("a.md");
    std::fs::write(&file, "text").unwrap();
    let named = file.to_string_lossy().into_owned();
    cx.update(|cx| started(&["ficelle".into(), named], Path::new("."), cx));
    settle(cx);
    assert_eq!(count(cx), 3);
    cx.update(|cx| {
        let main = cx.default_global::<Open>().main.unwrap();
        main.update(cx, |_, window, cx| close(window, cx)).unwrap()
    });
    settle(cx);
    // that of the file stays
    assert_eq!(count(cx), 1);
    assert!(!cx.update(on_notes));
}

#[gpui_kit::test]
fn a_file_alone_touches_none_of_the_notes(cx: &mut TestAppContext) {
    let dir = app(cx);
    let file = dir.path().join("a.md");
    std::fs::write(&file, "text").unwrap();
    let named = file.to_string_lossy().into_owned();
    cx.update(|cx| started(&["ficelle".into(), named], Path::new("."), cx));
    settle(cx);
    assert_eq!(count(cx), 1);
    assert!(!dir.path().join("vault").exists());
}

#[gpui_kit::test]
fn nothing_is_drawn_at_rest(cx: &mut TestAppContext) {
    let _dir = app(cx);
    assert!(cx.update(|cx| prefs(cx).animations && skin(cx).lively));
    cx.update(|cx| started(&["ficelle".into()], Path::new("."), cx));
    settle(cx);
    let notes = notes(cx);
    let one = note(&notes, "One", "");
    cx.update(|cx| hub(cx).update(cx, crate::hub::Hub::changed));
    cx.update(|cx| note_window(one, "One".into(), cx));
    cx.update(quick_window);
    settle(cx);
    assert_eq!(count(cx), 3);
    for window in cx.windows() {
        let asked = window
            .update(cx, |_, window, cx| {
                // the last frames asked for, then what still moves: it asks
                // again each time it is drawn
                let mut asked = 0;
                for _ in 0..4 {
                    window.draw(cx).clear(cx);
                    asked = window.simulate_next_frame(cx);
                }
                asked
            })
            .unwrap();
        assert_eq!(asked, 0);
    }
}
