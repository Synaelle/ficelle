// SPDX-License-Identifier: AGPL-3.0-or-later

//! The folders. One is kept as a tag whose name is its whole path,
//! `Projects/Garden`, and a note is in one.

use std::collections::HashSet;

use app_core::id::{NoteId, TagId};
use app_core::model::Tag;
use gpui_kit::Context;

use super::Workspace;
use crate::session::Failure;
use crate::settings::Scope;
use crate::text::t;

/// What makes two names one folder.
pub fn key(name: &str) -> String {
    name.to_lowercase()
}

/// A folder's own name.
pub fn leaf(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The folder that holds this one, empty at the top.
pub fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

/// How many folders hold this one.
pub fn depth(path: &str) -> usize {
    path.matches('/').count()
}

/// A folder's whole path as it is said, `Projects › Garden`.
pub fn path_said(path: &str) -> String {
    path.replace('/', " › ")
}

/// Whether `path` is `under` or in it.
pub fn within(path: &str, under: &str) -> bool {
    let (path, under) = (key(path), key(under));
    path.strip_prefix(&under)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

impl Workspace {
    pub fn tag(&self, id: TagId) -> Option<&Tag> {
        self.tags.iter().find(|tag| tag.id == id)
    }

    /// The folder shown, when one is.
    pub fn shown_folder(&self) -> Option<&Tag> {
        match self.scope {
            Scope::Tag { id } => self.tag(id),
            _ => None,
        }
    }

    /// The folders that hold others, by key.
    pub fn holding(&self) -> HashSet<String> {
        self.tags.iter().map(|tag| key(parent(&tag.name))).collect()
    }

    pub(super) fn refresh_tags(&mut self, cx: &mut Context<Self>) {
        self.reads += 1;
        match self.notes_here.with(|s| s.store.list_tags()) {
            Ok(tags) => self.took_tags(tags, cx),
            Err(err) => self.report(&err, "TAG", cx),
        }
    }

    pub(super) fn took_tags(&mut self, mut tags: Vec<Tag>, cx: &mut Context<Self>) {
        // each folder before those in it: by name alone, "Garden shed" would
        // come between "Garden" and what is in it
        tags.sort_by_cached_key(|tag| key(&tag.name).replace('/', "\u{1}"));
        self.tags = tags.into();
        // the folder shown is gone: back to the notes in none
        if matches!(self.scope, Scope::Tag { .. }) && self.shown_folder().is_none() {
            self.scope = Scope::Untagged;
            self.refresh_notes(cx);
        }
        cx.notify();
    }

    /// Moves a note to a folder, made if needed, out of any it was in. `None`
    /// is no folder.
    pub fn move_note(&mut self, id: NoteId, folder: Option<&str>, cx: &mut Context<Self>) {
        let names: Vec<_> = folder.map(str::to_owned).into_iter().collect();
        let moved = self.notes_here.with(|s| {
            s.store.set_note_tags(id, &names)?;
            s.store.note(id)
        });
        match moved {
            Ok(note) => {
                if let Some(open) = self.current.as_mut().filter(|open| open.id == id) {
                    open.tags = note.tags;
                }
            }
            Err(err) => self.report(&err, "MOVE", cx),
        }
        self.refresh_tags(cx);
        self.refresh_notes(cx);
    }

    /// Makes a folder that stays without notes.
    pub fn create_folder(&mut self, path: &str, cx: &mut Context<Self>) {
        let made = self.notes_here.with(|s| s.store.create_tag(path));
        self.changed_folders(made.map(drop), cx);
    }

    /// Renames a folder, moves it with another path, or merges it into the
    /// one that has that path. Its notes and the folders in it follow.
    pub fn rename_folder(&mut self, id: TagId, path: &str, cx: &mut Context<Self>) {
        let renamed = self.notes_here.with(|s| s.store.rename_tag(id, path));
        self.changed_folders(renamed, cx);
    }

    /// Moves a folder into another, or to the top with `into` empty. One
    /// dropped on itself or in itself stays where it is.
    pub fn move_folder(&mut self, path: &str, into: &str, cx: &mut Context<Self>) {
        if within(into, path) || key(parent(path)) == key(into) {
            return;
        }
        let Some(id) = self
            .tags
            .iter()
            .find(|tag| key(&tag.name) == key(path))
            .map(|tag| tag.id)
        else {
            return;
        };
        let name = if into.is_empty() {
            leaf(path).to_owned()
        } else {
            format!("{into}/{}", leaf(path))
        };
        self.rename_folder(id, &name, cx);
    }

    pub fn set_folder_color(&mut self, id: TagId, color: Option<&str>, cx: &mut Context<Self>) {
        let done = self.notes_here.with(|s| s.store.set_tag_color(id, color));
        self.changed_folders(done, cx);
    }

    /// Deletes a folder and those in it. Their notes stay.
    pub fn delete_folder(&mut self, id: TagId, cx: &mut Context<Self>) {
        let done = self.notes_here.with(|s| s.store.delete_tag(id));
        self.changed_folders(done, cx);
    }

    /// Many notes may be elsewhere: the list and the open note are read
    /// again.
    fn changed_folders(&mut self, done: Result<(), Failure>, cx: &mut Context<Self>) {
        if let Some(note) = &mut self.current {
            let id = note.id;
            if let Ok(now) = self.notes_here.with(|s| s.store.note(id)) {
                note.tags = now.tags;
            }
        }
        self.refresh_tags(cx);
        self.refresh_notes(cx);
        if let Err(err) = done {
            // the one mistake that the general words do not explain
            let inside = err.detail.contains("inside itself");
            self.report(&err, "TAG", cx);
            if let Some(error) = self.error.as_mut().filter(|_| inside) {
                error.reason = t("folders.insideItself");
            }
        }
    }
}
