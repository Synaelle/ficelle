// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the updates ask in the middle of the window: a critical fix, a
//! backup before a big step, each step of changing channel, what pacman says
//! while it installs, and the welcome of a nightly.

use std::time::Duration;

use gpui_kit::component::dialog::DialogId;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::{WindowExt, dialog::Dialog};
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, FontWeight, Role, ScrollHandle, SharedString, Task,
    TestSupportExt as _, Window, div, prelude::*,
};

use super::{Channel, Step, Updates, is_nightly, own, updates};
use crate::backup_dialog::make_then;
use crate::backups::backups;
use crate::dialogs::{ask, buttons, dressed};
use crate::errors::{Shown, shown};
use crate::hub::hub;
use crate::look::{s, skin};
use crate::session::Failure;
use crate::settings::{self, prefs};
use crate::text::{fill, t};
use crate::ui::{TextButton, button};

/// Going back starts after this many seconds, so that the warning is read
/// first.
const WAIT: u8 = 5;
/// Another question is open: this one looks again.
const LOOK_AGAIN: Duration = Duration::from_secs(1);

/// What is asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum What {
    Welcome,
    Critical,
    Step(Step),
    Package,
}

/// What there is to ask now, the most pressing first.
fn wanted(updates: &Updates, cx: &App) -> Option<What> {
    if updates.run.is_some() {
        return Some(What::Package);
    }
    if let Some(step) = updates.step {
        return Some(What::Step(step));
    }
    if updates.critical.is_some() {
        return Some(What::Critical);
    }
    let welcome = is_nightly(own::version()) && !prefs(cx).beta_welcomed;
    welcome.then_some(What::Welcome)
}

/// Opens the questions over the window it was made in, while the notes are
/// open.
pub struct Asks {
    updates: Entity<Updates>,
    open: Option<(What, DialogId)>,
    waiting: Task<()>,
}

impl Asks {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let updates = updates(cx);
        cx.observe_in(&updates, window, |this, _, window, cx| {
            this.follow(window, cx);
        })
        .detach();
        // the notes were locked: what is asked waits for them
        cx.on_release_in(window, |this, window, cx| {
            if let Some((_, id)) = this.open.take() {
                window.close_dialog_by_id(id, cx);
            }
        })
        .detach();
        // once the window has its first picture, a dialog has where to go
        cx.defer_in(window, Self::follow);
        Self {
            updates,
            open: None,
            waiting: Task::ready(()),
        }
    }

    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = wanted(self.updates.read(cx), cx);
        if wanted == self.open.map(|(what, _)| what) {
            return;
        }
        if let Some((_, id)) = self.open.take() {
            window.close_dialog_by_id(id, cx);
        }
        let Some(what) = wanted else {
            return;
        };
        // nobody asked for these two: they cut no other question short
        if matches!(what, What::Critical | What::Welcome) && window.has_active_dialog(cx) {
            self.waiting = cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(LOOK_AGAIN).await;
                let _ = this.update_in(cx, Self::follow);
            });
            return;
        }
        let view = cx.new(|cx| Question::new(what, window, cx));
        let held = view.clone();
        let id = window.open_dialog(cx, move |dialog, _, cx| dialog_of(what, &held, dialog, cx));
        self.open = Some((what, id));
    }
}

fn dialog_of(what: What, view: &Entity<Question>, dialog: Dialog, cx: &App) -> Dialog {
    let closes = view.read(cx).closes(cx);
    let width = match what {
        What::Welcome => 420.,
        What::Critical => 440.,
        What::Step(_) => 460.,
        What::Package => 520.,
    };
    dressed(dialog, width, cx)
        .close_button(false)
        .centered()
        .keyboard(closes)
        .overlay_closable(closes)
        // Enter presses the button that has the keys, and nothing else
        .on_ok(|_, _, _| false)
        .on_close(move |_, _, cx| {
            if let What::Step(step) = what {
                updates(cx).update(cx, |updates, cx| {
                    if updates.step == Some(step) {
                        updates.close_step(cx);
                    }
                });
            }
        })
        .child(view.clone())
}

/// Without word of the sync, changes made here may still wait to be sent.
fn safety(cx: &App) -> Safety {
    let notes = hub(cx).read(cx).notes();
    let linked = notes.is_some_and(|notes| {
        notes
            .quietly(|s| s.store.server_linked())
            .unwrap_or_default()
    });
    if linked {
        Safety::Uploading
    } else {
        Safety::None
    }
}

/// Where the notes are on a sync server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Safety {
    /// There is none.
    None,
    /// Signed in, with changes that are not there yet, or not reached.
    Uploading,
    /// Signed in, and nothing waits to upload.
    #[allow(dead_code, reason = "the sync says it")]
    Synced,
}

struct Question {
    what: What,
    updates: Entity<Updates>,
    /// A backup runs.
    busy: bool,
    problem: Option<Shown>,
    /// Seconds before going back can be pressed.
    left: u8,
    log: ScrollHandle,
    _counting: Task<()>,
}

fn text(of: impl Into<SharedString>) -> Div {
    div().child(of.into())
}

fn title(of: SharedString) -> Div {
    div()
        .text_size(s(18.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(of)
}

fn wrong(error: &Shown, cx: &App) -> AnyElement {
    let said = error.said();
    div()
        .id("ask-error")
        .test_support()
        .role(Role::Alert)
        .aria_label(said.clone())
        .text_color(skin(cx).danger)
        .child(said)
        .into_any_element()
}

/// Nothing changed, and the code of why the backup failed.
fn not_backed_up(failure: &Failure, cx: &App) -> Shown {
    let again = if safety(cx) == Safety::Synced {
        "betaSwitch.failed"
    } else {
        "betaSwitch.failedTryAgain"
    };
    Shown {
        reason: t(again),
        ..shown(failure, "BACKUP")
    }
}

/// Closes a step. Not the dialog alone: the step would still be asked.
fn cancel(name: &str) -> TextButton {
    button("cancel", t(name))
        .tab(1)
        .on_press(|_, _, cx| updates(cx).update(cx, Updates::close_step))
}

impl Question {
    fn new(what: What, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let updates = updates(cx);
        cx.observe(&updates, |_, _, cx| cx.notify()).detach();
        let counting = if what == What::Step(Step::Warn) {
            cx.spawn_in(window, async move |this, cx| {
                for _ in 0..WAIT {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    let counted = this.update(cx, |this, cx| {
                        this.left = this.left.saturating_sub(1);
                        cx.notify();
                    });
                    if counted.is_err() {
                        return;
                    }
                }
            })
        } else {
            Task::ready(())
        };
        Self {
            what,
            updates,
            busy: false,
            problem: None,
            left: WAIT,
            log: ScrollHandle::new(),
            _counting: counting,
        }
    }

    /// Esc and a press beside it close it. Not while something goes on, and
    /// not what needs an answer.
    fn closes(&self, _: &App) -> bool {
        matches!(self.what, What::Step(step) if step != Step::Going) && !self.busy
    }

    fn welcome() -> Vec<AnyElement> {
        vec![
            text(t("beta.nightlyWelcome")).into_any_element(),
            buttons(vec![
                button("welcomed", t("common.ok"))
                    .primary()
                    .on_press(|_, _, cx| {
                        settings::change(cx, |prefs| prefs.beta_welcomed = true);
                        updates(cx).update(cx, |_, cx| cx.notify());
                    })
                    .into_any_element(),
            ]),
        ]
    }

    fn critical(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let updates = self.updates.read(cx);
        let Some(critical) = &updates.critical else {
            return Vec::new();
        };
        let version = critical.version.clone();
        let busy = updates.installing || updates.checking || updates.progress.is_some();
        let says = if !busy {
            t("appUpdate.criticalUpdate")
        } else if let Some(progress) = updates.progress {
            super::words::far(progress)
        } else if updates.package == own::Package::Pacman && !updates.installed {
            t("appUpdate.installing")
        } else {
            t("appUpdate.restarting")
        };
        let error = updates.error.clone();
        let mut parts = vec![
            title(t("appUpdate.criticalTitle")).into_any_element(),
            text(fill("appUpdate.criticalText", &[("version", &version)])).into_any_element(),
        ];
        parts.extend(error.map(|error| wrong(&error, cx)));
        parts.push(buttons(vec![
            button("critical-update", says)
                .primary()
                .disabled(busy)
                .on_press(cx.listener(|this, _, _, cx| {
                    this.updates.update(cx, Updates::update_critical);
                }))
                .into_any_element(),
            button("critical-skip", t("appUpdate.criticalSkip"))
                .tab(1)
                .disabled(busy)
                .on_press(|_, window, cx| {
                    ask(
                        t("appUpdate.criticalSure"),
                        t("appUpdate.criticalSkipConfirm"),
                        true,
                        window,
                        cx,
                        |_, cx| updates_refuse(cx),
                    );
                })
                .into_any_element(),
        ]));
        parts
    }

    /// What pacman says, line by line, until the app starts again.
    fn package(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let look = skin(cx).clone();
        let updates = self.updates.read(cx);
        let Some(run) = &updates.run else {
            return Vec::new();
        };
        let status = t(if updates.installed {
            "appUpdate.restarting"
        } else if run.lines.is_empty() {
            "appUpdate.waitingPassword"
        } else {
            "appUpdate.installing"
        });
        let name = fill("appUpdate.installingVersion", &[("version", &run.version)]);
        // the newest line stays in sight
        self.log.scroll_to_bottom();
        vec![
            title(name.clone()).into_any_element(),
            Progress::new("package-bar")
                .loading(true)
                .h(s(6.))
                .accessibility_label(name)
                .into_any_element(),
            div()
                .id("package-status")
                .test_support()
                .role(Role::Status)
                .aria_label(status.clone())
                .text_size(s(13.))
                .text_color(look.muted)
                .child(status)
                .into_any_element(),
            // as tall from the start: the window does not grow with each line
            div()
                .id("package-log")
                .test_support()
                .role(Role::Log)
                .aria_label(run.lines.join("\n"))
                .h(s(240.))
                .rounded(s(4.))
                .bg(look.hover)
                .px(s(12.))
                .py(s(8.))
                .font_family(look.code_font.clone())
                .text_size(s(13.))
                .track_scroll(&self.log)
                .overflow_y_scroll()
                .children(run.lines.iter().map(|line| text(line.clone())))
                .into_any_element(),
        ]
    }

    /// Asks for a backup before `Step::Join`, `Backup` or `BigJump`. Going on
    /// without one is offered only when the notes are on a sync server and
    /// nothing waits to upload.
    fn backup(&self, step: Step, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let muted = skin(cx).muted;
        let updates = self.updates.read(cx);
        let version = updates.ready.as_ref().map(|own| own.version.clone());
        let jump = step == Step::BigJump;
        let question = match step {
            Step::BigJump => fill(
                "bigJump.message",
                &[
                    ("version", version.as_deref().unwrap_or_default()),
                    ("current", own::version()),
                ],
            ),
            Step::Backup => t("backToStable.backupMessage"),
            _ => t("betaSwitch.nightlyMessage"),
        };
        let safety = safety(cx);
        let mut parts = vec![text(question).into_any_element()];
        let where_else = match safety {
            Safety::None => None,
            Safety::Uploading => Some("betaSwitch.uploading"),
            Safety::Synced => Some("betaSwitch.synced"),
        };
        parts.extend(where_else.map(|key| text(t(key)).text_color(muted).into_any_element()));
        parts.extend(self.problem.as_ref().map(|problem| wrong(problem, cx)));
        let says = t(match (self.busy, jump) {
            (true, _) => "betaSwitch.backingUp",
            (_, true) => "bigJump.backUp",
            _ => "betaSwitch.backUp",
        });
        let mut choices = vec![
            button("back-up", says)
                .primary()
                .disabled(self.busy)
                .on_press(cx.listener(|this, _, window, cx| this.back_up(window, cx)))
                .into_any_element(),
        ];
        if safety == Safety::Synced {
            let says = t(if jump {
                "bigJump.skip"
            } else {
                "betaSwitch.skip"
            });
            choices.push(
                button("without-backup", says)
                    .tab(1)
                    .disabled(self.busy)
                    .on_press(cx.listener(|this, _, _, cx| {
                        this.updates.update(cx, Updates::proceed);
                    }))
                    .into_any_element(),
            );
        }
        choices.push(
            cancel("common.cancel")
                .disabled(self.busy)
                .into_any_element(),
        );
        parts.push(buttons(choices));
        parts
    }

    /// Backs up, then goes on. Backups on a schedule run on the spot, without
    /// them a backup file is made by hand.
    fn back_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.problem = None;
        let own = backups(cx);
        let view = own.read(cx).view.as_ref();
        if view.is_none_or(|view| view.config.is_none()) {
            let updates = self.updates.clone();
            return make_then(window, cx, move |cx| updates.update(cx, Updates::proceed));
        }
        self.busy = true;
        cx.notify();
        let this = cx.weak_entity();
        own.update(cx, |own, cx| {
            own.run(cx, move |done, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.busy = false;
                    cx.notify();
                    match done {
                        Ok(()) => this.updates.update(cx, Updates::proceed),
                        Err(failure) => this.problem = Some(not_backed_up(&failure, cx)),
                    }
                });
            });
        });
    }

    fn step(&self, step: Step, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let wait = |cx: &mut Context<Self>| {
            button("wait", t("backToStable.wait"))
                .tab(1)
                .on_press(cx.listener(|this, _, _, cx| {
                    this.updates.update(cx, |updates, cx| {
                        updates.close_step(cx);
                        updates.set_channel(Channel::Stable, true, cx);
                    });
                }))
        };
        match step {
            Step::Join | Step::Backup | Step::BigJump => self.backup(step, cx),
            Step::Warn => {
                let mut says = t("backToStable.switch").to_string();
                if self.left > 0 {
                    says = format!("{says} ({})", self.left);
                }
                vec![
                    text(t("backToStable.warning")).into_any_element(),
                    buttons(vec![
                        button("switch", says)
                            .tab(2)
                            .disabled(self.left > 0)
                            .on_press(cx.listener(|this, _, _, cx| {
                                this.updates
                                    .update(cx, |updates, cx| updates.show(Step::Backup, cx));
                            }))
                            .into_any_element(),
                        wait(cx).tab(2).into_any_element(),
                        // it installs an older version: the keys start away
                        // from it
                        cancel("common.cancel").tab(0).into_any_element(),
                    ]),
                ]
            }
            Step::Schema => vec![
                text(t("backToStable.schema")).into_any_element(),
                buttons(vec![
                    wait(cx).primary().tab(0).into_any_element(),
                    cancel("common.cancel").into_any_element(),
                ]),
            ],
            Step::Going => {
                let target = self.updates.read(cx).target.as_ref();
                let version = target.map_or("", |own| own.version.as_str());
                let said = fill("backToStable.downloading", &[("version", version)]);
                vec![
                    div()
                        .id("going")
                        .test_support()
                        .role(Role::Status)
                        .aria_label(said.clone())
                        .child(said)
                        .into_any_element(),
                ]
            }
            Step::Failed => {
                let mut parts = vec![
                    text(t("backToStable.failed"))
                        .text_color(skin(cx).danger)
                        .into_any_element(),
                ];
                let error = self.updates.read(cx).error.clone();
                parts.extend(error.map(|error| wrong(&error, cx)));
                parts.push(buttons(vec![
                    cancel("common.close").primary().tab(0).into_any_element(),
                ]));
                parts
            }
        }
    }
}

fn updates_refuse(cx: &mut App) {
    updates(cx).update(cx, Updates::refuse_critical);
}

impl Render for Question {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let parts = match self.what {
            What::Welcome => Self::welcome(),
            What::Critical => self.critical(cx),
            What::Package => self.package(cx),
            What::Step(step) => self.step(step, cx),
        };
        div()
            .id("update-question")
            .test_support()
            .role(Role::Group)
            .flex()
            .flex_col()
            .gap(s(12.))
            .children(parts)
    }
}
