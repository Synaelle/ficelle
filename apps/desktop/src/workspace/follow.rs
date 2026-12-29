// SPDX-License-Identifier: AGPL-3.0-or-later

//! What other windows and other devices change while the notes are shown. The
//! lists follow, and the open note does without a key or the caret lost.

use std::collections::HashSet;
use std::time::Duration;

use app_core::model::{Note, NoteSummary};
use gpui_kit::Context;

use super::folders::{key, within};
use super::saving::{Lists, Text};
use super::{Toast, Workspace, WorkspaceEvent, name_of};
use crate::settings::{Scope, prefs};
use crate::text::t;

/// A note typed in this recently stays open when another device moves it to
/// the trash: the next words must land somewhere.
const TYPING: Duration = Duration::from_secs(10);

/// The notes read to find where a folder went.
const ASKED: usize = 20;

impl Workspace {
    /// Something wrote to the notes that is not this window. The open note
    /// follows at once, the lists once they are read.
    pub fn changed_elsewhere(&mut self, cx: &mut Context<Self>) {
        self.follow(cx);
        if self.listing.is_some() {
            // it may have read before this change. It ends first: changes that
            // come faster than a read would put the lists off for good
            self.list_again = true;
            return;
        }
        self.list_soon(cx);
    }

    fn list_soon(&mut self, cx: &mut Context<Self>) {
        self.list_again = false;
        let notes = self.notes_here.clone();
        let (scope, sort, reads) = (self.scope.into(), prefs(cx).sort, self.reads);
        self.listing = Some(cx.spawn(async move |this, cx| {
            let read = cx
                .background_executor()
                .spawn(async move { Lists::read(&notes, scope, sort) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.listing = None;
                let same = (scope, sort, reads) == (this.scope.into(), prefs(cx).sort, this.reads);
                match read {
                    Ok(lists) if same => this.took_lists(lists, cx),
                    // another list is shown, or something was done to it meanwhile
                    Ok(_) => this.list_again = true,
                    // locked since
                    Err(err) if err.kind == "locked" => return,
                    Err(err) => this.report(&err, "LIST", cx),
                }
                if this.list_again {
                    this.list_soon(cx);
                }
            });
        }));
    }

    /// Shows lists that were read after a change made elsewhere.
    fn took_lists(&mut self, lists: Lists, cx: &mut Context<Self>) {
        let viewed = self.shown_folder().map(|tag| tag.name.clone());
        let listed = self.notes.clone();
        let known: HashSet<_> = self.tags.iter().map(|tag| key(&tag.name)).collect();
        self.notes = lists.notes.into();
        self.took_tags(lists.tags, cx);
        self.took_conflicted(lists.conflicted, cx);
        if let Some(viewed) = viewed.filter(|_| self.scope == Scope::Untagged)
            && let Some(id) = self.renamed(&viewed, &listed, &known)
        {
            self.scope = Scope::Tag { id };
            self.refresh_notes(cx);
        }
        self.search_again(cx);
    }

    /// Where the folder that was shown went, when it or one that holds it was
    /// renamed or moved. Told by a note that was in the list, from the folder
    /// it has now in place of the one it had.
    fn renamed(
        &self,
        viewed: &str,
        listed: &[NoteSummary],
        known: &HashSet<String>,
    ) -> Option<app_core::id::TagId> {
        for was in listed.iter().take(ASKED) {
            let Ok(note) = self.notes_here.quietly(|s| s.store.note(was.id)) else {
                continue;
            };
            for old in was.tags.iter().filter(|name| within(name, viewed)) {
                // what the folder held moved with it
                let old = key(old);
                let below = &old[key(viewed).len()..];
                for name in &note.tags {
                    let name = key(name);
                    let Some(now) = name.strip_suffix(below).filter(|_| !known.contains(&name))
                    else {
                        continue;
                    };
                    let tag = self.tags.iter().find(|tag| key(&tag.name) == now);
                    if let Some(tag) = tag {
                        return Some(tag.id);
                    }
                }
            }
        }
        None
    }

    /// Brings the open note up to what is stored.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.current.as_ref().map(|note| note.id) else {
            return;
        };
        // what is typed goes first: the store merges it with what came
        self.flush(cx);
        let Some(shown) = self.current.as_ref().filter(|note| note.id == id) else {
            return;
        };
        let was_trashed = shown.trashed_at.is_some();
        let fresh = match self.notes_here.quietly(|s| s.store.note(id)) {
            Ok(note) => Some(note),
            Err(err) if err.kind == "notFound" => None,
            Err(err) => return self.report(&err, "OPEN", cx),
        };
        let now = cx.background_executor().now();
        let typed = self.typed_at.is_some_and(|at| now - at < TYPING);
        let typing = self.dirty || self.unsaved || typed;
        let Some(fresh) = fresh else {
            if typing {
                return self.keep_as_new(cx);
            }
            return self.leave_gone(cx);
        };
        if fresh.trashed_at.is_some() && !was_trashed && !typing {
            self.leave_gone(cx);
            return self.say(
                Toast {
                    from: name_of(&fresh.title, &fresh.first_line),
                    text: t("note.trashedElsewhere"),
                    code: None,
                    undo: None,
                },
                cx,
            );
        }
        let Some(open) = &mut self.current else {
            return;
        };
        open.trashed_at = fresh.trashed_at;
        open.pinned = fresh.pinned;
        open.tags.clone_from(&fresh.tags);
        open.folder_id = fresh.folder_id;
        // a save that failed keeps its words on the screen
        if self.follows && self.pending.is_empty() {
            self.adopt(&fresh, cx);
        }
        cx.notify();
    }

    /// The open note is gone from under the window.
    fn leave_gone(&mut self, cx: &mut Context<Self>) {
        self.forget_edit(cx);
        self.show(None, cx);
        self.refresh_notes(cx);
    }

    /// Shows the text that is stored in place of the one that is shown.
    pub(super) fn adopt(&mut self, stored: &Note, cx: &mut Context<Self>) {
        let Some(open) = self.current.as_mut().filter(|open| open.id == stored.id) else {
            return;
        };
        let same = open.title == stored.title && open.body == stored.body;
        self.base = Some(Text::of(stored));
        if same {
            return;
        }
        open.title.clone_from(&stored.title);
        open.body.clone_from(&stored.body);
        open.first_line.clone_from(&stored.first_line);
        cx.emit(WorkspaceEvent::Merged);
    }
}
