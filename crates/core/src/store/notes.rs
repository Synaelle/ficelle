// SPDX-License-Identifier: AGPL-3.0-or-later

//! Creating, editing, moving and listing notes.

use std::cmp::Ordering;

use rusqlite::params;
use serde::Deserialize;

use super::{
    NOTE_COLUMNS, Store, called, clean_text, folders, history, links, load_note, reindex,
    summary_from_row, tags,
};
use crate::error::{Error, Result};
use crate::id::{FolderId, NoteId};
use crate::links::title_key;
use crate::model::{Note, NoteScope, NoteSort, NoteSummary};

/// Fields for a new note. Everything is optional.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NewNote {
    /// Folder, `None` for the top level.
    pub folder_id: Option<FolderId>,
    /// Title.
    pub title: String,
    /// Markdown body.
    pub body: String,
    /// Tag names.
    pub tags: Vec<String>,
    /// Pinned or not.
    pub pinned: bool,
}

/// A content edit. `None` leaves a field as it is.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NoteChange {
    /// New title.
    pub title: Option<String>,
    /// New markdown body.
    pub body: Option<String>,
    /// The title the edit started from. When another device changed the
    /// title since, both edits are merged instead of this one replacing it.
    pub base_title: Option<String>,
    /// The body the edit started from, as [`Self::base_title`].
    pub base_body: Option<String>,
    /// The note may be in the trash: it was open here when another device
    /// put it there, and what was typed meanwhile is kept in it.
    pub in_trash: bool,
}

/// No title and no text, as the trash's blank notes are: spaces, tabs and
/// line breaks alone count as nothing.
fn is_blank(title: &str, body: &str) -> bool {
    let empty = |text: &str| text.trim_matches([' ', '\t', '\n', '\r']).is_empty();
    empty(title) && empty(body)
}

/// The new text of a field: `mine` as is, or merged with what another
/// device wrote since `base`.
fn edited(current: &str, mine: Option<String>, base: Option<&String>) -> Result<String> {
    let Some(mine) = mine else {
        return Ok(current.to_owned());
    };
    let mine = clean_text(&mine);
    match base {
        Some(base) if base != current && mine != current => {
            crate::sync::merge_text(base, current, &mine)
        }
        _ => Ok(mine),
    }
}

impl Store {
    /// Creates a note.
    ///
    /// # Errors
    ///
    /// Fails if the folder does not exist or is in the trash.
    pub fn create_note(&mut self, new: &NewNote) -> Result<Note> {
        let now = self.now();
        let id = NoteId::new();
        let tx = self.conn.transaction()?;
        // a note made in a shared folder is shared with it
        let space = match new.folder_id {
            Some(folder) => {
                folders::require_live(&tx, folder)?;
                folders::space_of(&tx, folder)?
            }
            None => String::new(),
        };
        tx.execute(
            "INSERT INTO notes (id, folder_id, title, body, pinned, created_at, updated_at, space_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, ?7)",
            params![
                id,
                new.folder_id,
                clean_text(&new.title),
                clean_text(&new.body),
                new.pinned,
                now,
                space
            ],
        )?;
        tags::file_note(&tx, id, &new.tags, now)?;
        reindex(&tx, id)?;
        crate::sync::finish(tx, &mut self.docs, self.clock.now())?;
        load_note(&self.conn, id)
    }

    /// Reads one note, including notes in the trash.
    ///
    /// # Errors
    ///
    /// [`Error::NotFound`] if it does not exist.
    pub fn note(&self, id: NoteId) -> Result<Note> {
        load_note(&self.conn, id)
    }

    /// Changes the title and or body. The state before an editing session is
    /// kept in the version history.
    ///
    /// # Errors
    ///
    /// Fails if the note does not exist or is in the trash.
    pub fn update_note(&mut self, id: NoteId, change: NoteChange) -> Result<Note> {
        let now = self.now();
        let tx = self.conn.transaction()?;
        let current = load_note(&tx, id)?;
        if current.trashed_at.is_some() && !change.in_trash {
            return Err(Error::Invalid(
                "restore the note from the trash before editing it".into(),
            ));
        }
        let mine = crate::sync::conflict::Texts {
            title: change
                .title
                .as_deref()
                .map_or_else(|| current.title.clone(), clean_text),
            body: change
                .body
                .as_deref()
                .map_or_else(|| current.body.clone(), clean_text),
        };
        let base = crate::sync::conflict::Texts {
            title: change
                .base_title
                .clone()
                .unwrap_or_else(|| current.title.clone()),
            body: change
                .base_body
                .clone()
                .unwrap_or_else(|| current.body.clone()),
        };
        let title = edited(&current.title, change.title, change.base_title.as_ref())?;
        let body = edited(&current.body, change.body, change.base_body.as_ref())?;
        if title == current.title && body == current.body {
            return Ok(current);
        }
        // another device's edit landed since the editor's text was loaded:
        // the same rule as for changes taken in from a sync
        let theirs = crate::sync::conflict::Texts {
            title: current.title.clone(),
            body: current.body.clone(),
        };
        if theirs != base && crate::sync::conflict::suspicious(&base, &mine, &theirs) {
            let merged = crate::sync::conflict::Texts {
                title: title.clone(),
                body: body.clone(),
            };
            crate::sync::conflict::record_merge(&tx, id, &mine, &theirs, &merged, now)?;
        }
        let saved = history::snapshot_if_new_session(&tx, &current, now)?;
        // the links to the note stay on its title when the new one is empty
        // (being typed) or another note's: they would lead there
        let renamed = title_key(&title) != title_key(&current.title);
        let leaves_links = renamed && !links::is_own_title(&tx, id, &title)?;
        let empties = is_blank(&title, &body) && !is_blank(&current.title, &current.body);
        if !saved && (leaves_links || empties) {
            history::snapshot_before_emptying(&tx, &current, now)?;
        }
        let old_title = links::linked_title(&tx, id, &current.title)?;
        tx.execute(
            "UPDATE notes SET title = ?2, body = ?3, updated_at = ?4 WHERE id = ?1",
            params![id, title, body, now],
        )?;
        reindex(&tx, id)?;
        links::follow_rename(&tx, id, &old_title, &title, now)?;
        crate::sync::finish(tx, &mut self.docs, self.clock.now())?;
        load_note(&self.conn, id)
    }

    /// Pins or unpins a note. Its time stays: a pin is no edit, and "Last
    /// changed" would move the note up for it.
    ///
    /// # Errors
    ///
    /// Fails if the note does not exist.
    pub fn set_pinned(&mut self, id: NoteId, pinned: bool) -> Result<()> {
        let now = self.now();
        let tx = self.conn.transaction()?;
        let changed = tx.execute(
            "UPDATE notes SET pinned = ?2 WHERE id = ?1",
            params![id, pinned],
        )?;
        if changed == 0 {
            return Err(Error::NotFound("note"));
        }
        crate::sync::finish(tx, &mut self.docs, now)
    }

    /// Moves a note to a folder, or to the top level with `None`.
    ///
    /// # Errors
    ///
    /// Fails if the note or folder does not exist, or the folder is in the trash.
    pub fn move_note(&mut self, id: NoteId, folder: Option<FolderId>) -> Result<()> {
        let now = self.now();
        let tx = self.conn.transaction()?;
        if let Some(folder) = folder {
            folders::require_live(&tx, folder)?;
        }
        let changed = tx.execute(
            "UPDATE notes SET folder_id = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, folder, now],
        )?;
        if changed == 0 {
            return Err(Error::NotFound("note"));
        }
        crate::sync::finish(tx, &mut self.docs, self.clock.now())
    }

    /// Lists notes, pinned first, then in the requested order.
    ///
    /// # Errors
    ///
    /// Fails only on database errors.
    pub fn list_notes(&self, scope: NoteScope, sort: NoteSort) -> Result<Vec<NoteSummary>> {
        let order = match sort {
            NoteSort::UpdatedDesc => "updated_at DESC",
            NoteSort::CreatedDesc => "created_at DESC",
            NoteSort::TitleAsc | NoteSort::FolderAsc => "title COLLATE NOCASE ASC, updated_at DESC",
        };
        let (filter, values): (String, Vec<String>) = match scope {
            NoteScope::All => ("trashed_at IS NULL".into(), Vec::new()),
            NoteScope::Folder(None) => (
                "trashed_at IS NULL AND folder_id IS NULL".into(),
                Vec::new(),
            ),
            NoteScope::Folder(Some(folder)) => (
                "trashed_at IS NULL AND folder_id = ?1".into(),
                vec![folder.to_string()],
            ),
            NoteScope::Tag(tag) => {
                let within: Vec<String> = super::tags::ids_within(&self.conn, tag)?
                    .iter()
                    .map(ToString::to_string)
                    .collect();
                let marks = vec!["?"; within.len().max(1)].join(", ");
                (
                    format!(
                        "trashed_at IS NULL AND id IN
                         (SELECT note_id FROM note_tags WHERE tag_id IN ({marks}))"
                    ),
                    if within.is_empty() {
                        vec![String::new()]
                    } else {
                        within
                    },
                )
            }
            NoteScope::Untagged => (
                "trashed_at IS NULL AND id NOT IN (SELECT note_id FROM note_tags)".into(),
                Vec::new(),
            ),
            NoteScope::Trash => ("trashed_at IS NOT NULL".into(), Vec::new()),
        };
        let pinned_first = if scope == NoteScope::Trash {
            ""
        } else {
            "pinned DESC, "
        };
        let sql = format!(
            "SELECT {NOTE_COLUMNS} FROM notes WHERE {filter} ORDER BY {pinned_first}{order}"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows: rusqlite::Result<Vec<NoteSummary>> = stmt
            .query_map(rusqlite::params_from_iter(values), summary_from_row)?
            .collect();
        let mut notes = rows?;
        let mut tagged: std::collections::HashMap<NoteId, Vec<String>> =
            std::collections::HashMap::new();
        let mut stmt = self.conn.prepare(
            "SELECT nt.note_id, t.name FROM note_tags nt JOIN tags t ON t.id = nt.tag_id
             ORDER BY t.name COLLATE NOCASE",
        )?;
        for row in stmt.query_map([], |r| Ok((r.get::<_, NoteId>(0)?, r.get(1)?)))? {
            let (note, name) = row?;
            tagged.entry(note).or_default().push(name);
        }
        for note in &mut notes {
            note.tags = tagged.remove(&note.id).unwrap_or_default();
        }
        // SQLite's NOCASE knows a to z only: É came after Z, and 10 before 2
        if matches!(sort, NoteSort::TitleAsc | NoteSort::FolderAsc) {
            let pinned = !pinned_first.is_empty();
            // a note's first tag is its folder here, no tag comes last
            let folder = |a: &NoteSummary, b: &NoteSummary| match (a.tags.first(), b.tags.first()) {
                _ if sort != NoteSort::FolderAsc => Ordering::Equal,
                (Some(x), Some(y)) => title_order(x, y),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => Ordering::Equal,
            };
            notes.sort_by(|a, b| {
                let pins = if pinned {
                    b.pinned.cmp(&a.pinned)
                } else {
                    Ordering::Equal
                };
                pins.then_with(|| folder(a, b)).then_with(|| {
                    title_order(
                        called(&a.title, &a.first_line),
                        called(&b.title, &b.first_line),
                    )
                })
            });
        }
        Ok(notes)
    }
}

/// Latin letters from U+00C0 (À) to U+017F (ſ), lowercase and without their
/// accents, in that order.
const FOLDED: &str = "aaaaaaaceeeeiiiidnooooo×ouuuuytsaaaaaaaceeeeiiiidnooooo÷ouuuuytyaaaaaaccccccccddddeeeeeeeeeegggggggghhhhiiiiiiiiiiiijjkkkllllllllllnnnnnnnnnoooooooorrrrrrssssssssttttttuuuuuuuuuuuuwwyyyzzzzzzs";

/// Titles as people sort them: case and accents aside, numbers by value.
fn title_order(a: &str, b: &str) -> Ordering {
    let fold = |text: &str| -> Vec<char> {
        text.chars()
            .flat_map(char::to_lowercase)
            .map(|c| {
                let at = u32::from(c);
                (0xC0..0x180)
                    .contains(&at)
                    .then(|| FOLDED.chars().nth((at - 0xC0) as usize))
                    .flatten()
                    .unwrap_or(c)
            })
            .collect()
    };
    // a run of digits from `at`: where it ends, and its value as text
    let number = |text: &[char], mut at: usize| {
        let start = at;
        while at < text.len() && text[at].is_ascii_digit() {
            at += 1;
        }
        let value: String = text[start..at].iter().skip_while(|c| **c == '0').collect();
        (at, value)
    };
    let (left, right) = (fold(a), fold(b));
    let (mut on_left, mut on_right) = (0, 0);
    while on_left < left.len() && on_right < right.len() {
        if left[on_left].is_ascii_digit() && right[on_right].is_ascii_digit() {
            let (left_end, left_value) = number(&left, on_left);
            let (right_end, right_value) = number(&right, on_right);
            let by_value = left_value
                .len()
                .cmp(&right_value.len())
                .then_with(|| left_value.cmp(&right_value));
            if by_value != Ordering::Equal {
                return by_value;
            }
            (on_left, on_right) = (left_end, right_end);
        } else {
            match left[on_left].cmp(&right[on_right]) {
                Ordering::Equal => (on_left, on_right) = (on_left + 1, on_right + 1),
                other => return other,
            }
        }
    }
    (left.len() - on_left).cmp(&(right.len() - on_right))
}

#[cfg(test)]
mod tests {
    use crate::clock::MINUTE;
    use crate::model::{NoteScope, NoteSort};
    use crate::store::test_support::store;
    use crate::store::{NewNote, NoteChange};

    #[test]
    fn titles_sort_with_accents_in_place_and_numbers_by_value() {
        let titles = [
            "zèbre", "Éclair", "abricot", "école", "Banane", "Ålborg", "éte", "Zoo", "10 items",
            "2 items",
        ];
        let mut sorted = titles;
        sorted.sort_by(|a, b| super::title_order(a, b));
        assert_eq!(
            sorted,
            [
                "2 items", "10 items", "abricot", "Ålborg", "Banane", "Éclair", "école", "éte",
                "zèbre", "Zoo"
            ]
        );
    }

    fn titled(title: &str) -> NewNote {
        NewNote {
            title: title.into(),
            ..NewNote::default()
        }
    }

    #[test]
    fn creates_and_reads_back_a_note() {
        let (mut store, _) = store();
        let note = store
            .create_note(&NewNote {
                title: "Tomato trellis plan".into(),
                body: "Six cedar posts\u{2}".into(),
                tags: vec!["garden".into(), "#todo".into()],
                ..NewNote::default()
            })
            .unwrap();
        let read = store.note(note.id).unwrap();
        assert_eq!(read.body, "Six cedar posts");
        assert_eq!(read.tags, vec!["garden", "todo"]);
        assert_eq!(read.created_at, read.updated_at);
    }

    #[test]
    fn update_changes_content_and_time() {
        let (mut store, clock) = store();
        let note = store.create_note(&titled("a")).unwrap();
        clock.advance(MINUTE);
        let updated = store
            .update_note(
                note.id,
                NoteChange {
                    body: Some("new body".into()),
                    ..NoteChange::default()
                },
            )
            .unwrap();
        assert_eq!(updated.title, "a");
        assert_eq!(updated.body, "new body");
        assert_eq!(updated.updated_at, note.updated_at + MINUTE);
    }

    #[test]
    fn pinning_keeps_the_time() {
        let (mut store, clock) = store();
        let note = store.create_note(&titled("a")).unwrap();
        clock.advance(MINUTE);
        store.set_pinned(note.id, true).unwrap();
        let pinned = store.note(note.id).unwrap();
        assert!(pinned.pinned);
        assert_eq!(pinned.updated_at, note.updated_at);
    }

    #[test]
    fn identical_update_is_a_no_op() {
        let (mut store, clock) = store();
        let note = store.create_note(&titled("a")).unwrap();
        clock.advance(MINUTE);
        let same = store
            .update_note(
                note.id,
                NoteChange {
                    title: Some("a".into()),
                    ..NoteChange::default()
                },
            )
            .unwrap();
        assert_eq!(same.updated_at, note.updated_at);
    }

    #[test]
    fn lists_pinned_first_then_by_sort() {
        let (mut store, clock) = store();
        let a = store.create_note(&titled("Banana")).unwrap();
        clock.advance(MINUTE);
        let b = store.create_note(&titled("apple")).unwrap();
        clock.advance(MINUTE);
        let c = store.create_note(&titled("Cherry")).unwrap();
        store.set_pinned(a.id, true).unwrap();

        let ids = |sort| {
            store
                .list_notes(NoteScope::All, sort)
                .unwrap()
                .into_iter()
                .map(|n| n.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(NoteSort::CreatedDesc), vec![a.id, c.id, b.id]);
        assert_eq!(ids(NoteSort::TitleAsc), vec![a.id, b.id, c.id]);
    }

    #[test]
    fn a_note_without_a_title_sorts_by_its_first_line() {
        let (mut store, _clock) = store();
        let cherry = store.create_note(&titled("Cherry")).unwrap();
        let banana = store
            .create_note(&NewNote {
                body: "# banana\n\nand more".into(),
                ..NewNote::default()
            })
            .unwrap();
        let apple = store.create_note(&titled("Apple")).unwrap();
        assert_eq!(banana.first_line, "banana");
        let ids: Vec<_> = store
            .list_notes(NoteScope::All, NoteSort::TitleAsc)
            .unwrap()
            .into_iter()
            .map(|n| n.id)
            .collect();
        assert_eq!(ids, vec![apple.id, banana.id, cherry.id]);
    }

    #[test]
    fn lists_by_folder_then_title_with_untagged_last() {
        let (mut store, _clock) = store();
        let loose = store.create_note(&titled("Alpha")).unwrap();
        let seeds = store.create_note(&titled("Seeds")).unwrap();
        let beds = store.create_note(&titled("beds")).unwrap();
        let bread = store.create_note(&titled("Bread")).unwrap();
        let both = store.create_note(&titled("Zucchini")).unwrap();
        store.set_note_tags(seeds.id, &["Garden".into()]).unwrap();
        store.set_note_tags(beds.id, &["Garden".into()]).unwrap();
        store.set_note_tags(bread.id, &["Kitchen".into()]).unwrap();
        // in two folders: under the first, Garden
        store
            .set_note_tags(both.id, &["Kitchen".into(), "Garden".into()])
            .unwrap();
        let ids: Vec<_> = store
            .list_notes(NoteScope::All, NoteSort::FolderAsc)
            .unwrap()
            .into_iter()
            .map(|n| n.id)
            .collect();
        assert_eq!(ids, vec![beds.id, seeds.id, both.id, bread.id, loose.id]);
    }

    #[test]
    fn folder_scope_and_moves() {
        let (mut store, _) = store();
        let folder = store.create_folder(None, "Garden").unwrap();
        let note = store.create_note(&titled("a")).unwrap();
        assert_eq!(
            store
                .list_notes(NoteScope::Folder(None), NoteSort::default())
                .unwrap()
                .len(),
            1
        );
        store.move_note(note.id, Some(folder.id)).unwrap();
        assert!(
            store
                .list_notes(NoteScope::Folder(None), NoteSort::default())
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            store
                .list_notes(NoteScope::Folder(Some(folder.id)), NoteSort::default())
                .unwrap()[0]
                .id,
            note.id
        );
    }

    #[test]
    fn unknown_note_is_not_found() {
        let (mut store, _) = store();
        assert!(store.set_pinned(crate::id::NoteId::new(), true).is_err());
    }

    /// The note list of a vault the size of a busy phone's, debug build:
    /// `cargo test -p app-core list_of_3000 -- --ignored --nocapture`.
    #[test]
    #[ignore = "measurement, run by hand"]
    fn list_of_3000_notes_timed() {
        let (mut store, _) = store();
        let words = [
            "garden", "tomato", "meeting", "budget", "train", "letter", "recipe",
        ];
        let sentence = |i: usize| {
            let mut s: Vec<&str> = (0..11).map(|k| words[(i * 7 + k) % words.len()]).collect();
            s.push(".");
            s.join(" ")
        };
        let para = |i: usize| {
            (0..5)
                .map(|k| sentence(i + k))
                .collect::<Vec<_>>()
                .join(" ")
        };
        for i in 0..3000 {
            let long = i % 12 == 5;
            let body = if long {
                (0..60)
                    .map(|k| {
                        format!(
                            "## Part {k}\n\n{}\n\n- {}\n- {}",
                            para(i + k),
                            sentence(k),
                            sentence(i)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n\n")
            } else {
                format!(
                    "{}\n\n- [ ] {}\n- [x] {}\n\n{}",
                    para(i),
                    sentence(i),
                    sentence(i + 1),
                    para(i + 2)
                )
            };
            store
                .create_note(&NewNote {
                    title: format!("Note {i}"),
                    body,
                    ..NewNote::default()
                })
                .unwrap();
        }
        for _ in 0..3 {
            let t = std::time::Instant::now();
            let notes = store
                .list_notes(NoteScope::All, NoteSort::UpdatedDesc)
                .unwrap();
            println!("{} notes listed in {:?}", notes.len(), t.elapsed());
        }
    }
}
