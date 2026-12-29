// SPDX-License-Identifier: AGPL-3.0-or-later

//! Saving what is typed. A save goes to another thread, one at a time: the
//! disk may take its time, and the next key must not wait for it. When the
//! note is left the window waits for it instead.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use app_core::id::NoteId;
use app_core::model::{Note, NoteScope, NoteSort, NoteSummary, Tag};
use app_core::store::{NewNote, NoteChange};
use gpui_kit::{Context, Task};

use super::{Toast, Workspace, WorkspaceEvent, name_of};
use crate::session::{Failure, Notes, Session};
use crate::settings::prefs;
use crate::text::t;
use crate::trouble;

/// The wait after the last key. A pause between words is shorter, a pause to
/// think is longer: one save for each thought, not for each word.
pub(super) const SAVE_AFTER: Duration = Duration::from_millis(1000);

/// Typing with no such pause is saved this often all the same: less is lost
/// if the app stops.
pub(super) const SAVE_AT_MOST: Duration = Duration::from_millis(2500);

/// The wait before a save that failed is tried again.
pub(super) const RETRY_AFTER: Duration = Duration::from_secs(5);

/// A title and a text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Text {
    pub title: String,
    pub body: String,
}

impl Text {
    pub fn of(note: &Note) -> Self {
        Self {
            title: note.title.clone(),
            body: note.body.clone(),
        }
    }
}

/// What was typed. `None` is left as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Change {
    pub title: Option<String>,
    pub body: Option<String>,
}

impl Change {
    pub fn is_empty(&self) -> bool {
        self.title.is_none() && self.body.is_none()
    }
}

/// What a save does, all of it away from the window.
struct Work {
    notes: Notes,
    id: NoteId,
    typed: Change,
    base: Option<Text>,
    scope: NoteScope,
    sort: NoteSort,
    reads: usize,
}

/// What is listed once a note is saved, or changed elsewhere. Reading it takes
/// a while with thousands of notes: away from the window.
pub(super) struct Lists {
    pub notes: Vec<NoteSummary>,
    pub conflicted: Vec<NoteId>,
    pub tags: Vec<Tag>,
}

impl Lists {
    pub fn read(notes: &Notes, scope: NoteScope, sort: NoteSort) -> Result<Self, Failure> {
        notes.quietly(|s| {
            Ok(Self {
                notes: s.store.list_notes(scope, sort)?,
                conflicted: s.store.conflicted_notes()?,
                tags: s.store.list_tags()?,
            })
        })
    }
}

pub(super) struct Done {
    id: NoteId,
    typed: Change,
    listed: (NoteScope, NoteSort, usize),
    saved: Result<(Note, Result<Lists, Failure>), Failure>,
}

impl Work {
    fn run(self) -> Done {
        let sent = NoteChange {
            title: self.typed.title.clone(),
            body: self.typed.body.clone(),
            base_title: self.base.as_ref().map(|base| base.title.clone()),
            base_body: self.base.map(|base| base.body),
            in_trash: false,
        };
        let saved = self.notes.with(|s| update(s, self.id, sent)).map(|note| {
            let lists = Lists::read(&self.notes, self.scope, self.sort);
            (note, lists)
        });
        Done {
            id: self.id,
            typed: self.typed,
            listed: (self.scope, self.sort, self.reads),
            saved,
        }
    }
}

/// Stores an edit, in the trash too when the note went there while it was
/// typed in.
fn update(session: &mut Session, id: NoteId, sent: NoteChange) -> app_core::Result<Note> {
    match session.store.update_note(id, sent.clone()) {
        Err(app_core::Error::Invalid(_)) if session.store.note(id)?.trashed_at.is_some() => {
            let sent = NoteChange {
                in_trash: true,
                ..sent
            };
            session.store.update_note(id, sent)
        }
        done => done,
    }
}

enum Stage {
    Waits(Work),
    Runs,
    Done(Box<Done>),
    Taken,
}

/// A save on its way, which whoever needs it first can finish.
pub(super) struct Job {
    stage: Mutex<Stage>,
    done: Condvar,
}

impl Job {
    fn new(work: Work) -> Arc<Self> {
        Arc::new(Self {
            stage: Mutex::new(Stage::Waits(work)),
            done: Condvar::new(),
        })
    }

    /// The stage is whole whatever thread stopped while it had it.
    fn stage(&self) -> MutexGuard<'_, Stage> {
        self.stage.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Does the save, unless something else has begun it.
    fn run(&self) {
        let work = {
            let mut stage = self.stage();
            if !matches!(*stage, Stage::Waits(_)) {
                return;
            }
            std::mem::replace(&mut *stage, Stage::Runs)
        };
        if let Stage::Waits(work) = work {
            let done = work.run();
            *self.stage() = Stage::Done(Box::new(done));
            self.done.notify_all();
        }
    }

    /// What came of the save: done here when nothing began it, waited for
    /// when another thread is at it. `None` once it was taken.
    fn finish(&self) -> Option<Done> {
        self.run();
        let mut stage = self.stage();
        while matches!(*stage, Stage::Runs) {
            stage = self
                .done
                .wait(stage)
                .unwrap_or_else(PoisonError::into_inner);
        }
        match std::mem::replace(&mut *stage, Stage::Taken) {
            Stage::Done(done) => Some(*done),
            _ => None,
        }
    }
}

impl Workspace {
    /// The title of the open note was typed in.
    pub fn edit_title(&mut self, title: &str, cx: &mut Context<Self>) {
        if let Some(note) = self.current.as_mut().filter(|note| note.title != title) {
            title.clone_into(&mut note.title);
            self.pending.title = Some(title.to_owned());
            self.save_soon(cx);
        }
    }

    /// The text of the open note was typed in.
    pub fn edit_body(&mut self, body: &str, cx: &mut Context<Self>) {
        if let Some(note) = self.current.as_mut().filter(|note| note.body != body) {
            body.clone_into(&mut note.body);
            self.pending.body = Some(body.to_owned());
            self.save_soon(cx);
        }
    }

    /// Has the open note saved as it is if the app ends by an error before
    /// the next save.
    fn hold_typed(&self, cx: &Context<Self>) {
        let Some(note) = &self.current else {
            return;
        };
        let (notes, id) = (self.notes_here.clone(), note.id);
        let base = self.base.clone();
        let sent = NoteChange {
            title: Some(note.title.clone()),
            body: Some(note.body.clone()),
            base_title: base.as_ref().map(|base| base.title.clone()),
            base_body: base.map(|base| base.body),
            in_trash: false,
        };
        trouble::keep(cx.entity_id().as_u64(), move || {
            // the error may have come from within the notes
            notes.at_the_end(|s| update(s, id, sent.clone()).map(drop));
        });
    }

    fn save_soon(&mut self, cx: &mut Context<Self>) {
        self.dirty = true;
        self.hold_typed(cx);
        let now = cx.background_executor().now();
        self.typed_at = Some(now);
        let since = *self.edited_since.get_or_insert(now);
        let left = SAVE_AT_MOST.saturating_sub(now.saturating_duration_since(since));
        self.save_in(left.min(SAVE_AFTER), cx);
        cx.notify();
    }

    fn save_in(&mut self, wait: Duration, cx: &mut Context<Self>) {
        self.timer = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            // the window is gone: it saved as it closed
            let _ = this.update(cx, super::Workspace::begin_save);
        });
    }

    /// What there is to save, taken to be saved.
    fn take_work(&mut self, cx: &Context<Self>) -> Option<Work> {
        let id = self.current.as_ref()?.id;
        if self.pending.is_empty() {
            return None;
        }
        self.edited_since = None;
        let typed = std::mem::take(&mut self.pending);
        Some(Work {
            notes: self.notes_here.clone(),
            id,
            typed,
            base: self.base.clone(),
            scope: self.scope.into(),
            sort: prefs(cx).sort,
            reads: self.reads,
        })
    }

    /// Saves in another thread. A save on its way ends first: the next one
    /// starts from what it stored, so nothing typed is merged twice.
    pub(super) fn begin_save(&mut self, cx: &mut Context<Self>) {
        if self.saving.is_some() {
            return;
        }
        let Some(work) = self.take_work(cx) else {
            return;
        };
        let job = Job::new(work);
        self.saving = Some(job.clone());
        cx.spawn(async move |this, cx| {
            let running = job.clone();
            cx.background_executor()
                .spawn(async move { running.run() })
                .await;
            let _ = this.update(cx, |this, cx| {
                // the note may have been left meanwhile, which finished it
                if this
                    .saving
                    .as_ref()
                    .is_some_and(|own| Arc::ptr_eq(own, &job))
                {
                    this.end_save(cx);
                    // typed while the disk was busy: its own wait may be over
                    if !this.pending.is_empty() && !this.unsaved {
                        this.save_soon(cx);
                    }
                }
            });
        })
        .detach();
    }

    fn end_save(&mut self, cx: &mut Context<Self>) {
        if let Some(done) = self.saving.take().and_then(|job| job.finish()) {
            self.saved(done, cx);
        }
    }

    /// Saves what is typed now. Before a note is left, and as the app closes.
    pub fn flush(&mut self, cx: &mut Context<Self>) {
        self.end_save(cx);
        if let Some(work) = self.take_work(cx) {
            self.timer = Task::ready(());
            let done = work.run();
            self.saved(done, cx);
        }
    }

    fn saved(&mut self, done: Done, cx: &mut Context<Self>) {
        cx.notify();
        let (saved, lists) = match done.saved {
            Ok(saved) => saved,
            Err(err) if err.kind == "notFound" => return self.keep_as_new(cx),
            Err(err) => {
                // it waits again, under what was typed since
                self.pending.title = self.pending.title.take().or(done.typed.title);
                self.pending.body = self.pending.body.take().or(done.typed.body);
                self.unsaved = true;
                self.save_in(RETRY_AFTER, cx);
                return self.report(&err, "SAVE", cx);
            }
        };
        self.unsaved = false;
        if self.pending.is_empty() {
            trouble::release(cx.entity_id().as_u64());
        }
        cx.emit(WorkspaceEvent::Wrote);
        if std::mem::take(&mut self.save_failed) {
            // a full disk, say, that no longer is
            self.error = None;
        }
        let queued = !self.pending.is_empty();
        // an edit made elsewhere was merged into it
        let merged = done
            .typed
            .title
            .as_ref()
            .is_some_and(|sent| *sent != saved.title)
            || done
                .typed
                .body
                .as_ref()
                .is_some_and(|sent| *sent != saved.body);
        if let Some(note) = self.current.as_mut().filter(|note| note.id == done.id) {
            note.first_line.clone_from(&saved.first_line);
            note.trashed_at = saved.trashed_at;
            if !queued {
                note.updated_at = saved.updated_at;
                self.dirty = false;
            }
            // Unless the merge is shown, the note goes on from the text it
            // sent: the next save is still the change of this text, and
            // nothing is merged a second time
            if let Some(base) = &mut self.base {
                if let Some(title) = done.typed.title {
                    base.title = title;
                }
                if let Some(body) = done.typed.body {
                    base.body = body;
                }
            }
        }
        if merged && !queued && self.follows {
            self.adopt(&saved, cx);
        }
        match lists {
            Ok(lists) if done.listed == (self.scope.into(), prefs(cx).sort, self.reads) => {
                // lists on their way may be from before this save
                self.reads += 1;
                self.notes = lists.notes.into();
                self.took_tags(lists.tags, cx);
                self.took_conflicted(lists.conflicted, cx);
            }
            // another list is shown, or something was done to it meanwhile
            Ok(_) => self.refresh(cx),
            Err(err) => self.report(&err, "LIST", cx),
        }
    }

    /// Lets go of what waits to be saved, for a note that is deleted.
    pub(super) fn forget_edit(&mut self, cx: &Context<Self>) {
        trouble::release(cx.entity_id().as_u64());
        if let Some(job) = self.saving.take() {
            job.finish();
        }
        self.timer = Task::ready(());
        self.pending = Change::default();
        self.edited_since = None;
        self.dirty = false;
        self.unsaved = false;
    }

    /// The open note was deleted for good while it was typed in: what is
    /// shown becomes a new note instead of going with it.
    pub(super) fn keep_as_new(&mut self, cx: &mut Context<Self>) {
        self.forget_edit(cx);
        let Some(note) = self.current.clone() else {
            return;
        };
        if note.title.trim().is_empty() && note.body.trim().is_empty() {
            self.show(None, cx);
            return self.refresh_notes(cx);
        }
        let new = NewNote {
            folder_id: None,
            title: note.title,
            body: note.body,
            tags: note.tags,
            pinned: note.pinned,
        };
        match self.write(cx, |s| s.store.create_note(&new)) {
            Ok(kept) => {
                self.base = Some(Text::of(&kept));
                self.say(
                    Toast {
                        from: name_of(&kept.title, &kept.first_line),
                        text: t("note.keptAsNew"),
                        code: None,
                        undo: None,
                    },
                    cx,
                );
                self.current = Some(kept);
                cx.emit(WorkspaceEvent::Kept);
                self.refresh(cx);
            }
            Err(err) => {
                // it is only here now: it waits, and is tried again
                self.pending = Change {
                    title: Some(new.title),
                    body: Some(new.body),
                };
                self.dirty = true;
                self.unsaved = true;
                self.save_in(RETRY_AFTER, cx);
                self.report(&err, "SAVE", cx);
            }
        }
    }
}
