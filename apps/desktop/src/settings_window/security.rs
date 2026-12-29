// SPDX-License-Identifier: AGPL-3.0-or-later

//! The page Security of the settings: encrypting the notes, how they open,
//! when they lock, the recovery key and the password.

use std::rc::Rc;

use app_core::commands::vault::{VaultStatus, Way};
use gpui_kit::component::WindowExt;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{AnyView, App, Context, Entity, Focusable, SharedString, Window, div, prelude::*};
use zeroize::Zeroizing;

use super::controls::{
    self, Group, Outcome, choice_menu, choice_rows, field, group, hidden, inside, muted, outcome,
    password, row,
};
use super::{Held, close, hold, to_end};
use crate::backups::backups;
use crate::dialogs::{ask, ask_hidden, dressed};
use crate::encrypting;
use crate::errors::shown;
use crate::hub::{Hold, Hub, HubEvent, hub};
use crate::icons::Icon;
use crate::lock_screen::{method, problem, remark, warned};
use crate::look::s;
use crate::pin_pad::{Chosen, NewPin};
use crate::protecting;
use crate::recovery_key::{RecoveryKey, Saved};
use crate::session::{Failure, Notes};
use crate::settings::{change, prefs};
use crate::text::{fill, t};
use crate::ui::button;
use crate::unlocking::keys;

/// Minutes after which the notes lock, 0 for never.
const LOCK_AFTER: [u32; 6] = [0, 1, 5, 15, 30, 60];

/// The form that changes the password, open under its row.
struct Changing {
    old: Entity<InputState>,
    new: Entity<InputState>,
    again: Entity<InputState>,
}

/// Asks for the password, then does something with it.
type Proven = dyn Fn(&mut Page, Option<Zeroizing<String>>, &mut Window, &mut Context<Page>);

struct Page {
    /// `None` until it is read.
    status: Option<VaultStatus>,
    changing: Option<Changing>,
    /// A new key, in the place of its row.
    key: Option<Entity<RecoveryKey>>,
    busy: bool,
    /// While it works or a key shows.
    hold: Option<Hold>,
    /// What Windows Hello was asked for, done with the password when it does
    /// not know the notes any more.
    asked: Option<Rc<Proven>>,
    last: Option<Outcome>,
}

pub fn page(window: &mut Window, cx: &mut App) -> AnyView {
    cx.new(|cx| {
        // encrypted, or given back after a failure
        let hub = hub(cx);
        cx.subscribe_in(&hub, window, |this: &mut Page, _, event, window, cx| {
            if *event == HubEvent::Stage {
                this.look_up(window, cx);
            }
        })
        .detach();
        let mut page = Page {
            status: None,
            changing: None,
            key: None,
            busy: false,
            hold: None,
            asked: None,
            last: None,
        };
        page.look_up(window, cx);
        page
    })
    .into()
}

/// The names of its rows, for the search.
pub fn words(cx: &App) -> Vec<SharedString> {
    if !hub(cx).read(cx).lockable() {
        return vec![t("settings.phone.plain"), t("settings.encrypt")];
    }
    [
        "settings.wayTitle",
        "settings.autoLock",
        "settings.lockNow",
        "recovery.heading",
        "settings.password",
    ]
    .map(t)
    .to_vec()
}

fn name_of(way: Way) -> SharedString {
    match way {
        Way::Guarded => fill("settings.way.guarded", &[("method", &method())]),
        Way::Pin => t("settings.way.pin"),
        _ => t("settings.way.password"),
    }
}

/// The ways this device has, and the one in use even when it no longer has.
fn ways(status: &VaultStatus) -> Vec<Way> {
    let guarded = status.biometric_available || status.way == Way::Guarded;
    let pin = status.device_available || status.way == Way::Pin;
    [
        guarded.then_some(Way::Guarded),
        pin.then_some(Way::Pin),
        Some(Way::Password),
    ]
    .into_iter()
    .flatten()
    .collect()
}

impl Page {
    /// Reads how the notes open. It asks the system's key store.
    fn look_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(notes) = hub(cx).read(cx).notes() else {
            return;
        };
        let read = cx
            .background_executor()
            .spawn(async move { protecting::status(&notes, &keys()) });
        cx.spawn_in(window, async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                match read {
                    Ok(status) => this.status = Some(status),
                    Err(failure) => this.last = Outcome::failed(&failure, "SECURITY"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Does something to how the notes are kept, off the window's thread,
    /// then `then` with what came of it.
    fn run<T: Send + 'static>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        work: impl FnOnce(&Notes) -> Result<T, Failure> + Send + 'static,
        then: impl FnOnce(&mut Self, Result<T, Failure>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let Some(notes) = hub(cx).read(cx).notes().filter(|_| !self.fixed()) else {
            return;
        };
        self.busy = true;
        self.last = None;
        // a new key that came after the page was gone would be lost
        self.settle(window, cx);
        // Windows opens its question behind the app otherwise
        if !crate::hidden() {
            window.activate_window();
        }
        cx.notify();
        let done = cx.background_executor().spawn(async move { work(&notes) });
        cx.spawn_in(window, async move |this, cx| {
            let done = done.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                then(this, done, window, cx);
                this.settle(window, cx);
                this.look_up(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Whether nothing else can be done here for now.
    fn fixed(&self) -> bool {
        self.busy || self.key.is_some()
    }

    /// Holds the page, the window and the notes while it is, or lets go.
    fn settle(&mut self, window: &Window, cx: &mut Context<Self>) {
        let held = if self.busy {
            Some(Held::Works)
        } else {
            self.key.as_ref().map(|_| Held::Shows)
        };
        self.hold = held.map(|_| hub(cx).read(cx).hold());
        hold(held, window, cx);
    }

    /// Asks for what proves the right to change something, then does `then`
    /// with it: the password, or nothing when Windows Hello asks by itself.
    fn prove(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl Fn(&mut Self, Option<Zeroizing<String>>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        self.last = None;
        cx.notify();
        let then: Rc<Proven> = Rc::new(then);
        let hello = |own: &VaultStatus| own.way == Way::Guarded;
        if self.status.as_ref().is_some_and(hello) {
            self.asked = Some(then.clone());
            return then(self, None, window, cx);
        }
        Self::ask_password(then, window, cx);
    }

    fn ask_password(then: Rc<Proven>, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity();
        let name = t("settings.currentPasswordPrompt");
        ask_hidden(name, window, cx, move |typed, window, cx| {
            // nothing typed is a cancel
            if !typed.is_empty() {
                let proof = Zeroizing::new(typed.to_owned());
                this.update(cx, |this, cx| then(this, Some(proof), window, cx));
            }
        });
    }

    /// What was asked for with a proof failed. Windows Hello that changed
    /// would never prove anything again: the password does.
    fn refused(
        &mut self,
        failure: &Failure,
        area: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let asked = self.asked.take();
        match asked.filter(|_| failure.kind == "notRemembered") {
            Some(then) => Self::ask_password(then, window, cx),
            None => self.last = Outcome::failed(failure, area),
        }
    }

    // --- how they open

    fn set_way(
        &mut self,
        way: Way,
        pin: Option<Zeroizing<String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.prove(window, cx, move |this, proof, window, cx| {
            let pin = pin.clone();
            this.run(
                window,
                cx,
                move |notes| {
                    let proof = proof.as_ref().map(|own| own.as_str());
                    let pin = pin.as_ref().map(|own| own.as_str());
                    protecting::set_way(notes, way, proof, pin, &keys())
                },
                move |this, done, window, cx| match done {
                    Ok(()) => {
                        this.last = Some(Outcome::done(match way {
                            Way::Guarded => {
                                fill("settings.waySet.guarded", &[("method", &method())])
                            }
                            Way::Pin => t("settings.waySet.pin"),
                            _ => t("settings.waySet.password"),
                        }));
                    }
                    Err(failure) => this.refused(&failure, "SECURITY", window, cx),
                },
            );
        });
    }

    fn pick_way(&mut self, way: Way, window: &mut Window, cx: &mut Context<Self>) {
        if self.fixed() {
            return;
        }
        if way != Way::Pin {
            return self.set_way(way, None, window, cx);
        }
        let new = cx.new(NewPin::new);
        cx.subscribe_in(&new, window, move |this, _, Chosen(pin), window, cx| {
            window.close_dialog(cx);
            this.set_way(way, Some(pin.clone()), window, cx);
        })
        .detach();
        let pad = new.read(cx).pad.focus_handle(cx);
        window.open_dialog(cx, move |dialog, _, cx| {
            dressed(dialog, 340., cx).centered().child(new.clone())
        });
        pad.focus(window, cx);
    }

    // --- the recovery key

    fn make_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prove(window, cx, |this, proof, window, cx| {
            this.run(
                window,
                cx,
                move |notes| {
                    let proof = proof.as_ref().map(|own| own.as_str());
                    protecting::create_recovery(notes, proof, &keys())
                },
                |this, done, window, cx| match done {
                    Ok(code) => this.show_key(code, window, cx),
                    Err(failure) => this.refused(&failure, "RECOVERY", window, cx),
                },
            );
        });
    }

    /// Nothing closes the page or locks the notes until it is saved: it shows
    /// this once.
    fn show_key(&mut self, code: String, window: &mut Window, cx: &mut Context<Self>) {
        let key = cx.new(|_| RecoveryKey::new(code));
        cx.subscribe_in(&key, window, |this, _, _: &Saved, window, cx| {
            this.key = None;
            this.settle(window, cx);
            this.look_up(window, cx);
            cx.notify();
        })
        .detach();
        self.key = Some(key);
        to_end(window, cx);
    }

    fn remove_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prove(window, cx, |this, proof, window, cx| {
            this.run(
                window,
                cx,
                move |notes| {
                    let proof = proof.as_ref().map(|own| own.as_str());
                    protecting::remove_recovery(notes, proof, &keys())
                },
                |this, done, window, cx| match done {
                    Ok(()) => this.last = Some(Outcome::done(t("recovery.removed"))),
                    Err(failure) => this.refused(&failure, "RECOVERY", window, cx),
                },
            );
        });
    }

    /// The one there is stops working: that is asked before.
    fn ask_key(&mut self, remove: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.status.as_ref().is_none_or(|own| !own.recovery) {
            return self.make_key(window, cx);
        }
        let this = cx.entity();
        let name = if remove {
            t("recovery.remove")
        } else {
            t("recovery.replace")
        };
        let question = if remove {
            t("recovery.confirmRemove")
        } else {
            t("recovery.confirmReplace")
        };
        ask(question, name, true, window, cx, move |window, cx| {
            this.update(cx, |this, cx| {
                if remove {
                    this.remove_key(window, cx);
                } else {
                    this.make_key(window, cx);
                }
            });
        });
    }

    // --- the password

    fn open_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.last = None;
        cx.notify();
        if self.changing.take().is_some() {
            return;
        }
        let form = Changing {
            old: hidden(window, cx),
            new: hidden(window, cx),
            again: hidden(window, cx),
        };
        for own in [&form.old, &form.new, &form.again] {
            cx.subscribe_in(own, window, |this, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } => this.change_password(window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            })
            .detach();
        }
        form.old.focus_handle(cx).focus(window, cx);
        to_end(window, cx);
        self.changing = Some(form);
    }

    fn change_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &self.changing else {
            return;
        };
        let value = |own: &Entity<InputState>| Zeroizing::new(own.read(cx).value().to_string());
        let (old, new, again) = (value(&form.old), value(&form.new), value(&form.again));
        if old.is_empty() || problem(&new, &again).is_some() {
            return;
        }
        self.run(
            window,
            cx,
            move |notes| protecting::change_password(notes, &old, &new),
            |this, done, _, cx| {
                this.last = match done {
                    // the old one was wrong: the form stays
                    Err(failure) => Outcome::failed(&failure, "PASSWORD"),
                    Ok(told) => {
                        this.changing = None;
                        match told {
                            Ok(()) => {
                                backups(cx).update(cx, |own, cx| {
                                    own.run_after_password_change(cx);
                                });
                                Some(Outcome::done(t("settings.passwordChanged")))
                            }
                            // the new one is in force all the same
                            Err(failure) => {
                                let mut error = shown(&failure, "BACKUPS");
                                error.reason = format!(
                                    "{} {}",
                                    t("settings.passwordNotInBackups"),
                                    error.reason
                                )
                                .into();
                                Some(Outcome::Failed(error))
                            }
                        }
                    }
                };
            },
        );
    }

    fn form(&self, form: &Changing, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let value = |own: &Entity<InputState>| own.read(cx).value();
        let (new, again) = (value(&form.new), value(&form.again));
        let ready = !value(&form.old).is_empty() && problem(&new, &again).is_none();
        let said = remark(&new, &again);
        let line = |id, own, name: &str, eye| field(t(name), password(id, own, t(name), eye, cx));
        inside()
            .child(line("eye-old", &form.old, "settings.oldPassword", true))
            .child(line("eye-new", &form.new, "settings.newPassword", true))
            .child(line("eye-again", &form.again, "setup.confirm", false))
            .children(said.map(|said| warned(said, cx)))
            .child(
                button("change-password", t("settings.changePassword"))
                    .primary()
                    .disabled(!ready || self.fixed())
                    .on_press(cx.listener(|this, _, window, cx| this.change_password(window, cx))),
            )
    }

    // --- the groups

    fn plain(cx: &mut Context<Self>) -> Group {
        let this = cx.entity();
        let encrypt = button("encrypt", t("settings.encrypt"))
            .icon(Icon::Lock)
            .primary()
            .on_press(move |_, window, cx| {
                let this = this.clone();
                encrypting::open(window, cx, move |encrypted, window, cx| {
                    if encrypted {
                        backups(cx).update(cx, |own, cx| own.run_after_encryption(window, cx));
                    }
                    this.update(cx, |this, cx| {
                        this.last = encrypted.then(|| Outcome::done(t("settings.encrypted")));
                        this.look_up(window, cx);
                        cx.notify();
                    });
                });
            });
        group()
            .note(t("settings.encryptNote"))
            .child(row(t("settings.phone.plain")).control(encrypt))
    }

    fn opens(&self, status: &VaultStatus, cx: &mut Context<Self>) -> Option<Group> {
        let ways = ways(status);
        if ways.len() < 2 {
            return None;
        }
        let picked = ways.iter().position(|way| *way == status.way);
        let names = ways.iter().map(|way| (name_of(*way), None)).collect();
        let this = cx.entity();
        let list = choice_rows("ways", names, picked, cx, move |at, window, cx| {
            let way = ways[at];
            this.update(cx, |this, cx| this.pick_way(way, window, cx));
        });
        let pin = (status.way == Way::Pin).then(|| {
            row(t("pin.change")).control(
                button("change-pin", t("settings.change"))
                    .disabled(self.fixed())
                    .on_press(cx.listener(|this, _, window, cx| {
                        this.pick_way(Way::Pin, window, cx);
                    })),
            )
        });
        Some(
            group()
                .title(t("settings.wayTitle"))
                .child(list)
                .children(pin),
        )
    }

    fn locks(&self, cx: &App) -> Group {
        let now = prefs(cx).auto_lock_minutes;
        let after = choice_menu(
            "lock-after",
            t("settings.autoLock"),
            LOCK_AFTER
                .iter()
                .map(|minutes| match minutes {
                    0 => t("settings.autoLockNever"),
                    minutes => fill(
                        "settings.autoLockMinutes",
                        &[("count", &minutes.to_string())],
                    ),
                })
                .collect(),
            LOCK_AFTER
                .iter()
                .position(|own| *own == now)
                .unwrap_or_default(),
            160.,
            cx,
            |at, _, cx| change(cx, |prefs| prefs.auto_lock_minutes = LOCK_AFTER[at]),
        );
        let lock = button("lock-now", t("sidebar.lock"))
            .icon(Icon::Lock)
            .disabled(self.fixed())
            .on_press(|_, window, cx| {
                // one that is refused says why in the window under this
                close(window, cx);
                hub(cx).update(cx, Hub::lock);
            });
        group()
            .child(row(t("settings.autoLock")).control(after))
            .child(row(t("settings.lockNow")).control(lock))
    }

    fn password_group(&self, status: &VaultStatus, cx: &mut Context<Self>) -> Group {
        let recovery = status.recovery;
        let state = if recovery {
            t("settings.phone.keyCreated")
        } else {
            t("settings.phone.keyNone")
        };
        let make = if recovery {
            t("recovery.replace")
        } else {
            t("recovery.create")
        };
        let key = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(s(8.))
            .child(muted(state, cx))
            .child(
                button("make-key", make)
                    .disabled(self.fixed())
                    .on_press(cx.listener(|this, _, window, cx| this.ask_key(false, window, cx))),
            )
            .when(recovery, |this| {
                this.child(
                    button("remove-key", t("recovery.remove"))
                        .icon(Icon::Trash)
                        .disabled(self.fixed())
                        .on_press(
                            cx.listener(|this, _, window, cx| this.ask_key(true, window, cx)),
                        ),
                )
            });
        let change = if self.changing.is_some() {
            t("common.cancel")
        } else {
            t("settings.change")
        };
        let change = button("password", change)
            .disabled(self.fixed())
            .on_press(cx.listener(|this, _, window, cx| this.open_form(window, cx)));
        group()
            .title(t("settings.phone.groupPassword"))
            .note(if recovery {
                t("recovery.has")
            } else {
                t("recovery.noneNow")
            })
            .child(match &self.key {
                Some(key) => inside().child(key.clone()).into_any_element(),
                None => row(t("recovery.heading")).control(key).into_any_element(),
            })
            .child(row(t("settings.password")).control(change))
            .children(self.changing.as_ref().map(|form| self.form(form, cx)))
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = controls::page("security-page");
        let page = match self.status.take() {
            None => page,
            Some(status) => {
                let page = if status.encrypted {
                    page.children(self.opens(&status, cx))
                        .child(self.locks(cx))
                        .child(self.password_group(&status, cx))
                } else {
                    page.child(Self::plain(cx))
                };
                self.status = Some(status);
                page
            }
        };
        page.children(outcome("security-outcome", self.last.as_ref(), cx))
    }
}
