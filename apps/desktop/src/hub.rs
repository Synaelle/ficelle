// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the windows have in common: whether the notes are open, what one
//! window wrote for the others to show, and the time after which the notes
//! lock.

use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use app_core::vault::Vault;
use gpui_kit::{
    App, Context, DispatchPhase, Entity, EventEmitter, Global, MouseDownEvent, ScrollEvent, Task,
    WeakEntity, canvas, prelude::*,
};

use crate::errors::{Shown, shown};
use crate::session::{Failure, Notes, Start};
use crate::settings::prefs;
use crate::text::t;
use crate::workspace::{self, Toast, Workspace, WorkspaceEvent};

/// The longest wait before the time to lock is looked at again: a computer
/// that slept locks soon after it wakes.
const LOOK_AGAIN: Duration = Duration::from_secs(60);

/// Whether the notes are open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stage {
    /// They cannot be opened.
    Problem(Failure),
    Locked,
    /// They are open and wait for a password of their own.
    NeedsPassword,
    Open,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HubEvent {
    /// The notes opened, locked or cannot be opened.
    Stage,
    /// The notes were just made: this is the first start.
    FirstStart,
}

pub struct Hub {
    data: Option<PathBuf>,
    notes: Option<Notes>,
    stage: Stage,
    /// The notes have a way to be locked.
    lockable: bool,
    /// See [`Hub::hold`]. Each [`Hold`] shares it.
    held: Rc<()>,
    /// Edits of other devices show in the open notes as they come.
    follows: bool,
    /// What each window shows.
    shown: Vec<WeakEntity<Workspace>>,
    /// Said while no window was there to show it.
    unsaid: Vec<Toast>,
    /// The last press or key in any window. A clock's time: a timer stands
    /// still while the computer sleeps.
    active: SystemTime,
    locking: Task<()>,
}

/// Keeps the notes from locking and the window from closing as long as it is
/// kept: what made it may be gone before it could let go of it.
#[must_use]
pub struct Hold(#[expect(dead_code, reason = "counted, never read")] Rc<()>);

impl EventEmitter<HubEvent> for Hub {}

struct Shared(Entity<Hub>);

impl Global for Shared {}

/// The one hub.
pub fn hub(cx: &App) -> Entity<Hub> {
    cx.global::<Shared>().0.clone()
}

/// Makes the hub, before any window.
pub fn init(data: Option<PathBuf>, cx: &mut App) {
    let hub = cx.new(|_| Hub {
        data,
        notes: None,
        stage: Stage::Locked,
        lockable: false,
        held: Rc::new(()),
        follows: false,
        shown: Vec::new(),
        unsaid: Vec::new(),
        active: SystemTime::now(),
        locking: Task::ready(()),
    });
    cx.set_global(Shared(hub));
    // before anything takes the key for itself
    cx.intercept_keystrokes(|_, _, cx| crate::hub::hub(cx).update(cx, |hub, _| hub.touched()))
        .detach();
    crate::sync::state::init(cx);
}

impl Hub {
    /// Finds the notes and opens them when they need no password. Again after
    /// a failure that was mended.
    pub fn start(&mut self, cx: &mut Context<Self>) {
        // another copy of the app may have let go of them since
        if self.notes.is_none() {
            let found = self
                .data
                .as_ref()
                .ok_or_else(|| Failure::new("file", "the system names no folder for the app"))
                .and_then(|data| Notes::find(data));
            match found {
                Ok(notes) => {
                    crate::sync::state::start(&notes, &cx.entity(), cx);
                    self.notes = Some(notes);
                }
                Err(failure) => return self.set(Stage::Problem(failure), cx),
            }
        }
        let Some(notes) = &self.notes else {
            return;
        };
        match notes.start() {
            Ok(Start::Open { first, undone }) => {
                self.opened(cx);
                if first {
                    cx.emit(HubEvent::FirstStart);
                }
                if undone {
                    let toast = Toast {
                        from: t("settings.security"),
                        text: t("settings.encryptionUndone"),
                        code: None,
                        undo: None,
                    };
                    self.say(toast, cx);
                }
            }
            Ok(Start::Locked) => self.set(Stage::Locked, cx),
            Ok(Start::NeedsPassword) => self.set(Stage::NeedsPassword, cx),
            Err(failure) => {
                eprintln!("the notes did not open: {}", failure.detail);
                self.set(Stage::Problem(failure), cx);
            }
        }
    }

    /// The notes were deleted: the windows let go of what they show, and it
    /// starts as the first time.
    pub fn start_over(&mut self, cx: &mut Context<Self>) {
        self.set(Stage::Locked, cx);
        // after the windows heard it
        let hub = cx.entity();
        cx.defer(move |cx| hub.update(cx, Self::start));
    }

    /// Whether nothing has asked for the notes yet, or they did not open.
    pub fn idle(&self) -> bool {
        self.notes.is_none() || matches!(self.stage, Stage::Problem(_))
    }

    /// Whether there are no notes on this device yet, and the app's first
    /// start is still to make them.
    pub fn first_start(&self) -> bool {
        let dir = self.data.as_ref().map(|data| data.join("vault"));
        self.notes.is_none()
            && dir.is_some_and(|dir| !Vault::exists(&dir) && !Vault::meta_missing(&dir))
    }

    pub fn stage(&self) -> &Stage {
        &self.stage
    }

    /// The notes, unless their folder could not be held.
    pub fn notes(&self) -> Option<Notes> {
        self.notes.clone()
    }

    /// Whether the notes are encrypted, so that locking them means something.
    pub fn lockable(&self) -> bool {
        self.lockable
    }

    fn set(&mut self, stage: Stage, cx: &mut Context<Self>) {
        self.stage = stage;
        cx.emit(HubEvent::Stage);
        cx.notify();
    }

    /// The notes were just opened.
    pub fn opened(&mut self, cx: &mut Context<Self>) {
        self.stage = Stage::Open;
        self.encrypted(cx);
        self.set(Stage::Open, cx);
    }

    /// They may be encrypted now, and lock from here on.
    pub fn encrypted(&mut self, cx: &mut Context<Self>) {
        let encrypted = self
            .notes
            .as_ref()
            .and_then(|notes| notes.quietly(|s| Ok(s.vault.is_encrypted())).ok());
        self.lockable = encrypted == Some(true);
        self.active = SystemTime::now();
        self.lock_later(cx);
        cx.notify();
    }

    /// Keeps the notes from locking and the window from closing, while they
    /// are written again or a key shows that would be lost.
    pub fn hold(&self) -> Hold {
        Hold(self.held.clone())
    }

    pub fn held(&self) -> bool {
        Rc::strong_count(&self.held) > 1
    }

    /// Saves what is typed in every window, or says why it could not.
    pub fn save_all(&mut self, cx: &mut Context<Self>) -> Result<(), Shown> {
        let mut failed = None;
        for window in self.live() {
            window.update(cx, |workspace, cx| {
                workspace.flush(cx);
                if workspace.unsaved {
                    // it may have been closed since
                    let error = workspace.error.clone().unwrap_or_else(|| {
                        shown(&Failure::new("unknown", "a note was not saved"), "SAVE")
                    });
                    failed.get_or_insert(error);
                }
            });
        }
        failed.map_or(Ok(()), Err)
    }

    /// Locks the notes, once what is typed in every window is saved. False
    /// when something could not be: it is only here, so they stay open, and
    /// every window says why.
    pub fn lock(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.lockable || self.held() || self.stage != Stage::Open {
            return false;
        }
        if let Err(error) = self.save_all(cx) {
            for shown in self.live() {
                shown.update(cx, |workspace, cx| {
                    workspace.error.get_or_insert_with(|| error.clone());
                    cx.notify();
                });
            }
            return false;
        }
        if let Some(notes) = &self.notes {
            drop(notes.close());
        }
        workspace::clean_opened();
        self.set(Stage::Locked, cx);
        true
    }

    // --- locking after a while

    /// A press, a key or the wheel, in any window, see [`watched`].
    pub fn touched(&mut self) {
        self.active = SystemTime::now();
    }

    /// Starts counting again: the notes opened, or another time was chosen.
    pub fn lock_later(&mut self, cx: &mut Context<Self>) {
        let wait = self.left(cx).min(LOOK_AGAIN).max(Duration::from_secs(1));
        self.look_in(wait, cx);
    }

    fn look_in(&mut self, wait: Duration, cx: &mut Context<Self>) {
        self.locking = Task::ready(());
        if !self.lockable || self.stage != Stage::Open || prefs(cx).auto_lock_minutes == 0 {
            return;
        }
        self.locking = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |this, cx| {
                let due = this.left(cx).is_zero();
                if this.lock_when_due(cx) {
                    return;
                }
                if due {
                    // held, or something could not be saved
                    this.look_in(LOOK_AGAIN, cx);
                } else {
                    this.lock_later(cx);
                }
            });
        });
    }

    fn left(&self, cx: &App) -> Duration {
        let after = Duration::from_secs(u64::from(prefs(cx).auto_lock_minutes) * 60);
        // a clock set back counts as no time at all
        let since = self.active.elapsed().unwrap_or_default();
        after.saturating_sub(since)
    }

    /// Locks when the time is up. A window looks too as it is shown again.
    pub fn lock_when_due(&mut self, cx: &mut Context<Self>) -> bool {
        let counts = self.lockable && prefs(cx).auto_lock_minutes > 0;
        // nobody is here to see that a file stopped half way
        let copies = || self.notes.as_ref().is_some_and(Notes::copies);
        counts && self.left(cx).is_zero() && !copies() && self.lock(cx)
    }

    // --- what the windows show

    fn live(&mut self) -> Vec<Entity<Workspace>> {
        self.shown.retain(|shown| shown.upgrade().is_some());
        self.shown.iter().filter_map(WeakEntity::upgrade).collect()
    }

    /// What a window writes, the others show.
    pub fn join(&mut self, workspace: &Entity<Workspace>, cx: &mut Context<Self>) {
        self.shown.push(workspace.downgrade());
        if !self.unsaid.is_empty() {
            // once the window listens
            cx.spawn(async move |this, cx| {
                let _ = this.update(cx, |this, cx| {
                    for toast in std::mem::take(&mut this.unsaid) {
                        this.say(toast, cx);
                    }
                });
            })
            .detach();
        }
        let follows = self.follows;
        workspace.update(cx, |workspace, _| workspace.follows = follows);
        cx.subscribe(workspace, |this, from, event, cx| {
            if matches!(event, WorkspaceEvent::Wrote) {
                // an input method types without keys
                this.touched();
                for shown in this.live() {
                    if shown != from {
                        shown.update(cx, Workspace::changed_elsewhere);
                    }
                }
            }
        })
        .detach();
    }

    /// Says something for a moment that is of no window: the first one
    /// shows it.
    pub fn say(&mut self, toast: Toast, cx: &mut Context<Self>) {
        match self.live().first() {
            Some(shown) => shown.update(cx, |workspace, cx| workspace.say(toast, cx)),
            None => self.unsaid.push(toast),
        }
    }

    /// Makes notes of Markdown files in the first window, which opens the
    /// last one.
    pub fn import(&mut self, files: &[PathBuf], cx: &mut Context<Self>) {
        if let Some(shown) = self.live().first() {
            shown.update(cx, |workspace, cx| workspace.import(files, cx));
        }
    }

    /// A sync, a restore or an import wrote to the notes.
    pub fn changed(&mut self, cx: &mut Context<Self>) {
        for shown in self.live() {
            shown.update(cx, Workspace::changed_elsewhere);
        }
    }

    /// Files that were not on this device came.
    pub fn files_arrived(&mut self, cx: &mut Context<Self>) {
        for shown in self.live() {
            shown.update(cx, |_, cx| cx.emit(WorkspaceEvent::FilesChanged));
        }
    }

    /// Whether the edits of other devices show in the open notes.
    pub fn follow_edits(&mut self, follows: bool, cx: &mut Context<Self>) {
        self.follows = follows;
        for shown in self.live() {
            shown.update(cx, |workspace, _| workspace.follows = follows);
        }
    }
}

/// Hears every press and the wheel in a window, those in the dialogs over it
/// too: they are no part of its view, so listeners on that do not. The keys
/// are heard for all windows, see [`init`].
pub fn watched() -> impl IntoElement {
    canvas(
        |_, _, _| {},
        |_, (), window, _| {
            window.on_mouse_event(|_: &MouseDownEvent, phase, _, cx| heard(phase, cx));
            window.on_mouse_event(|_: &ScrollEvent, phase, _, cx| heard(phase, cx));
        },
    )
    .absolute()
    .size_0()
}

fn heard(phase: DispatchPhase, cx: &mut App) {
    if phase == DispatchPhase::Capture {
        hub(cx).update(cx, |hub, _| hub.touched());
    }
}

#[cfg(test)]
mod tests {
    use app_core::store::NewNote;
    use gpui_kit::TestAppContext;

    use super::*;
    use crate::protecting;
    use crate::session::Key;
    use crate::settings;

    /// Encrypted notes in a folder of their own, and a window that has the
    /// one of them open.
    fn encrypted(
        cx: &mut TestAppContext,
        dir: &std::path::Path,
    ) -> (Entity<Hub>, Entity<Workspace>) {
        cx.update(|cx| {
            settings::init(None, cx);
            init(Some(dir.to_owned()), cx);
            let hub = hub(cx);
            hub.update(cx, Hub::start);
            let notes = hub.read(cx).notes().unwrap();
            protecting::encrypt(&notes, "cedar").unwrap();
            hub.update(cx, Hub::encrypted);
            let new = NewNote::default();
            let id = notes.with(|s| s.store.create_note(&new)).unwrap().id;
            let workspace = cx.new(|cx| Workspace::new(notes, None, cx));
            hub.update(cx, |hub, cx| hub.join(&workspace, cx));
            workspace.update(cx, |workspace, cx| {
                workspace.open(Some(id), cx);
                workspace.edit_body("typed", cx);
            });
            (hub, workspace)
        })
    }

    #[gpui_kit::test]
    fn locking_saves_what_is_typed_first(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (hub, workspace) = encrypted(cx, dir.path());
        cx.update(|cx| {
            assert!(hub.read(cx).lockable());
            // a recovery key nobody saved shows somewhere
            let hold = hub.read(cx).hold();
            assert!(!hub.update(cx, Hub::lock));
            drop(hold);
            assert!(hub.update(cx, Hub::lock));
            assert_eq!(*hub.read(cx).stage(), Stage::Locked);
            let notes = hub.read(cx).notes().unwrap();
            assert!(!notes.is_open());
            notes.unlock(&Key::Password("cedar".into())).unwrap();
            let id = workspace.read(cx).current.as_ref().unwrap().id;
            let note = notes.with(|s| s.store.note(id)).unwrap();
            assert_eq!(note.body, "typed");
        });
    }

    #[gpui_kit::test]
    fn notes_left_alone_lock_once_nothing_is_copied(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (hub, _workspace) = encrypted(cx, dir.path());
        cx.update(|cx| {
            let notes = hub.read(cx).notes().unwrap();
            assert!(!hub.update(cx, Hub::lock_when_due));
            hub.update(cx, |hub, _| {
                hub.active = SystemTime::now() - Duration::from_secs(3600);
            });
            let copying = notes.copying();
            assert!(!hub.update(cx, Hub::lock_when_due));
            drop(copying);
            assert!(hub.update(cx, Hub::lock_when_due));
        });
    }

    #[gpui_kit::test]
    fn what_cannot_be_saved_keeps_the_notes_open_and_says_why(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (hub, workspace) = encrypted(cx, dir.path());
        cx.update(|cx| {
            let notes = hub.read(cx).notes().unwrap();
            // a store that takes no more writes
            let session = notes.close().unwrap();
            assert!(!hub.update(cx, Hub::lock));
            assert_eq!(*hub.read(cx).stage(), Stage::Open);
            assert!(workspace.read(cx).error.is_some());
            *notes.session() = Some(session);
            assert!(hub.update(cx, Hub::lock));
        });
    }
}
