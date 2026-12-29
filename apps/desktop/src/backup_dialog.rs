// SPDX-License-Identifier: AGPL-3.0-or-later

//! A backup file made by hand, and one put back. Encrypted notes make an
//! encrypted file, with the password they have. What is not encrypted can be
//! sealed with a password of its own. A restore shows what the file holds
//! before anything is written.

use std::path::{Path, PathBuf};

use app_core::backup::{Backup, Manifest, is_encrypted, write_backup_file};
use app_core::clock::{Clock, SystemClock};
use app_core::commands::backup::{Inspected, default_name, inspect};
use app_core::commands::vault::check_password;
use app_core::crypto::KdfParams;
use app_core::store::RestoreReport;
use app_core::vault::Vault;
use gpui_kit::component::WindowExt;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::progress::Progress;
use gpui_kit::{
    AnyElement, App, AppContext, Context, Entity, Role, SharedString, Subscription,
    TestSupportExt as _, Window, div, prelude::*,
};

use crate::backups;
use crate::dialogs::{self, buttons};
use crate::errors::{Shown, shown};
use crate::hub::{Hub, hub};
use crate::icons::Icon;
use crate::look::{s, skin};
use crate::picking;
use crate::session::{Failure, Notes};
use crate::settings::prefs;
use crate::settings_window::controls::{Outcome, hidden, muted, outcome, password, tick};
use crate::text::{count, t};
use crate::ui::button;
use crate::unlocking::least_password;
use crate::when;

const WIDTH: f32 = 480.;

// --- what both of them show

/// Names and what they are, one under the other.
pub fn pairs(rows: Vec<(SharedString, SharedString)>, cx: &App) -> impl IntoElement + use<> {
    let muted = skin(cx).muted;
    let (names, values): (Vec<_>, Vec<_>) = rows.into_iter().unzip();
    let column = || div().flex().flex_col().gap(s(4.));
    div()
        .flex()
        .gap(s(16.))
        .child(column().text_color(muted).children(names))
        .child(column().children(values))
}

/// A line that says how something went, read out as it comes.
pub fn status(text: SharedString) -> impl IntoElement {
    div()
        .id("status")
        .test_support()
        .role(Role::Status)
        .aria_label(text.clone())
        .child(text)
}

/// Something goes on, nobody knows for how long.
pub fn working() -> impl IntoElement {
    Progress::new("working").loading(true).h(s(4.))
}

fn failed(error: Option<&Shown>, cx: &App) -> Option<AnyElement> {
    let error = error.cloned().map(Outcome::Failed);
    outcome("dialog-error", error.as_ref(), cx)
}

fn close_button(name: &str) -> AnyElement {
    button("close", t(name))
        .on_press(|_, window, cx| window.close_dialog(cx))
        .into_any_element()
}

fn number(number: usize) -> SharedString {
    number.to_string().into()
}

// --- making one

/// What a new backup file is sealed with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seal {
    /// The notes are not encrypted: a password of its own, or none.
    Chosen(bool),
    /// The notes are encrypted and have no password.
    Own,
    /// The password of the notes.
    Notes,
}

type Then = Box<dyn FnOnce(&mut App)>;

pub struct MakeBackup {
    notes: Notes,
    seal: Seal,
    password: Entity<InputState>,
    again: Entity<InputState>,
    busy: bool,
    error: Option<Shown>,
    made: Option<Manifest>,
    /// What waits for the file.
    then: Option<Then>,
    _events: Vec<Subscription>,
}

/// Opens the dialog that saves a backup file.
pub fn make(window: &mut Window, cx: &mut App) {
    open(None, window, cx);
}

/// The same for something that waits for a backup: it goes on with `then`
/// once the file is there.
pub fn make_then(window: &mut Window, cx: &mut App, then: impl FnOnce(&mut App) + 'static) {
    open(Some(Box::new(then)), window, cx);
}

fn open(then: Option<Then>, window: &mut Window, cx: &mut App) {
    let Some(notes) = hub(cx).read(cx).notes() else {
        return;
    };
    let vault = notes.quietly(|s| Ok((s.vault.is_encrypted(), s.vault.has_password())));
    let seal = match vault {
        Ok((true, true)) => Seal::Notes,
        Ok((true, false)) => Seal::Own,
        Ok((false, _)) => Seal::Chosen(false),
        Err(_) => return,
    };
    let view = cx.new(|cx| {
        let (password, again) = (hidden(window, cx), hidden(window, cx));
        let events = [&password, &again].map(|field| {
            cx.subscribe_in(
                field,
                window,
                |this: &mut MakeBackup, _, event, _, cx| match event {
                    InputEvent::PressEnter { .. } if this.ready(cx) => this.make(cx),
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            )
        });
        MakeBackup {
            notes,
            seal,
            password,
            again,
            busy: false,
            error: None,
            made: None,
            then,
            _events: events.into(),
        }
    });
    let title = t("backup.makeTitle");
    dialogs::show(title, WIDTH, &view, |view| view.busy, window, cx);
    if seal != Seal::Chosen(false) {
        view.update(cx, |view, cx| view.focus(window, cx));
    }
}

impl MakeBackup {
    /// Puts the caret in the password, once it is drawn.
    fn focus(&self, window: &mut Window, cx: &mut App) {
        let field = self.password.clone();
        window.defer(cx, move |window, cx| {
            field.update(cx, |field, cx| field.focus(window, cx));
        });
    }

    /// Whether what is typed is enough to go on.
    fn ready(&self, cx: &App) -> bool {
        let typed = self.password.read(cx).value();
        let enough = match self.seal {
            Seal::Chosen(false) => true,
            Seal::Notes => !typed.is_empty(),
            Seal::Own | Seal::Chosen(true) => {
                typed.chars().count() >= least_password() && typed == self.again.read(cx).value()
            }
        };
        enough && !self.busy
    }

    /// Asks where the file goes, and writes it.
    fn make(&mut self, cx: &mut Context<Self>) {
        self.busy = true;
        self.error = None;
        cx.notify();
        let sealed = self.seal != Seal::Chosen(false);
        let password = sealed.then(|| self.password.read(cx).value().to_string());
        let checked = (self.seal == Seal::Notes)
            .then_some(())
            .and(password.clone());
        let notes = self.notes.clone();
        cx.spawn(async move |this, cx| {
            let own = notes.clone();
            let right = cx.background_executor().spawn(async move {
                let Some(password) = checked else {
                    return Ok(());
                };
                if check_password(&Vault::open(own.dir())?, &password) {
                    Ok(())
                } else {
                    Err(Failure::new("wrongPassword", "not the notes password"))
                }
            });
            let mut done = right.await.map(|()| None);
            if done.is_ok() {
                let name = default_name(SystemClock.now());
                let picked = cx.update(|cx| picking::new_file(&name, cx)).await;
                done = match picked {
                    Ok(Some(path)) => {
                        let write = async move { write(&notes, &path, password.as_deref()) };
                        cx.background_executor().spawn(write).await.map(Some)
                    }
                    Ok(None) => Ok(None),
                    Err(failure) => Err(failure),
                };
            }
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match done {
                    Ok(made) => {
                        this.made = made;
                        if let Some(then) = this.then.take_if(|_| this.made.is_some()) {
                            cx.defer(then);
                        }
                    }
                    Err(failure) => this.error = Some(shown(&failure, "BACKUP")),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

/// Writes a backup file, the notes held only while they are read.
fn write(notes: &Notes, path: &Path, password: Option<&str>) -> Result<Manifest, Failure> {
    let _copying = notes.copying();
    let (data, blobs) = notes.quietly(|s| Ok((s.store.backup_data()?, s.blobs.clone())))?;
    Ok(write_backup_file(
        &data,
        &blobs,
        path,
        password,
        KdfParams::DEFAULT,
    )?)
}

impl Render for MakeBackup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = div().flex().flex_col().gap(s(12.));
        if let Some(made) = &self.made {
            let files = made.files.to_string();
            let left = Some(made.files_missing).filter(|left| *left > 0);
            let damaged = Some(&made.damaged).filter(|names| !names.is_empty());
            let damaged = damaged.map(|names| backups::damaged(names));
            return body
                .child(status(count(
                    "backup.made",
                    made.notes,
                    &[("files", &files)],
                )))
                .children(left.map(|left| muted(count("backup.filesMissing", left, &[]), cx)))
                .children(failed(damaged.as_ref(), cx))
                .child(buttons(vec![close_button("common.close")]));
        }
        let own = matches!(self.seal, Seal::Own | Seal::Chosen(true));
        let named = |key: &str| t(key);
        let save = if self.busy {
            "backup.making"
        } else {
            "backup.save"
        };
        body.map(|this| match self.seal {
            Seal::Chosen(sealed) => {
                this.child(
                    div()
                        .flex()
                        .child(tick("seal", t("backup.protect"), sealed, cx, {
                            let view = cx.entity();
                            move |on, window, cx| {
                                view.update(cx, |view, cx| {
                                    view.seal = Seal::Chosen(on);
                                    if on {
                                        view.focus(window, cx);
                                    }
                                    cx.notify();
                                });
                            }
                        })),
                )
            }
            Seal::Own => this.child(t("backup.encryptedNoPassword")),
            Seal::Notes => this.child(t("backup.encryptedVault")),
        })
        .when(self.seal == Seal::Notes, |this| {
            let name = named("backups.notesPassword");
            this.child(password("show-password", &self.password, name, true, cx))
        })
        .when(own, |this| {
            let least = count("backup.passwordHelp", least_password(), &[]);
            this.child(name_over(
                "backup.password",
                password(
                    "show-password",
                    &self.password,
                    named("backup.password"),
                    true,
                    cx,
                ),
            ))
            .child(name_over(
                "backup.passwordAgain",
                password(
                    "show-again",
                    &self.again,
                    named("backup.passwordAgain"),
                    false,
                    cx,
                ),
            ))
            .child(muted(least, cx))
        })
        .children(self.busy.then(working))
        .children(failed(self.error.as_ref(), cx))
        .child(buttons(vec![
            button("save-backup", t(save))
                .primary()
                .icon(Icon::Export)
                .disabled(!self.ready(cx))
                .on_press(cx.listener(|this, _, _, cx| this.make(cx)))
                .into_any_element(),
            button("cancel", t("common.cancel"))
                .disabled(self.busy)
                .on_press(|_, window, cx| window.close_dialog(cx))
                .into_any_element(),
        ]))
    }
}

/// A field under its name.
fn name_over(name: &str, field: impl IntoElement) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(s(4.))
        .child(t(name))
        .child(field)
}

// --- putting one back

/// How far a restore is.
enum Step {
    /// The file is looked at.
    Opening,
    /// It is encrypted: its password is asked for.
    Sealed,
    /// The file, away while it is put back, and what it holds.
    Opened(Option<Box<Backup>>, Inspected),
    Restored(RestoreReport),
    /// It could not be opened.
    Refused,
}

pub struct RestoreBackup {
    notes: Notes,
    path: PathBuf,
    password: Entity<InputState>,
    step: Step,
    busy: bool,
    error: Option<Shown>,
    _events: Subscription,
}

/// Asks for a backup file, then opens the dialog that puts it back.
pub fn restore(window: &mut Window, cx: &mut App) {
    let picked = picking::file(t("backup.open"), cx);
    window
        .spawn(cx, async move |cx| {
            let picked = picked.await;
            let _ = cx.update(|window, cx| match picked {
                Ok(Some(path)) => open_restore(path, window, cx),
                Ok(None) => {}
                Err(failure) => {
                    hub(cx).update(cx, |hub, cx| {
                        let title = "backup.restoreTitle";
                        hub.say(backups::toast_of(title, &failure, "RESTORE"), cx);
                    });
                }
            });
        })
        .detach();
}

fn open_restore(path: PathBuf, window: &mut Window, cx: &mut App) {
    let Some(notes) = hub(cx).read(cx).notes() else {
        return;
    };
    let view = cx.new(|cx| {
        let password = hidden(window, cx);
        let events = cx.subscribe(
            &password,
            |this: &mut RestoreBackup, _, event, cx| match event {
                InputEvent::PressEnter { .. } if this.can_open(cx) => this.open(cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            },
        );
        RestoreBackup {
            notes,
            path: PathBuf::new(),
            password,
            step: Step::Opening,
            busy: false,
            error: None,
            _events: events,
        }
    });
    let title = t("backup.restoreTitle");
    dialogs::show(title, WIDTH, &view, |view| view.busy, window, cx);
    view.update(cx, |view, cx| view.look(path, window, cx));
}

impl RestoreBackup {
    /// Starts with a file: asks for its password or opens it.
    fn look(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.path = path;
        self.error = None;
        self.step = Step::Opening;
        self.busy = true;
        self.password
            .update(cx, |field, cx| field.set_value("", window, cx));
        cx.notify();
        // a drive may have to wake up, or the file to come from a cloud
        let path = self.path.clone();
        let sealed = cx
            .background_executor()
            .spawn(async move { is_encrypted(&path) });
        cx.spawn_in(window, async move |this, cx| {
            let sealed = sealed.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match sealed {
                    Ok(true) => {
                        this.step = Step::Sealed;
                        let field = this.password.clone();
                        window.defer(cx, move |window, cx| {
                            field.update(cx, |field, cx| field.focus(window, cx));
                        });
                    }
                    Ok(false) => this.open(cx),
                    Err(err) => this.fail(&err.into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn fail(&mut self, failure: &Failure) {
        self.error = Some(shown(failure, "RESTORE"));
        if matches!(self.step, Step::Opening) {
            self.step = Step::Refused;
        }
    }

    fn can_open(&self, cx: &App) -> bool {
        matches!(self.step, Step::Sealed)
            && !self.busy
            && !self.password.read(cx).value().is_empty()
    }

    /// Opens the file, and counts what of it is here already.
    fn open(&mut self, cx: &mut Context<Self>) {
        self.busy = true;
        self.error = None;
        cx.notify();
        let sealed = matches!(self.step, Step::Sealed);
        let password = sealed.then(|| self.password.read(cx).value().to_string());
        let (notes, path) = (self.notes.clone(), self.path.clone());
        let opened = cx.background_executor().spawn(async move {
            let mut backup = Backup::open(&path, password.as_deref())?;
            let holds = notes.quietly(|s| inspect(&mut backup, &s.store))?;
            Ok((backup, holds))
        });
        cx.spawn(async move |this, cx| {
            let opened = opened.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match opened {
                    Ok((backup, holds)) => {
                        this.step = Step::Opened(Some(Box::new(backup)), holds);
                    }
                    Err(failure) => this.fail(&failure),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Another file in place of this one.
    fn another(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = picking::file(t("backup.open"), cx);
        cx.spawn_in(window, async move |this, cx| {
            let picked = picked.await;
            let _ = this.update_in(cx, |this, window, cx| match picked {
                Ok(Some(path)) => this.look(path, window, cx),
                Ok(None) => {}
                Err(failure) => {
                    this.fail(&failure);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn restore(&mut self, cx: &mut Context<Self>) {
        let Step::Opened(backup, _) = &mut self.step else {
            return;
        };
        let Some(mut backup) = backup.take() else {
            return;
        };
        self.busy = true;
        self.error = None;
        cx.notify();
        let notes = self.notes.clone();
        let restored = cx.background_executor().spawn(async move {
            let report = backups::bring_back(&notes, &mut backup);
            (report, backup)
        });
        cx.spawn(async move |this, cx| {
            let (report, backup) = restored.await;
            // some of it may be here after a failure too
            cx.update(|cx| hub(cx).update(cx, Hub::changed));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match report {
                    Ok(report) => this.step = Step::Restored(report),
                    Err(failure) => {
                        this.fail(&failure);
                        if let Step::Opened(own, _) = &mut this.step {
                            *own = Some(backup);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn holds(holds: &Inspected, cx: &App) -> AnyElement {
        let own = &holds.manifest;
        let mut rows = vec![
            (
                t("backup.madeAt"),
                when::stamp(own.created_at, prefs(cx).clock),
            ),
            (
                t("backup.by"),
                format!("{} {}", own.app, own.app_version).into(),
            ),
            (t("import.notes"), number(own.notes)),
        ];
        // folders are tags since 0.6: a newer backup has none to count
        if own.folders > 0 {
            rows.push((t("import.folders"), number(own.folders)));
        }
        rows.push((t("import.files"), number(own.files)));
        pairs(rows, cx).into_any_element()
    }
}

impl Render for RestoreBackup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = div().flex().flex_col().gap(s(12.));
        let mut actions = Vec::new();
        let close = |name: &str, busy| {
            button("cancel", t(name))
                .disabled(busy)
                .on_press(|_, window, cx| window.close_dialog(cx))
                .into_any_element()
        };
        match &self.step {
            Step::Opening => {}
            Step::Refused => {
                actions.push(
                    button("another", t("backup.another"))
                        .on_press(cx.listener(|this, _, window, cx| this.another(window, cx)))
                        .into_any_element(),
                );
                actions.push(close("common.close", false));
            }
            Step::Sealed => {
                body = body.child(t("backup.needsPassword")).child(password(
                    "show-password",
                    &self.password,
                    t("backup.password"),
                    true,
                    cx,
                ));
                actions.push(
                    button("open-backup", t("backup.open"))
                        .primary()
                        .disabled(!self.can_open(cx))
                        .on_press(cx.listener(|this, _, _, cx| this.open(cx)))
                        .into_any_element(),
                );
                actions.push(close("common.cancel", self.busy));
            }
            Step::Opened(_, holds) => {
                let missing = holds.manifest.notes - holds.present;
                body = body.child(Self::holds(holds, cx));
                if missing == 0 {
                    body = body.child(t("backup.nothing"));
                    actions.push(close("common.close", false));
                } else {
                    if holds.present > 0 {
                        let here = count("backup.present", holds.present, &[]);
                        body = body.child(muted(here, cx));
                    }
                    actions.push(
                        button("restore-backup", count("backup.restore", missing, &[]))
                            .primary()
                            .disabled(self.busy)
                            .on_press(cx.listener(|this, _, _, cx| this.restore(cx)))
                            .into_any_element(),
                    );
                    actions.push(
                        button("another", t("backup.another"))
                            .disabled(self.busy)
                            .on_press(cx.listener(|this, _, window, cx| this.another(window, cx)))
                            .into_any_element(),
                    );
                }
            }
            Step::Restored(report) => {
                body = body.child(status(count("backup.restored", report.notes, &[])));
                let more = [
                    ("backup.skipped", report.skipped),
                    ("backup.filesMissingRestore", report.files_missing),
                ];
                let more = more.into_iter().filter(|(_, number)| *number > 0);
                body = body.children(more.map(|(key, own)| muted(count(key, own, &[]), cx)));
                actions.push(close("common.close", false));
            }
        }
        body.children(self.busy.then(working))
            .children(failed(self.error.as_ref(), cx))
            .child(buttons(actions))
    }
}
