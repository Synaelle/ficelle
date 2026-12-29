// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the main window shows: the folders, the list, the open note and what
//! is searched. The views read its fields and call its methods, and nothing
//! else touches the notes.
//!
//! Typing is saved after a pause, by another thread. A note is left only
//! once what was typed in it is saved.

mod attachments;
mod folders;
mod follow;
mod import;
mod saving;
mod search;
mod shrinking;
#[cfg(test)]
mod tests;

use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use app_core::export::NoteFile;
use app_core::id::{NoteId, VersionId};
use app_core::model::{Note, NoteSummary, NoteVersion, SearchHit, Tag};
use app_core::store::{NewNote, NoteConflict, Resolution};
use app_editor::Suggestion;
use gpui_kit::{Context, EventEmitter, SharedString, Task};

use crate::app_windows;
use crate::errors::{Shown, shown};
use crate::session::{Failure, Notes, Session};
use crate::settings::{self, Scope, prefs};
use crate::text::{fill, t};

pub use attachments::{
    NoteFileHere, PICTURE_MAX, PREFIX, Source, address, clean_opened, mention, mentioned, refusal,
};
pub use folders::{depth, key, leaf, parent, path_said, within};
pub use import::{is_markdown, note_of_file};

use saving::{Change, Job, Text};

/// Something the window says for a moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toast {
    /// What it is about.
    pub from: SharedString,
    pub text: SharedString,
    pub code: Option<SharedString>,
    /// Takes a note back out of the trash, and opens it again.
    pub undo: Option<Undo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Undo {
    pub note: NoteId,
    /// It was open.
    pub open: bool,
}

/// What the views have to do beyond showing the fields again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceEvent {
    /// Another note is open, none, or the open one with another text.
    Shown,
    /// The open note goes on as a new one, with the same text.
    Kept,
    /// The open note has an edit made elsewhere too.
    Merged,
    /// This window changed the notes.
    Wrote,
    /// The files of the open note are others.
    FilesChanged,
    Toast(Toast),
}

pub struct Workspace {
    notes_here: Notes,
    pub tags: Rc<[Tag]>,
    pub notes: Rc<[NoteSummary]>,
    pub scope: Scope,
    /// Every file is shown in place of the list.
    pub files: bool,
    pub query: String,
    pub hits: Option<Rc<[SearchHit]>>,
    /// More was found than `hits` has.
    pub more_hits: bool,
    pub current: Option<Note>,
    /// The note that went to a window of its own, still marked in the list.
    pub in_window: Option<NoteId>,
    /// This is the window of one note: it has no list, and does not say where
    /// the app opens the next time.
    alone: bool,
    /// A note just made: its title takes the caret.
    pub fresh: Option<NoteId>,
    /// What the open note waits for after a sync.
    pub conflict: Option<NoteConflict>,
    /// The notes that wait for a decision.
    pub conflicted: Vec<NoteId>,
    pub error: Option<Shown>,
    /// The failure shown is of a save, over once one goes through.
    save_failed: bool,
    /// Something typed waits to be saved.
    pub dirty: bool,
    /// Grows each time something listed is read again: a save on its way
    /// then has older lists.
    reads: usize,
    /// The last save failed: what was typed waits, and the note stays open.
    pub unsaved: bool,
    /// The notes links were followed from, the last one last.
    pub trail: Vec<NoteId>,
    /// The heading the note about to be shown opens at.
    pub heading: Option<String>,
    pending: Change,
    /// The stored text that the shown one comes from. It goes with each
    /// save: an edit made elsewhere meanwhile is merged, not written over.
    base: Option<Text>,
    timer: Task<()>,
    /// When what waits began.
    edited_since: Option<Instant>,
    /// The last key in the open note.
    typed_at: Option<Instant>,
    /// The lists are read again, for a change made elsewhere.
    listing: Option<Task<()>>,
    /// And once more after that.
    list_again: bool,
    /// Edits of other devices show in the open note as they come.
    pub follows: bool,
    saving: Option<Arc<Job>>,
    searching: Task<()>,
}

impl EventEmitter<WorkspaceEvent> for Workspace {}

/// Where a window was, to be there again after the notes were locked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    pub scope: Option<Scope>,
    pub note: Option<NoteId>,
}

/// What a note is called: its title, or the first line of its text.
pub fn name_of(title: &str, first_line: &str) -> SharedString {
    let name = [title.trim(), first_line]
        .into_iter()
        .find(|name| !name.is_empty());
    name.map_or_else(|| t("note.untitled"), |name| name.to_owned().into())
}

impl Workspace {
    /// Opens on `place`, else on the note open when the app closed if the
    /// setting asks for it.
    pub fn new(notes: Notes, place: Option<Place>, cx: &mut Context<Self>) -> Self {
        let mut workspace = Self::empty(notes);
        workspace.refresh(cx);
        workspace.open_last(place, cx);
        workspace
    }

    /// For the window of the note of `place` alone.
    pub fn of_one(notes: Notes, place: Place, cx: &mut Context<Self>) -> Self {
        let mut workspace = Self {
            alone: true,
            ..Self::empty(notes)
        };
        workspace.refresh(cx);
        workspace.open(place.note, cx);
        workspace
    }

    fn empty(notes: Notes) -> Self {
        Self {
            notes_here: notes,
            tags: Rc::default(),
            notes: Rc::default(),
            scope: Scope::All,
            files: false,
            query: String::new(),
            hits: None,
            more_hits: false,
            current: None,
            in_window: None,
            alone: false,
            fresh: None,
            conflict: None,
            conflicted: Vec::new(),
            error: None,
            save_failed: false,
            dirty: false,
            unsaved: false,
            reads: 0,
            trail: Vec::new(),
            heading: None,
            pending: Change::default(),
            base: None,
            timer: Task::ready(()),
            edited_since: None,
            typed_at: None,
            listing: None,
            list_again: false,
            follows: false,
            saving: None,
            searching: Task::ready(()),
        }
    }

    /// The note open when the app closed, when the setting asks for it and it
    /// is still there, in the list it was opened from.
    fn open_last(&mut self, place: Option<Place>, cx: &mut Context<Self>) {
        let prefs = prefs(cx);
        let last = prefs.open_last_note.then_some(Place {
            scope: prefs.last_scope,
            note: prefs.last_note,
        });
        let Some(Place { scope, note }) = place.or(last) else {
            return;
        };
        let there = |scope: &Scope| match scope {
            Scope::Tag { id } => self.tags.iter().any(|tag| tag.id == *id),
            _ => true,
        };
        if let Some(scope) = scope.filter(there) {
            self.scope = scope;
            self.refresh_notes(cx);
        }
        let note = note.and_then(|id| self.notes_here.quietly(|s| s.store.note(id)).ok());
        if let Some(note) = note.filter(|note| note.trashed_at.is_none())
            && !app_windows::elsewhere(note.id, Some(cx.entity_id()), cx)
        {
            self.show(Some(note), cx);
        }
    }

    pub fn place(&self) -> Place {
        Place {
            scope: Some(self.scope),
            note: self.current.as_ref().map(|note| note.id),
        }
    }

    /// Changes the notes, which the other windows and a sync hear.
    fn write<T>(
        &self,
        cx: &mut Context<Self>,
        run: impl FnOnce(&mut Session) -> app_core::Result<T>,
    ) -> Result<T, Failure> {
        let done = self.notes_here.with(run);
        if done.is_ok() {
            cx.emit(WorkspaceEvent::Wrote);
        }
        done
    }

    // --- what is listed

    /// Reads the folders, the list and what waits for a decision again.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.refresh_tags(cx);
        self.refresh_notes(cx);
        self.refresh_conflicts(cx);
    }

    pub fn refresh_notes(&mut self, cx: &mut Context<Self>) {
        self.reads += 1;
        if self.alone {
            return cx.notify();
        }
        let (scope, sort) = (self.scope.into(), prefs(cx).sort);
        match self.notes_here.quietly(|s| s.store.list_notes(scope, sort)) {
            Ok(notes) => self.notes = notes.into(),
            Err(err) => self.report(&err, "LIST", cx),
        }
        cx.notify();
    }

    fn refresh_conflicts(&mut self, cx: &mut Context<Self>) {
        self.reads += 1;
        match self.notes_here.quietly(|s| s.store.conflicted_notes()) {
            Ok(conflicted) => self.took_conflicted(conflicted, cx),
            Err(err) => self.report(&err, "CONFLICT", cx),
        }
    }

    fn took_conflicted(&mut self, conflicted: Vec<NoteId>, cx: &mut Context<Self>) {
        self.conflicted = conflicted;
        let open = self.current.as_ref().map(|note| note.id);
        let waits = open.filter(|id| self.conflicted.contains(id));
        self.conflict = waits.and_then(|id| {
            let asked = self.notes_here.quietly(|s| s.store.note_conflict(id));
            asked.unwrap_or_else(|err| {
                self.report(&err, "CONFLICT", cx);
                None
            })
        });
        cx.notify();
    }

    /// Lists the notes of `scope`.
    pub fn set_scope(&mut self, scope: Scope, cx: &mut Context<Self>) {
        self.flush(cx);
        self.files = false;
        self.scope = scope;
        if scope != Scope::Trash {
            settings::change(cx, |prefs| prefs.last_scope = Some(scope));
        }
        self.end_search();
        self.refresh_notes(cx);
    }

    // --- the open note

    /// Opens a note, or none.
    pub fn open(&mut self, id: Option<NoteId>, cx: &mut Context<Self>) {
        if self.visit(id, cx) {
            self.trail.clear();
        }
    }

    /// Whether it is open now.
    fn visit(&mut self, id: Option<NoteId>, cx: &mut Context<Self>) -> bool {
        if id.is_some() && id == self.current.as_ref().map(|note| note.id) {
            // a link to a heading of the note one is in
            if self.heading.is_some() {
                cx.emit(WorkspaceEvent::Shown);
            }
            return true;
        }
        if id.is_some_and(|id| self.has_window(id, cx)) {
            return false;
        }
        if !self.leave(cx) {
            self.heading = None;
            return false;
        }
        let note = match id.map(|id| self.notes_here.quietly(|s| s.store.note(id))) {
            None => None,
            Some(Ok(note)) => Some(note),
            Some(Err(err)) => {
                self.heading = None;
                self.refresh(cx);
                self.report(&err, "OPEN", cx);
                return false;
            }
        };
        self.show(note, cx);
        true
    }

    /// A note is open in one place: the window that has it comes forward. That
    /// of a single note then has nothing left to show, and goes.
    fn has_window(&mut self, id: NoteId, cx: &mut Context<Self>) -> bool {
        if !app_windows::elsewhere(id, Some(cx.entity_id()), cx) {
            return false;
        }
        self.heading = None;
        if self.alone && self.leave(cx) {
            self.show(None, cx);
        }
        true
    }

    /// Moves a note to a window of its own. It is saved and closed here
    /// first, so that it is never typed in two places.
    pub fn open_in_window(&mut self, id: NoteId, cx: &mut Context<Self>) {
        if self.current.as_ref().is_some_and(|note| note.id == id) {
            self.flush(cx);
            if self.unsaved {
                return;
            }
            self.show(None, cx);
            self.in_window = Some(id);
        }
        match self.notes_here.quietly(|s| s.store.note(id)) {
            Ok(note) => {
                let name = name_of(&note.title, &note.first_line);
                cx.defer(move |cx| app_windows::note_window(id, name, cx));
            }
            Err(err) => self.report(&err, "OPEN", cx),
        }
    }

    fn show(&mut self, note: Option<Note>, cx: &mut Context<Self>) {
        let id = note.as_ref().map(|note| note.id);
        app_windows::shows(cx.entity_id(), id, cx);
        if !self.alone {
            settings::change(cx, |prefs| prefs.last_note = id);
        }
        self.in_window = None;
        self.base = note.as_ref().map(Text::of);
        self.current = note;
        self.typed_at = None;
        self.refresh_conflicts(cx);
        cx.emit(WorkspaceEvent::Shown);
        cx.notify();
    }

    /// Saves the open note before another takes its place. A note left with
    /// no title and no text is not kept: making one and backing out leaves
    /// nothing behind. False when what was typed could not be saved, and the
    /// note stays.
    fn leave(&mut self, cx: &mut Context<Self>) -> bool {
        self.flush(cx);
        if self.unsaved {
            return false;
        }
        let Some(note) = &self.current else {
            return true;
        };
        let (id, pinned) = (note.id, note.pinned);
        let untitled = note.title.trim().is_empty();
        let blank = untitled && note.body.trim().is_empty() && !pinned;
        if !untitled {
            return true;
        }
        if prefs(cx).name_from_attachment {
            match self.name_after_file(id, cx) {
                Ok(false) => {}
                Ok(true) => {
                    self.refresh_notes(cx);
                    return true;
                }
                Err(err) => self.report(&err, "NOTE", cx),
            }
        }
        if blank {
            match self.write(cx, |s| s.store.discard_if_blank(id)) {
                Ok(true) => self.refresh_notes(cx),
                Ok(false) => {}
                Err(err) => self.report(&err, "NOTE", cx),
            }
        }
        true
    }

    /// Opens a note reached from the open one: back comes to that one again.
    pub fn open_linked(&mut self, id: NoteId, cx: &mut Context<Self>) {
        let from = self.current.as_ref().map(|note| note.id);
        if self.visit(Some(id), cx)
            && let Some(from) = from.filter(|from| *from != id)
        {
            self.trail.push(from);
        }
    }

    /// Opens the note called `title`, at a heading in it. False when no note
    /// is called that.
    pub fn open_by_title(&mut self, title: &str, heading: &str, cx: &mut Context<Self>) -> bool {
        let found = self.notes_here.quietly(|s| s.store.resolve_link(title));
        match found {
            Ok(Some(id)) => {
                self.heading = (!heading.is_empty()).then(|| heading.to_owned());
                self.open_linked(id, cx);
                true
            }
            Ok(None) => false,
            Err(err) => {
                self.report(&err, "OPEN", cx);
                true
            }
        }
    }

    /// Goes back to the note a link was followed from.
    pub fn back(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.trail.pop() {
            // it may be gone since: that is said, and the one before is next
            self.visit(Some(id), cx);
            cx.notify();
        }
    }

    /// The folder a new note goes in: the one shown.
    fn folder_shown(&self) -> Vec<String> {
        match self.scope {
            Scope::Tag { id } => self
                .tag(id)
                .map(|tag| tag.name.clone())
                .into_iter()
                .collect(),
            _ => Vec::new(),
        }
    }

    /// Makes a note in the folder shown, and opens it.
    pub fn create(&mut self, title: &str, cx: &mut Context<Self>) {
        if !self.leave(cx) {
            return;
        }
        let new = NewNote {
            title: title.to_owned(),
            tags: self.folder_shown(),
            ..NewNote::default()
        };
        match self.write(cx, |s| s.store.create_note(&new)) {
            Ok(note) => {
                self.trail.clear();
                self.fresh = Some(note.id);
                self.show(Some(note), cx);
                self.refresh_notes(cx);
            }
            Err(err) => self.report(&err, "CREATE", cx),
        }
    }

    /// Makes a copy of a note, in the same folder and with its files, and
    /// opens it.
    pub fn duplicate(&mut self, id: NoteId, cx: &mut Context<Self>) {
        if !self.leave(cx) {
            return;
        }
        let mut away = Vec::new();
        let copied = self.write(cx, |s| {
            let source = s.store.note(id)?;
            let name = name_of(&source.title, &source.first_line);
            let copy = s.store.create_note(&NewNote {
                title: fill("note.copyTitle", &[("title", &name)]).to_string(),
                body: source.body,
                tags: source.tags,
                ..NewNote::default()
            })?;
            // the same names, so that the text's links and pictures find
            // them. What a file holds is kept once, whatever has it
            for file in s.store.list_attachments(id)? {
                let added = s.store.add_attachment(
                    copy.id,
                    &file.file_name,
                    &file.mime_type,
                    file.size,
                    &file.sha256,
                )?;
                if let Some(small) = &file.thumb_sha256 {
                    s.store.set_attachment_thumb(added.id, small)?;
                }
                if !s.blobs.has(&file.sha256)? {
                    away.push(file.sha256);
                }
            }
            Ok(copy)
        });
        // the copy has them all the same, and says so until they come
        for sha in away {
            self.bring(&sha, cx).detach();
        }
        match copied {
            Ok(copy) => self.show(Some(copy), cx),
            Err(err) => self.report(&err, "COPY", cx),
        }
        self.refresh_notes(cx);
    }

    /// A note as the export writes it, for its file.
    pub fn markdown_of(&mut self, id: NoteId, cx: &mut Context<Self>) -> Result<NoteFile, Failure> {
        self.flush(cx);
        self.notes_here
            .quietly(|s| Ok(app_core::export::note_file(&s.store.note(id)?)))
    }

    /// Pins the open note, or takes its pin off.
    pub fn pin_open(&mut self, cx: &mut Context<Self>) {
        let open = self.current.as_ref();
        if let Some((id, pinned)) = open.map(|note| (note.id, note.pinned)) {
            self.set_pinned(id, !pinned, cx);
        }
    }

    pub fn set_pinned(&mut self, id: NoteId, pinned: bool, cx: &mut Context<Self>) {
        if let Err(err) = self.write(cx, |s| s.store.set_pinned(id, pinned)) {
            self.report(&err, "PIN", cx);
        } else if let Some(note) = self.current.as_mut().filter(|note| note.id == id) {
            note.pinned = pinned;
        }
        self.refresh_notes(cx);
    }

    // --- the trash

    /// Moves the open note to the trash, unless it is there already.
    pub fn trash_open(&mut self, cx: &mut Context<Self>) {
        let open = self.current.as_ref();
        let id = open
            .filter(|note| note.trashed_at.is_none())
            .map(|note| note.id);
        if let Some(id) = id {
            self.trash(id, cx);
        }
    }

    pub fn trash(&mut self, id: NoteId, cx: &mut Context<Self>) {
        let open = self.current.as_ref().is_some_and(|note| note.id == id);
        if open {
            self.flush(cx);
            if self.unsaved {
                return;
            }
        }
        let trashed = self.write(cx, |s| {
            s.store.trash_note(id)?;
            s.store.note(id)
        });
        let note = match trashed {
            Ok(note) => note,
            Err(err) => return self.report(&err, "TRASH", cx),
        };
        if open {
            self.show(None, cx);
        }
        self.refresh_tags(cx);
        self.refresh_notes(cx);
        self.search_again(cx);
        self.say(
            Toast {
                from: name_of(&note.title, &note.first_line),
                text: t("note.trashed"),
                code: None,
                undo: Some(Undo { note: id, open }),
            },
            cx,
        );
    }

    /// Takes back a note sent to the trash.
    pub fn undo_trash(&mut self, undo: Undo, cx: &mut Context<Self>) {
        self.restore(undo.note, cx);
        if undo.open {
            self.open(Some(undo.note), cx);
        }
    }

    pub fn restore(&mut self, id: NoteId, cx: &mut Context<Self>) {
        // what was typed in it while it was in the trash
        self.flush(cx);
        if let Err(err) = self.write(cx, |s| s.store.restore_note(id)) {
            self.report(&err, "RESTORE", cx);
        } else if let Some(note) = self.current.as_mut().filter(|note| note.id == id) {
            note.trashed_at = None;
        }
        self.refresh(cx);
    }

    /// Deletes a note for good.
    pub fn purge(&mut self, id: NoteId, cx: &mut Context<Self>) {
        if self.current.as_ref().is_some_and(|note| note.id == id) {
            self.forget_edit(cx);
            self.show(None, cx);
        }
        if let Err(err) = self.write(cx, |s| s.store.purge_note(id)) {
            self.report(&err, "PURGE", cx);
        }
        self.refresh_notes(cx);
    }

    /// Deletes everything in the trash for good.
    pub fn empty_trash(&mut self, cx: &mut Context<Self>) {
        if self
            .current
            .as_ref()
            .is_some_and(|note| note.trashed_at.is_some())
        {
            self.forget_edit(cx);
            self.show(None, cx);
        }
        let now = app_core::clock::Clock::now(&app_core::clock::SystemClock);
        if let Err(err) = self.write(cx, |s| s.store.purge_trashed_before(now)) {
            self.report(&err, "PURGE", cx);
        }
        self.refresh_notes(cx);
    }

    // --- history and conflicts

    /// The versions of the open note one can go back to. One with neither
    /// title nor text, as a note is the moment it is made, is none.
    pub fn versions(&mut self, cx: &mut Context<Self>) -> Vec<NoteVersion> {
        let Some(id) = self.current.as_ref().map(|note| note.id) else {
            return Vec::new();
        };
        self.flush(cx);
        match self.notes_here.quietly(|s| s.store.list_versions(id)) {
            Ok(mut versions) => {
                versions.retain(|v| !v.title.trim().is_empty() || !v.body.trim().is_empty());
                versions
            }
            Err(err) => {
                self.report(&err, "HISTORY", cx);
                Vec::new()
            }
        }
    }

    /// Brings back an older version of the open note.
    pub fn restore_version(&mut self, id: VersionId, cx: &mut Context<Self>) {
        self.flush(cx);
        if self.unsaved {
            return;
        }
        match self.write(cx, |s| s.store.restore_version(id)) {
            Ok(note) => self.show(Some(note), cx),
            Err(err) => self.report(&err, "HISTORY", cx),
        }
        self.refresh_notes(cx);
    }

    /// Settles what the open note waits for. What is not kept stays in its
    /// history.
    pub fn resolve(&mut self, keep: &Resolution, cx: &mut Context<Self>) {
        let Some(id) = self.current.as_ref().map(|note| note.id) else {
            return;
        };
        self.flush(cx);
        if self.unsaved {
            return;
        }
        let settled = self.write(cx, |s| {
            s.store.resolve_conflict(id, keep)?;
            s.store.note(id)
        });
        match settled {
            Ok(note) => self.show(Some(note), cx),
            Err(err) => self.report(&err, "CONFLICT", cx),
        }
        self.refresh(cx);
    }

    /// The notes that link to the open one.
    pub fn backlinks(&mut self, cx: &mut Context<Self>) -> Vec<NoteSummary> {
        let Some(id) = self.current.as_ref().map(|note| note.id) else {
            return Vec::new();
        };
        let found = self.notes_here.quietly(|s| s.store.backlinks(id));
        found.unwrap_or_else(|err| {
            self.report(&err, "LINKS", cx);
            Vec::new()
        })
    }

    /// The title of a note, `None` for one that has none.
    pub fn title_of(&self, id: NoteId) -> Option<String> {
        let note = self.notes_here.quietly(|s| s.store.note(id)).ok()?;
        Some(note.title.trim().to_owned()).filter(|title| !title.is_empty())
    }

    /// The notes a link can lead to for what is typed after `[[`, or the
    /// headings of one after its `#`.
    pub fn suggest(&self, typed: &str) -> Vec<Suggestion> {
        /// Those offered at once.
        const OFFERED: usize = 8;
        let own = self.current.as_ref().map(|note| note.id);
        let found = self.notes_here.quietly(|s| {
            let Some((title, heading)) = typed.split_once('#') else {
                let notes = s.store.link_suggestions(typed, OFFERED + 1)?;
                let others = notes.into_iter().filter(|note| Some(note.id) != own);
                return Ok(others
                    .take(OFFERED)
                    .map(|note| Suggestion {
                        title: note.title,
                        heading: String::new(),
                    })
                    .collect());
            };
            let Some(id) = s.store.resolve_link(title)? else {
                return Ok(Vec::new());
            };
            let wanted = heading.trim().to_lowercase();
            let headings = s.store.note_headings(id)?.into_iter();
            Ok(headings
                .filter(|heading| heading.to_lowercase().contains(&wanted))
                .map(|heading| Suggestion {
                    title: title.trim().to_owned(),
                    heading,
                })
                .collect())
        });
        // a list that does not come is only not there
        found.unwrap_or_default()
    }

    // --- what is said

    /// Shows a failure in `area` until it is closed.
    pub fn report(&mut self, failure: &Failure, area: &str, cx: &mut Context<Self>) {
        log::error!("{area}: {} ({})", failure.detail, failure.kind);
        self.save_failed = area == "SAVE";
        self.error = Some(shown(failure, area));
        cx.notify();
    }

    pub fn close_error(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        cx.notify();
    }

    pub fn say(&mut self, toast: Toast, cx: &mut Context<Self>) {
        cx.emit(WorkspaceEvent::Toast(toast));
    }

    /// Ctrl+S: saves and syncs now, and says so.
    pub fn save_now(&mut self, cx: &mut Context<Self>) {
        self.flush(cx);
        if !self.unsaved {
            let syncs = crate::sync::state::sync_now(cx);
            let toast = Toast {
                from: t("note.label"),
                text: t(if syncs {
                    "note.savedSyncing"
                } else {
                    "note.saved"
                }),
                code: None,
                undo: None,
            };
            self.say(toast, cx);
        }
    }
}
