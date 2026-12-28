// SPDX-License-Identifier: AGPL-3.0-or-later

//! Searching the notes, in another thread: each key asks again, and the
//! field never waits.

use std::collections::HashSet;

use app_core::id::NoteId;
use app_core::model::SearchHit;
use gpui_kit::{Context, Task};

use super::{Workspace, folders};
use crate::session::Failure;
use crate::settings::{Scope, prefs};

/// The results listed at most. One more is asked for, to say so.
pub const SEARCH_LIMIT: usize = 500;

impl Workspace {
    /// The search looks only in the list shown, when the setting asks for it
    /// and that is a folder or the notes in none.
    pub fn search_scoped(&self, cx: &Context<Self>) -> bool {
        self.scoped(prefs(cx).scoped_search)
    }

    /// See [`Self::search_scoped`], for the views.
    pub fn scoped(&self, asked: bool) -> bool {
        asked && matches!(self.scope, Scope::Tag { .. } | Scope::Untagged)
    }

    pub fn search(&mut self, query: &str, cx: &mut Context<Self>) {
        query.clone_into(&mut self.query);
        cx.notify();
        if query.trim().is_empty() {
            return self.end_search();
        }
        let scoped = self.search_scoped(cx);
        // the store searches every note: a folder's own are picked from far
        // more, so that its few are not crowded out by the rest
        let limit = if scoped {
            SEARCH_LIMIT * 20
        } else {
            SEARCH_LIMIT + 1
        };
        let (notes, words) = (self.notes_here.clone(), query.to_owned());
        let found = cx
            .background_executor()
            .spawn(async move { notes.quietly(|s| s.store.search(&words, limit)) });
        // the one before is dropped with its answer
        self.searching = cx.spawn(async move |this, cx| {
            let found = found.await;
            let _ = this.update(cx, |this, cx| this.found(found, scoped, cx));
        });
    }

    fn found(
        &mut self,
        found: Result<Vec<SearchHit>, Failure>,
        scoped: bool,
        cx: &mut Context<Self>,
    ) {
        let mut found = match found {
            Ok(found) => found,
            Err(err) => return self.report(&err, "SEARCH", cx),
        };
        if scoped {
            let listed: HashSet<_> = self.notes.iter().map(|note| note.id).collect();
            found.retain(|hit| listed.contains(&hit.note_id));
        }
        self.more_hits = found.len() > SEARCH_LIMIT;
        found.truncate(SEARCH_LIMIT);
        self.hits = Some(found.into());
        cx.notify();
    }

    /// The notes changed under the search.
    pub(super) fn search_again(&mut self, cx: &mut Context<Self>) {
        if self.hits.is_some() {
            let query = self.query.clone();
            self.search(&query, cx);
        }
    }

    pub(super) fn end_search(&mut self) {
        self.query.clear();
        self.hits = None;
        self.more_hits = false;
        self.searching = Task::ready(());
    }

    /// Opens a result: the list moves to where the note is, the deepest of
    /// its folders, or the notes in none.
    pub fn open_found(&mut self, id: NoteId, cx: &mut Context<Self>) {
        self.open(Some(id), cx);
        let Some(note) = self.current.as_ref().filter(|note| note.id == id) else {
            return;
        };
        let names: HashSet<_> = note.tags.iter().map(|name| folders::key(name)).collect();
        let deepest = self
            .tags
            .iter()
            .filter(|tag| names.contains(&folders::key(&tag.name)))
            // of two as deep, the first
            .min_by_key(|tag| std::cmp::Reverse(folders::depth(&tag.name)))
            .map(|tag| Scope::Tag { id: tag.id });
        self.set_scope(deepest.unwrap_or(Scope::Untagged), cx);
    }
}
