// SPDX-License-Identifier: AGPL-3.0-or-later

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use app_core::id::NoteId;
use app_core::store::{NewNote, NoteChange};
use gpui_kit::{AppContext, Entity, TestAppContext};
use tempfile::TempDir;

use super::attachments::Source;
use super::saving::{RETRY_AFTER, SAVE_AFTER};
use super::{Undo, Workspace, WorkspaceEvent};
use crate::session::{Notes, open};
use crate::settings::{self, Scope};
use crate::text::t;

struct Desk {
    workspace: Entity<Workspace>,
    notes: Notes,
    said: Rc<RefCell<Vec<WorkspaceEvent>>>,
    dir: TempDir,
}

/// A workspace on notes of its own.
fn desk(cx: &mut TestAppContext) -> Desk {
    let dir = tempfile::tempdir().unwrap();
    let notes = open(dir.path()).unwrap();
    cx.update(|cx| settings::init(None, cx));
    let workspace = cx.new(|cx| Workspace::new(notes.clone(), None, cx));
    let said = Rc::new(RefCell::new(Vec::new()));
    let heard = said.clone();
    cx.update(|cx| {
        cx.subscribe(&workspace, move |_, event: &WorkspaceEvent, _| {
            heard.borrow_mut().push(event.clone());
        })
        .detach();
    });
    Desk {
        workspace,
        notes,
        said,
        dir,
    }
}

impl Desk {
    fn note(&self, title: &str, body: &str, folder: Option<&str>) -> NoteId {
        let new = NewNote {
            title: title.into(),
            body: body.into(),
            tags: folder.map(str::to_owned).into_iter().collect(),
            ..NewNote::default()
        };
        self.notes.with(|s| s.store.create_note(&new)).unwrap().id
    }

    fn stored(&self, id: NoteId) -> (String, String) {
        let note = self.notes.with(|s| s.store.note(id)).unwrap();
        (note.title, note.body)
    }

    fn tag(&self, name: &str) -> app_core::id::TagId {
        let tags = self.notes.with(|s| s.store.list_tags()).unwrap();
        tags.iter().find(|tag| tag.name == name).unwrap().id
    }

    fn there(&self, id: NoteId) -> bool {
        self.notes.with(|s| s.store.note(id)).is_ok()
    }

    /// What another device or window did to a note.
    fn elsewhere(&self, id: NoteId, body: &str) {
        let change = NoteChange {
            body: Some(body.into()),
            ..NoteChange::default()
        };
        self.notes
            .with(|s| s.store.update_note(id, change))
            .unwrap();
    }

    fn open_id(&self, cx: &TestAppContext) -> Option<NoteId> {
        self.workspace
            .read_with(cx, |w, _| w.current.as_ref().map(|note| note.id))
    }

    fn toasts(&self) -> Vec<String> {
        let said = self.said.borrow();
        said.iter()
            .filter_map(|event| match event {
                WorkspaceEvent::Toast(toast) => Some(toast.text.to_string()),
                _ => None,
            })
            .collect()
    }
}

/// `act!(desk, cx, |w, cx| ...)` on the workspace.
macro_rules! act {
    ($desk:expr, $cx:expr, $run:expr) => {
        $desk.workspace.update($cx, $run)
    };
}

fn wait(cx: &mut TestAppContext, time: Duration) {
    cx.executor().advance_clock(time);
    cx.run_until_parked();
}

// --- blank notes

#[gpui_kit::test]
fn a_new_note_left_empty_is_gone_once_another_is_opened(cx: &mut TestAppContext) {
    let desk = desk(cx);
    let other = desk.note("Seeds", "", None);
    act!(desk, cx, |w, cx| w.create("", cx));
    let blank = desk.open_id(cx).unwrap();
    act!(desk, cx, |w, cx| w.open(Some(other), cx));
    assert!(!desk.there(blank));
    act!(desk, cx, |w, cx| w.create("", cx));
    let blank = desk.open_id(cx).unwrap();
    act!(desk, cx, |w, cx| w.create("", cx));
    assert!(!desk.there(blank));
    let blank = desk.open_id(cx).unwrap();
    act!(desk, cx, |w, cx| w.open(None, cx));
    assert!(!desk.there(blank));
}

#[gpui_kit::test]
fn a_note_with_a_title_or_a_text_or_a_pin_is_kept(cx: &mut TestAppContext) {
    let desk = desk(cx);
    for typed in ["title", "text", "pin"] {
        act!(desk, cx, |w, cx| w.create("", cx));
        let id = desk.open_id(cx).unwrap();
        act!(desk, cx, |w, cx| {
            match typed {
                "title" => w.edit_title("Seeds", cx),
                "text" => w.edit_body("beans", cx),
                _ => w.set_pinned(id, true, cx),
            }
            w.open(None, cx);
        });
        assert!(desk.there(id), "{typed}");
    }
}

#[gpui_kit::test]
fn opening_the_same_blank_note_again_keeps_it(cx: &mut TestAppContext) {
    let desk = desk(cx);
    act!(desk, cx, |w, cx| w.create("", cx));
    let id = desk.open_id(cx).unwrap();
    act!(desk, cx, |w, cx| w.open(Some(id), cx));
    assert!(desk.there(id));
    assert_eq!(desk.open_id(cx), Some(id));
}

// --- saving

#[gpui_kit::test]
fn typing_is_saved_after_a_pause(cx: &mut TestAppContext) {
    let desk = desk(cx);
    let id = desk.note("Seeds", "beans", None);
    act!(desk, cx, |w, cx| w.open(Some(id), cx));
    act!(desk, cx, |w, cx| w.edit_body("beans, peas", cx));
    wait(cx, SAVE_AFTER / 2);
    assert_eq!(desk.stored(id).1, "beans");
    assert!(desk.workspace.read_with(cx, |w, _| w.dirty));
    wait(cx, SAVE_AFTER);
    assert_eq!(desk.stored(id).1, "beans, peas");
    assert!(!desk.workspace.read_with(cx, |w, _| w.dirty));
}

#[gpui_kit::test]
fn typing_without_a_pause_is_saved_while_it_goes_on(cx: &mut TestAppContext) {
    let desk = desk(cx);
    let id = desk.note("Seeds", "", None);
    act!(desk, cx, |w, cx| w.open(Some(id), cx));
    let mut text = String::new();
    for _ in 0..12 {
        text.push('a');
        let typed = text.clone();
        act!(desk, cx, |w, cx| w.edit_body(&typed, cx));
        wait(cx, SAVE_AFTER / 4);
    }
    assert!(!desk.stored(id).1.is_empty());
    wait(cx, SAVE_AFTER * 3);
    assert_eq!(desk.stored(id).1, text);
}

#[gpui_kit::test]
fn what_is_typed_is_saved_when_the_note_is_left(cx: &mut TestAppContext) {
    let desk = desk(cx);
    let (one, two) = (desk.note("One", "", None), desk.note("Two", "", None));
    act!(desk, cx, |w, cx| {
        w.open(Some(one), cx);
        w.edit_body("first", cx);
        w.edit_title("First", cx);
        w.open(Some(two), cx);
        w.edit_body("second", cx);
        w.set_scope(Scope::Untagged, cx);
    });
    assert_eq!(desk.stored(one), ("First".into(), "first".into()));
    assert_eq!(desk.stored(two).1, "second");
}

/// A save goes to another thread: whatever happens before it is done, the
/// note has every key once.
#[gpui_kit::test]
fn a_save_on_its_way_is_finished_before_the_note_is_left(cx: &mut TestAppContext) {
    let desk = desk(cx);
    let (one, two) = (desk.note("One", "", None), desk.note("Two", "", None));
    act!(desk, cx, |w, cx| {
        w.open(Some(one), cx);
        w.edit_body("a", cx);
        w.begin_save(cx);
        assert!(w.saving.is_some());
        w.edit_body("ab", cx);
        w.open(Some(two), cx);
        assert!(w.saving.is_none());
        assert!(!w.dirty);
    });
    assert_eq!(desk.stored(one).1, "ab");
    cx.run_until_parked();
    assert_eq!(desk.stored(one).1, "ab");
    assert_eq!(desk.open_id(cx), Some(two));
    assert_eq!(desk.stored(two).1, "");
}

#[gpui_kit::test]
fn keys_typed_during_a_save_are_saved_after_it(cx: &mut TestAppContext) {
    let desk = desk(cx);
    let id = desk.note("One", "", None);
    act!(desk, cx, |w, cx| {
        w.open(Some(id), cx);
        w.edit_body("a", cx);
        w.begin_save(cx);
        w.edit_body("ab", cx);
    });
    cx.run_until_parked();
    assert_eq!(desk.stored(id).1, "a");
    assert!(desk.workspace.read_with(cx, |w, _| w.dirty));
    wait(cx, SAVE_AFTER);
    assert_eq!(desk.stored(id).1, "ab");
    assert!(!desk.workspace.read_with(cx, |w, _| w.dirty));
}

#[gpui_kit::test]
fn an_edit_made_elsewhere_is_merged_once(cx: &mut TestAppContext) {
    let desk = desk(cx);
    let id = desk.note("One", "alpha\n\nbravo", None);
    act!(desk, cx, |w, cx| w.open(Some(id), cx));
    desk.elsewhere(id, "alpha\n\nbravo\n\ncharlie");
    act!(desk, cx, |w, cx| {
        w.edit_body("alpha one\n\nbravo", cx);
        w.flush(cx);
    });
    assert_eq!(desk.stored(id).1, "alpha one\n\nbravo\n\ncharlie");
    act!(desk, cx, |w, cx| {
        w.edit_body("alpha one two\n\nbravo", cx);
        w.flush(cx);
    });
    assert_eq!(desk.stored(id).1, "alpha one two\n\nbravo\n\ncharlie");
}

#[gpui_kit::test]
fn a_title_saved_leaves_the_start_of_the_text_alone(cx: &mut TestAppContext) {
    let desk = desk(cx);
    let id = desk.note("One", "alpha", None);
    act!(desk, cx, |w, cx| w.open(Some(id), cx));
    desk.elsewhere(id, "alpha\n\nbravo");
    act!(desk, cx, |w, cx| {
        w.edit_title("Two", cx);
        w.flush(cx);
        w.edit_body("alpha!", cx);
        w.flush(cx);
    });
    assert_eq!(desk.stored(id), ("Two".into(), "alpha!\n\nbravo".into()));
}

/// The database refuses to be written in while `run` goes on.
fn refused(desk: &Desk, run: impl FnOnce()) {
    let path = desk.dir.path().join("vault").join("notes.db");
    let other = rusqlite_lock::Lock::take(&path);
    run();
    drop(other);
}

/// Another program that holds the database.
mod rusqlite_lock {
    use std::path::Path;

    use app_core::db;

    pub struct Lock(
        #[expect(dead_code, reason = "it lets go when it is dropped")] Box<dyn std::any::Any>,
    );

    impl Lock {
        pub fn take(path: &Path) -> Self {
            let conn = db::open_existing(path, None).unwrap();
            conn.execute_batch("BEGIN EXCLUSIVE").unwrap();
            Self(Box::new(conn))
        }
    }
}

#[gpui_kit::test]
fn a_save_that_fails_keeps_the_note_open_and_is_tried_again(cx: &mut TestAppContext) {
    let desk = desk(cx);
    let (one, two) = (desk.note("One", "", None), desk.note("Two", "", None));
    act!(desk, cx, |w, cx| {
        w.open(Some(one), cx);
        w.edit_body("kept", cx);
    });
    refused(&desk, || {
        act!(desk, cx, |w, cx| w.open(Some(two), cx));
        desk.workspace.read_with(cx, |w, _| {
            assert!(w.unsaved && w.dirty);
            let error = w.error.as_ref().unwrap();
            assert!(error.code.as_ref().unwrap().starts_with("SAVE-"));
        });
        assert_eq!(desk.open_id(cx), Some(one));
        // typing goes on meanwhile
        act!(desk, cx, |w, cx| w.edit_title("First", cx));
    });
    wait(cx, RETRY_AFTER);
    assert_eq!(desk.stored(one), ("First".into(), "kept".into()));
    desk.workspace.read_with(cx, |w, _| {
        assert!(!w.unsaved && !w.dirty);
        assert_eq!(w.error, None);
    });
}

#[gpui_kit::test]
fn a_note_deleted_for_good_while_typed_in_goes_on_as_a_new_one(cx: &mut TestAppContext) {
    let desk = desk(cx);
    let id = desk.note("One", "text", Some("Garden"));
    act!(desk, cx, |w, cx| w.open(Some(id), cx));
    desk.notes.with(|s| s.store.trash_note(id)).unwrap();
    desk.notes.with(|s| s.store.purge_note(id)).unwrap();
    act!(desk, cx, |w, cx| {
        w.edit_body("text and more", cx);
        w.flush(cx);
    });
    let kept = desk.open_id(cx).unwrap();
    assert_ne!(kept, id);
    assert_eq!(desk.stored(kept), ("One".into(), "text and more".into()));
    assert_eq!(desk.toasts().len(), 1);
    act!(desk, cx, |w, cx| {
        w.edit_body("text and more still", cx);
        w.flush(cx);
    });
    assert_eq!(desk.stored(kept).1, "text and more still");
}

#[gpui_kit::test]
fn typing_in_a_note_trashed_elsewhere_stays_in_it(cx: &mut TestAppContext) {
    let desk = desk(cx);
    let id = desk.note("One", "text", None);
    act!(desk, cx, |w, cx| w.open(Some(id), cx));
    desk.notes.with(|s| s.store.trash_note(id)).unwrap();
    act!(desk, cx, |w, cx| {
        w.edit_body("text and more", cx);
        w.flush(cx);
        assert!(w.current.as_ref().unwrap().trashed_at.is_some());
        w.restore(id, cx);
        assert!(w.current.as_ref().unwrap().trashed_at.is_none());
    });
    assert_eq!(desk.stored(id).1, "text and more");
}

// --- an untitled note with a file

#[gpui_kit::test]
fn an_untitled_note_takes_the_name_of_its_file_once_left(cx: &mut TestAppContext) {
    let desk = desk(cx);
    for (asked, title) in [(true, "receipt"), (false, "")] {
        cx.update(|cx| settings::change(cx, |prefs| prefs.name_from_attachment = asked));
        act!(desk, cx, |w, cx| w.create("", cx));
        let id = desk.open_id(cx).unwrap();
        let source = Source::Bytes {
            name: "receipt.pdf".into(),
            mime: "application/pdf",
            bytes: b"pdf".to_vec(),
        };
        let attached = act!(desk, cx, |w, cx| w.attach(id, vec![source], cx));
        cx.run_until_parked();
        drop(attached);
        act!(desk, cx, |w, cx| w.open(None, cx));
        assert_eq!(desk.stored(id).0, title);
    }
}

#[gpui_kit::test]
fn a_copy_of_a_note_has_its_files(cx: &mut TestAppContext) {
    let desk = desk(cx);
    let id = desk.note("One", "![a](attachments/a.png)", Some("Garden"));
    let source = Source::Bytes {
        name: "a.png".into(),
        mime: "image/png",
        bytes: b"png".to_vec(),
    };
    act!(desk, cx, |w, cx| w.attach(id, vec![source], cx)).detach();
    cx.run_until_parked();
    act!(desk, cx, |w, cx| w.duplicate(id, cx));
    let copy = desk.open_id(cx).unwrap();
    assert_ne!(copy, id);
    assert_eq!(
        desk.stored(copy),
        ("One (copy)".into(), "![a](attachments/a.png)".into())
    );
    act!(desk, cx, |w, cx| {
        let files = w.files_of(copy, cx);
        assert_eq!(files.len(), 1);
        assert!(files[0].here && files[0].file.file_name == "a.png");
        assert_eq!(w.current.as_ref().unwrap().tags, ["Garden"]);
    });
}

// --- the list and the search

#[gpui_kit::test]
fn a_result_picked_moves_the_list_to_its_folder(cx: &mut TestAppContext) {
    let desk = desk(cx);
    let deep = desk.note("Beans", "climbing", Some("Garden/Seeds"));
    let alone = desk.note("Peas", "climbing too", None);
    act!(desk, cx, |w, cx| {
        w.refresh(cx);
        w.search("climb", cx);
    });
    cx.run_until_parked();
    desk.workspace
        .read_with(cx, |w, _| assert_eq!(w.hits.as_ref().unwrap().len(), 2));
    act!(desk, cx, |w, cx| w.open_found(deep, cx));
    desk.workspace.read_with(cx, |w, _| {
        assert_eq!(w.shown_folder().unwrap().name, "Garden/Seeds");
        assert!(w.hits.is_none() && w.query.is_empty());
    });
    act!(desk, cx, |w, cx| w.open_found(alone, cx));
    desk.workspace
        .read_with(cx, |w, _| assert_eq!(w.scope, Scope::Untagged));
    assert_eq!(desk.open_id(cx), Some(alone));
}

#[gpui_kit::test]
fn a_search_says_when_there_is_more_than_it_lists(cx: &mut TestAppContext) {
    let desk = desk(cx);
    for n in 0..=super::search::SEARCH_LIMIT {
        desk.note(&format!("Row {n}"), "beans", None);
    }
    act!(desk, cx, |w, cx| w.search("beans", cx));
    cx.run_until_parked();
    desk.workspace.read_with(cx, |w, _| {
        assert_eq!(w.hits.as_ref().unwrap().len(), super::search::SEARCH_LIMIT);
        assert!(w.more_hits);
    });
}

#[gpui_kit::test]
fn a_search_looks_only_in_the_folder_shown_when_asked_to(cx: &mut TestAppContext) {
    let desk = desk(cx);
    let own = desk.note("Beans", "climbing", Some("Garden"));
    desk.note("Peas", "climbing", None);
    cx.update(|cx| settings::change(cx, |prefs| prefs.scoped_search = true));
    act!(desk, cx, |w, cx| {
        w.refresh(cx);
        let id = w.tags[0].id;
        w.set_scope(Scope::Tag { id }, cx);
        w.search("climbing", cx);
    });
    cx.run_until_parked();
    desk.workspace.read_with(cx, |w, _| {
        let found: Vec<_> = w.hits.as_ref().unwrap().iter().map(|h| h.note_id).collect();
        assert_eq!(found, [own]);
    });
}

#[gpui_kit::test]
fn the_answer_of_an_older_search_is_not_shown(cx: &mut TestAppContext) {
    let desk = desk(cx);
    desk.note("Beans", "", None);
    act!(desk, cx, |w, cx| {
        w.search("beans", cx);
        w.search("", cx);
    });
    cx.run_until_parked();
    desk.workspace
        .read_with(cx, |w, _| assert!(w.hits.is_none()));
}

// --- folders

#[gpui_kit::test]
fn folders_move_with_what_is_in_them(cx: &mut TestAppContext) {
    let desk = desk(cx);
    let id = desk.note("Beans", "", Some("Garden/Seeds"));
    act!(desk, cx, |w, cx| {
        w.create_folder("Home", cx);
        w.open(Some(id), cx);
        w.move_folder("Garden", "Home", cx);
        assert_eq!(w.current.as_ref().unwrap().tags, ["Home/Garden/Seeds"]);
        // in itself, or where it is: nothing
        w.move_folder("Home", "Home/Garden", cx);
        w.move_folder("Home/Garden", "home", cx);
        assert_eq!(w.current.as_ref().unwrap().tags, ["Home/Garden/Seeds"]);
        assert_eq!(w.error, None);
        w.move_folder("Home/Garden", "", cx);
        assert_eq!(w.current.as_ref().unwrap().tags, ["Garden/Seeds"]);
    });
}

#[gpui_kit::test]
fn a_folder_comes_before_those_in_it(cx: &mut TestAppContext) {
    let desk = desk(cx);
    act!(desk, cx, |w, cx| {
        for path in ["Garden shed", "Garden/Seeds/Beans", "garden/Pots", "Attic"] {
            w.create_folder(path, cx);
        }
        let names: Vec<_> = w.tags.iter().map(|tag| tag.name.to_lowercase()).collect();
        let wanted = [
            "attic",
            "garden",
            "garden/pots",
            "garden/seeds",
            "garden/seeds/beans",
            "garden shed",
        ];
        assert_eq!(names, wanted);
    });
}

#[gpui_kit::test]
fn a_folder_deleted_while_shown_gives_way_to_the_notes_in_none(cx: &mut TestAppContext) {
    let desk = desk(cx);
    let id = desk.note("Beans", "", Some("Garden"));
    act!(desk, cx, |w, cx| {
        w.refresh(cx);
        let folder = w.tags[0].id;
        w.set_scope(Scope::Tag { id: folder }, cx);
        w.delete_folder(folder, cx);
        assert_eq!(w.scope, Scope::Untagged);
        assert_eq!(w.notes.len(), 1);
        w.move_note(id, Some("Kitchen"), cx);
        assert_eq!(w.tags[0].name, "Kitchen");
        assert!(w.notes.is_empty());
    });
}

#[gpui_kit::test]
fn a_folder_inside_itself_is_refused_in_plain_words(cx: &mut TestAppContext) {
    let desk = desk(cx);
    act!(desk, cx, |w, cx| {
        w.create_folder("Garden", cx);
        let id = w.tags[0].id;
        w.rename_folder(id, "Garden/Garden", cx);
        let error = w.error.as_ref().unwrap();
        assert!(error.reason.starts_with("A folder cannot go inside itself"));
    });
}

// --- the trash

#[gpui_kit::test]
fn a_note_sent_to_the_trash_comes_back_open_on_undo(cx: &mut TestAppContext) {
    let desk = desk(cx);
    let id = desk.note("Beans", "", None);
    act!(desk, cx, |w, cx| {
        w.open(Some(id), cx);
        w.edit_body("climbing", cx);
        w.trash(id, cx);
        assert!(w.current.is_none());
        w.set_scope(Scope::Trash, cx);
        assert_eq!(w.notes.len(), 1);
        w.undo_trash(
            Undo {
                note: id,
                open: true,
            },
            cx,
        );
        assert!(w.notes.is_empty());
    });
    assert_eq!(desk.open_id(cx), Some(id));
    assert_eq!(desk.stored(id).1, "climbing");
    assert_eq!(desk.toasts(), [t("note.trashed").as_ref()]);
}

#[gpui_kit::test]
fn an_open_note_deleted_for_good_is_not_saved_again(cx: &mut TestAppContext) {
    let desk = desk(cx);
    let id = desk.note("Beans", "", None);
    desk.notes.with(|s| s.store.trash_note(id)).unwrap();
    act!(desk, cx, |w, cx| {
        w.open(Some(id), cx);
        w.edit_body("climbing", cx);
        w.empty_trash(cx);
        assert!(w.current.is_none());
        w.flush(cx);
    });
    wait(cx, SAVE_AFTER * 3);
    assert!(!desk.there(id));
    assert!(desk.toasts().is_empty());
    desk.workspace
        .read_with(cx, |w, _| assert_eq!(w.error, None));
}

// --- links

#[gpui_kit::test]
fn back_goes_through_the_notes_the_links_came_from(cx: &mut TestAppContext) {
    let desk = desk(cx);
    let one = desk.note("One", "[[Two]]", None);
    let two = desk.note("Two", "[[Three]]", None);
    let three = desk.note("Three", "", None);
    act!(desk, cx, |w, cx| {
        w.open(Some(one), cx);
        assert!(w.open_by_title("Two", "", cx));
        assert!(w.open_by_title("three", "", cx));
        assert!(!w.open_by_title("Nowhere", "", cx));
        assert_eq!(w.trail, [one, two]);
        w.back(cx);
    });
    assert_eq!(desk.open_id(cx), Some(two));
    act!(desk, cx, super::Workspace::back);
    assert_eq!(desk.open_id(cx), Some(one));
    act!(desk, cx, |w, cx| {
        w.open_by_title("Three", "", cx);
        w.open(Some(three), cx);
        w.open(Some(two), cx);
        assert!(w.trail.is_empty());
    });
}

// --- opening

#[gpui_kit::test]
fn the_app_opens_on_the_last_note_only_when_asked(cx: &mut TestAppContext) {
    let desk = desk(cx);
    let id = desk.note("Beans", "", Some("Garden"));
    act!(desk, cx, |w, cx| {
        w.refresh(cx);
        let folder = w.tags[0].id;
        w.set_scope(Scope::Tag { id: folder }, cx);
        w.open(Some(id), cx);
    });
    for asked in [false, true] {
        cx.update(|cx| settings::change(cx, |prefs| prefs.open_last_note = asked));
        let again = cx.new(|cx| Workspace::new(desk.notes.clone(), None, cx));
        again.read_with(cx, |w, _| {
            assert_eq!(w.current.is_some(), asked);
            assert_eq!(w.shown_folder().is_some(), asked);
        });
    }
}

#[gpui_kit::test]
fn files_that_are_not_markdown_leave_the_open_blank_note(cx: &mut TestAppContext) {
    let desk = desk(cx);
    act!(desk, cx, |w, cx| {
        w.create("", cx);
        w.import(&[PathBuf::from("photo.png")], cx);
    });
    assert!(desk.there(desk.open_id(cx).unwrap()));
    assert_eq!(desk.toasts().len(), 1);
}

#[gpui_kit::test]
fn markdown_files_become_notes_in_the_folder_shown(cx: &mut TestAppContext) {
    let desk = desk(cx);
    let file = desk.dir.path().join("Order.md");
    std::fs::write(&file, "---\ntags: [Wood]\n---\ncedar").unwrap();
    let bad = desk.dir.path().join("Bad.md");
    std::fs::write(&bad, [0xff, 0xfe, 0x00]).unwrap();
    act!(desk, cx, |w, cx| {
        w.create_folder("Garden", cx);
        let id = w.tags[0].id;
        w.set_scope(Scope::Tag { id }, cx);
        w.import(&[bad, file], cx);
        let note = w.current.as_ref().unwrap();
        assert_eq!(
            (note.title.as_str(), note.body.as_str()),
            ("Order", "Tags: Wood\n\ncedar")
        );
        assert_eq!(note.tags, ["Garden"]);
        assert_eq!(w.notes.len(), 1);
        assert!(w.error.is_some());
    });
}

// --- other windows and other devices

/// The open note follows, as with a device paired.
fn following(cx: &mut TestAppContext, body: &str) -> (Desk, NoteId) {
    let desk = desk(cx);
    let id = desk.note("Beans", body, Some("Garden"));
    act!(desk, cx, |w, cx| {
        w.follows = true;
        w.open(Some(id), cx);
    });
    (desk, id)
}

fn shown(desk: &Desk, cx: &TestAppContext) -> String {
    desk.workspace.read_with(cx, |w, _| {
        w.current.as_ref().map(|note| note.body.clone()).unwrap()
    })
}

#[gpui_kit::test]
fn an_edit_of_another_device_shows_in_the_open_note(cx: &mut TestAppContext) {
    let (desk, id) = following(cx, "alpha\n\nbravo");
    desk.elsewhere(id, "alpha\n\nbravo\n\ncharlie");
    act!(desk, cx, Workspace::changed_elsewhere);
    assert_eq!(shown(&desk, cx), "alpha\n\nbravo\n\ncharlie");
    assert!(desk.said.borrow().contains(&WorkspaceEvent::Merged));
    // what is typed after it is the change of that text
    act!(desk, cx, |w, cx| {
        w.edit_body("alpha one\n\nbravo\n\ncharlie", cx);
        w.flush(cx);
    });
    assert_eq!(desk.stored(id).1, "alpha one\n\nbravo\n\ncharlie");
}

#[gpui_kit::test]
fn what_is_typed_is_saved_before_the_note_follows(cx: &mut TestAppContext) {
    let (desk, id) = following(cx, "alpha\n\nbravo");
    act!(desk, cx, |w, cx| w.edit_body("alpha one\n\nbravo", cx));
    desk.elsewhere(id, "alpha\n\nbravo\n\ncharlie");
    act!(desk, cx, Workspace::changed_elsewhere);
    assert_eq!(shown(&desk, cx), "alpha one\n\nbravo\n\ncharlie");
    assert_eq!(desk.stored(id).1, "alpha one\n\nbravo\n\ncharlie");
}

#[gpui_kit::test]
fn a_merge_made_by_a_save_shows_once_nothing_more_is_typed(cx: &mut TestAppContext) {
    let (desk, id) = following(cx, "alpha\n\nbravo");
    desk.elsewhere(id, "alpha\n\nbravo\n\ncharlie");
    act!(desk, cx, |w, cx| w.edit_body("alpha one\n\nbravo", cx));
    wait(cx, SAVE_AFTER);
    assert_eq!(shown(&desk, cx), "alpha one\n\nbravo\n\ncharlie");
    desk.elsewhere(id, "alpha one\n\nbravo\n\ncharlie\n\ndelta");
    act!(desk, cx, |w, cx| {
        w.edit_body("alpha one two\n\nbravo\n\ncharlie", cx);
        w.begin_save(cx);
        w.edit_body("alpha one two three\n\nbravo\n\ncharlie", cx);
    });
    cx.run_until_parked();
    // typed meanwhile: the merge waits for the next save
    assert_eq!(shown(&desk, cx), "alpha one two three\n\nbravo\n\ncharlie");
    wait(cx, SAVE_AFTER);
    let all = "alpha one two three\n\nbravo\n\ncharlie\n\ndelta";
    assert_eq!(desk.stored(id).1, all);
    assert_eq!(shown(&desk, cx), all);
}

#[gpui_kit::test]
fn a_note_that_does_not_follow_stays_as_it_is_shown(cx: &mut TestAppContext) {
    let (desk, id) = following(cx, "alpha\n\nbravo");
    act!(desk, cx, |w, _| w.follows = false);
    desk.elsewhere(id, "alpha\n\nbravo\n\ncharlie");
    act!(desk, cx, Workspace::changed_elsewhere);
    assert_eq!(shown(&desk, cx), "alpha\n\nbravo");
    act!(desk, cx, |w, cx| {
        w.edit_body("alpha one\n\nbravo", cx);
        w.flush(cx);
    });
    assert_eq!(desk.stored(id).1, "alpha one\n\nbravo\n\ncharlie");
    assert_eq!(shown(&desk, cx), "alpha one\n\nbravo");
}

#[gpui_kit::test]
fn a_note_trashed_elsewhere_closes_unless_it_is_typed_in(cx: &mut TestAppContext) {
    let (desk, id) = following(cx, "alpha");
    desk.notes.with(|s| s.store.trash_note(id)).unwrap();
    act!(desk, cx, Workspace::changed_elsewhere);
    assert_eq!(desk.open_id(cx), None);
    assert_eq!(desk.toasts(), [t("note.trashedElsewhere").as_ref()]);
    let other = desk.note("Peas", "", None);
    act!(desk, cx, |w, cx| {
        w.open(Some(other), cx);
        w.edit_body("green", cx);
    });
    desk.notes.with(|s| s.store.trash_note(other)).unwrap();
    act!(desk, cx, Workspace::changed_elsewhere);
    assert_eq!(desk.open_id(cx), Some(other));
    assert_eq!(desk.stored(other).1, "green");
    let trashed = desk.workspace.read_with(cx, |w, _| {
        w.current.as_ref().is_some_and(|n| n.trashed_at.is_some())
    });
    assert!(trashed);
}

#[gpui_kit::test]
fn a_note_deleted_elsewhere_closes_or_goes_on_as_a_new_one(cx: &mut TestAppContext) {
    let (desk, id) = following(cx, "alpha");
    desk.notes.with(|s| s.store.trash_note(id)).unwrap();
    desk.notes.with(|s| s.store.purge_note(id)).unwrap();
    act!(desk, cx, Workspace::changed_elsewhere);
    assert_eq!(desk.open_id(cx), None);
    let other = desk.note("Peas", "", None);
    act!(desk, cx, |w, cx| {
        w.open(Some(other), cx);
        w.edit_body("green", cx);
    });
    desk.notes.with(|s| s.store.trash_note(other)).unwrap();
    desk.notes.with(|s| s.store.purge_note(other)).unwrap();
    act!(desk, cx, Workspace::changed_elsewhere);
    let kept = desk.open_id(cx).unwrap();
    assert_ne!(kept, other);
    assert_eq!(desk.stored(kept), ("Peas".into(), "green".into()));
}

#[gpui_kit::test]
fn the_title_the_folder_and_the_pin_follow(cx: &mut TestAppContext) {
    let (desk, id) = following(cx, "alpha");
    desk.notes
        .with(|s| {
            s.store.set_pinned(id, true)?;
            s.store.set_note_tags(id, &["Work".into()])?;
            let change = NoteChange {
                title: Some("Green beans".into()),
                ..NoteChange::default()
            };
            s.store.update_note(id, change)
        })
        .unwrap();
    act!(desk, cx, Workspace::changed_elsewhere);
    desk.workspace.read_with(cx, |w, _| {
        let note = w.current.as_ref().unwrap();
        assert_eq!(
            (&*note.title, note.pinned, &note.tags[..]),
            ("Green beans", true, &["Work".to_owned()][..])
        );
    });
}

/// The folder shown is another one after a sync: the list goes with it.
#[gpui_kit::test]
fn a_folder_renamed_or_moved_elsewhere_stays_in_view(cx: &mut TestAppContext) {
    for to in ["Yard", "Home/Garden"] {
        let desk = desk(cx);
        desk.note("Beans", "", Some("Garden/Seeds"));
        let garden = desk.tag("Garden/Seeds");
        act!(desk, cx, |w, cx| {
            w.refresh(cx);
            w.set_scope(Scope::Tag { id: garden }, cx);
        });
        // as a sync does it: another folder with another id
        desk.notes
            .with(|s| {
                let id = s
                    .store
                    .list_notes(app_core::model::NoteScope::All, prefs_sort())?[0]
                    .id;
                s.store.set_note_tags(id, &[format!("{to}/Seeds")])?;
                let tags = s.store.list_tags()?;
                let old = tags.iter().find(|tag| tag.name == "Garden").unwrap();
                s.store.delete_tag(old.id)
            })
            .unwrap();
        act!(desk, cx, Workspace::changed_elsewhere);
        cx.run_until_parked();
        let name = desk
            .workspace
            .read_with(cx, |w, _| w.shown_folder().map(|tag| tag.name.clone()));
        assert_eq!(name, Some(format!("{to}/Seeds")));
    }
}

#[gpui_kit::test]
fn a_folder_deleted_elsewhere_leaves_the_notes_in_none(cx: &mut TestAppContext) {
    let desk = desk(cx);
    desk.note("Beans", "", Some("Garden"));
    let garden = desk.tag("Garden");
    act!(desk, cx, |w, cx| {
        w.refresh(cx);
        w.set_scope(Scope::Tag { id: garden }, cx);
    });
    desk.notes.with(|s| s.store.delete_tag(garden)).unwrap();
    act!(desk, cx, Workspace::changed_elsewhere);
    cx.run_until_parked();
    assert_eq!(
        desk.workspace.read_with(cx, |w, _| w.scope),
        Scope::Untagged
    );
}

#[gpui_kit::test]
fn the_list_follows_and_is_not_an_older_one(cx: &mut TestAppContext) {
    let (desk, _) = following(cx, "alpha");
    let titles = |desk: &Desk, cx: &TestAppContext| {
        let titles = desk.workspace.read_with(cx, |w, _| {
            w.notes.iter().map(|n| n.title.clone()).collect::<Vec<_>>()
        });
        titles.join(", ")
    };
    let before = titles(&desk, cx);
    desk.note("Zucchini", "", Some("Yard"));
    act!(desk, cx, Workspace::changed_elsewhere);
    // another list is asked for while that one is read
    act!(desk, cx, |w, cx| w.set_scope(Scope::Trash, cx));
    cx.run_until_parked();
    assert_eq!(titles(&desk, cx), "");
    act!(desk, cx, |w, cx| w.set_scope(Scope::All, cx));
    desk.note("Yam", "", None);
    act!(desk, cx, Workspace::changed_elsewhere);
    act!(desk, cx, Workspace::changed_elsewhere);
    cx.run_until_parked();
    let after = titles(&desk, cx);
    assert!(after.contains("Yam") && after.contains("Zucchini"));
    assert!(after.contains(&before), "{after}");
    let folders = desk.workspace.read_with(cx, |w, _| {
        w.tags
            .iter()
            .map(|tag| tag.name.clone())
            .collect::<Vec<_>>()
    });
    assert_eq!(folders, ["Garden", "Yard"]);
}

fn prefs_sort() -> app_core::model::NoteSort {
    app_core::model::NoteSort::UpdatedDesc
}

// --- the end by an error

#[gpui_kit::test]
fn what_is_typed_is_saved_when_the_app_breaks(cx: &mut TestAppContext) {
    let desk = desk(cx);
    let id = desk.note("Seeds", "beans", None);
    act!(desk, cx, |w, cx| {
        w.open(Some(id), cx);
        w.edit_body("beans and peas", cx);
    });
    assert_eq!(desk.stored(id).1, "beans");
    crate::trouble::save_of(desk.workspace.entity_id().as_u64());
    assert_eq!(desk.stored(id).1, "beans and peas");
    // saved in the usual way after it, nothing is there twice
    wait(cx, SAVE_AFTER);
    assert_eq!(desk.stored(id).1, "beans and peas");
    desk.elsewhere(id, "carrots");
    crate::trouble::save_of(desk.workspace.entity_id().as_u64());
    assert_eq!(desk.stored(id).1, "carrots");
}

#[gpui_kit::test]
fn a_note_in_a_window_of_its_own_leaves_the_last_note_alone(cx: &mut TestAppContext) {
    let desk = desk(cx);
    let (one, two) = (desk.note("One", "", None), desk.note("Two", "", None));
    act!(desk, cx, |w, cx| w.open(Some(one), cx));
    let place = super::Place {
        scope: None,
        note: Some(two),
    };
    let notes = desk.notes.clone();
    let alone = cx.new(|cx| Workspace::of_one(notes, place, cx));
    assert_eq!(alone.read_with(cx, |w, _| w.place().note), Some(two));
    assert_eq!(cx.update(|cx| settings::prefs(cx).last_note), Some(one));
}
