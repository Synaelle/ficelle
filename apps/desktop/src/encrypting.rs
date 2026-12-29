// SPDX-License-Identifier: AGPL-3.0-or-later

//! Giving the notes a password: when they are encrypted from the settings,
//! and before notes from an old version, which opened without asking, show.
//! First the password, which always opens them, then how they open day to
//! day, and at last the recovery key.

use app_core::commands::vault::Way;
use app_core::keystore::GuardedKeyStore;
use app_core::vault::PIN_LENGTH;
use gpui_kit::component::WindowExt;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{
    AnyElement, App, Context, Entity, EventEmitter, Focusable, FontWeight, Role, SharedString,
    TestSupportExt as _, Window, base, div, prelude::*, px,
};
use zeroize::Zeroizing;

use crate::dialogs::dressed;
use crate::errors::{Shown, shown};
use crate::hub::{Hold, Hub, Stage, hub};
use crate::icons::{Icon, icon};
use crate::knot::knot;
use crate::lock_screen::{card, centred, heading, method, problem, remark, warned};
use crate::look::{s, skin};
use crate::pin_pad::{Chosen, NewPin};
use crate::protecting;
use crate::recovery_key::{RecoveryKey, Saved};
use crate::session::{Failure, Notes};
use crate::settings_window::controls::{Outcome, hidden, muted, outcome, password, tick};
use crate::text::{fill, t};
use crate::ui::button;
use crate::unlocking::keys;

const WIDTH: f32 = 420.;

enum Step {
    Password,
    /// How they open day to day.
    Way,
    Pin(Entity<NewPin>),
    Recovery(Entity<RecoveryKey>),
}

/// What the notes were when it began.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum From {
    /// Open, and not encrypted.
    Plain,
    /// Encrypted, with no password of their own.
    NoPassword,
}

/// It is over, and whether the notes have a password now.
pub struct Done(pub bool);

pub struct Encrypting {
    from: From,
    step: Step,
    password: Entity<InputState>,
    again: Entity<InputState>,
    /// A recovery key is made too.
    recovery: bool,
    /// The ways this device has, the password last.
    ways: Vec<Way>,
    way: Way,
    /// The notes have their password. What failed after it is tried again
    /// alone.
    given: bool,
    busy: bool,
    /// While it works, and while the recovery key shows.
    hold: Option<Hold>,
    error: Option<Shown>,
}

impl EventEmitter<Done> for Encrypting {}

/// Encrypts the notes in a window over this one, then does `done` with
/// whether they were.
pub fn open(
    window: &mut Window,
    cx: &mut App,
    done: impl Fn(bool, &mut Window, &mut App) + 'static,
) {
    let view = cx.new(|cx| Encrypting::new(From::Plain, window, cx));
    window
        .subscribe(&view, cx, move |_, Done(encrypted), window, cx| {
            window.close_dialog(cx);
            done(*encrypted, window, cx);
        })
        .detach();
    window.open_dialog(cx, move |dialog, _, cx| {
        // Escape leaves while nothing is done yet, and is Back after that:
        // it never loses the key nobody has saved
        let leaving = view.clone();
        dressed(dialog, WIDTH, cx)
            .p(px(0.))
            .close_button(false)
            .overlay_closable(false)
            .centered()
            .on_ok(|_, _, _| false)
            .on_cancel(move |_, _, cx| {
                leaving.update(cx, Encrypting::back);
                false
            })
            .child(view.clone())
    });
}

impl Encrypting {
    fn new(from: From, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = |window: &mut Window, cx: &mut Context<Self>| {
            let field = hidden(window, cx);
            cx.subscribe_in(&field, window, |this, _, event, _, cx| match event {
                InputEvent::PressEnter { .. } => this.password_typed(cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            })
            .detach();
            field
        };
        let (password, again) = (field(window, cx), field(window, cx));
        let focus = password.focus_handle(cx);
        window.defer(cx, move |window, cx| focus.focus(window, cx));
        // asks the system's key store, and Windows whether it has Hello
        let found = cx.background_executor().spawn(async {
            let keys = keys();
            let hello = keys
                .guarded
                .as_ref()
                .is_some_and(GuardedKeyStore::available);
            let pin = keys.device.is_some();
            let ways = [
                hello.then_some(Way::Guarded),
                pin.then_some(Way::Pin),
                Some(Way::Password),
            ];
            ways.into_iter().flatten().collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let ways = found.await;
            let _ = this.update(cx, |this, cx| {
                this.way = ways[0];
                this.ways = ways;
                cx.notify();
            });
        })
        .detach();
        Self {
            from,
            step: Step::Password,
            password,
            again,
            recovery: true,
            ways: vec![Way::Password],
            way: Way::Password,
            given: false,
            busy: false,
            hold: None,
            error: None,
        }
    }

    /// For notes that are open and wait for their first password.
    pub fn first_password(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::new(From::NoPassword, window, cx)
    }

    /// One step back, or out before the first. Not while it works, and not
    /// from a key nobody has saved.
    fn back(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.error = None;
        match self.step {
            Step::Recovery(_) => return,
            Step::Pin(_) => self.step = Step::Way,
            Step::Way if self.given => cx.emit(Done(true)),
            Step::Way => self.step = Step::Password,
            Step::Password if self.from == From::Plain => cx.emit(Done(false)),
            Step::Password => {}
        }
        cx.notify();
    }

    fn typed(&self, cx: &App) -> (SharedString, SharedString) {
        (self.password.read(cx).value(), self.again.read(cx).value())
    }

    fn password_typed(&mut self, cx: &mut Context<Self>) {
        let (new, again) = self.typed(cx);
        if problem(&new, &again).is_some() || !matches!(self.step, Step::Password) {
            return;
        }
        self.error = None;
        if self.ways.len() > 1 {
            self.step = Step::Way;
            cx.notify();
        } else {
            self.finish(None, cx);
        }
    }

    fn way_chosen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        if self.way == Way::Pin {
            self.ask_pin(window, cx);
        } else {
            if self.way == Way::Guarded && !crate::hidden() {
                // Windows opens its question behind the app otherwise
                window.activate_window();
            }
            self.finish(None, cx);
        }
    }

    fn ask_pin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pin = cx.new(NewPin::new);
        cx.subscribe(&pin, |this, _, Chosen(pin), cx| {
            this.finish(Some(pin.clone()), cx);
        })
        .detach();
        pin.read(cx).pad.focus_handle(cx).focus(window, cx);
        self.step = Step::Pin(pin);
        cx.notify();
    }

    fn set_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        self.busy = busy;
        self.hold = busy.then(|| hub(cx).read(cx).hold());
        if let Step::Pin(pin) = &self.step {
            let pad = pin.read(cx).pad.clone();
            pad.update(cx, |pad, cx| pad.set_busy(busy, cx));
        }
        cx.notify();
    }

    /// Does all that was chosen. The password goes first, which needs no key
    /// store: a quick way that fails after it leaves the notes encrypted.
    fn finish(&mut self, pin: Option<Zeroizing<String>>, cx: &mut Context<Self>) {
        let hub = hub(cx);
        let Some(notes) = hub.read(cx).notes().filter(|_| !self.busy) else {
            return;
        };
        // the notes are out of reach while they are written again
        if self.from == From::Plain
            && !self.given
            && let Err(error) = hub.update(cx, Hub::save_all)
        {
            self.error = Some(error);
            return cx.notify();
        }
        self.error = None;
        self.set_busy(true, cx);
        let work = Work {
            password: Zeroizing::new(self.password.read(cx).value().to_string()),
            from: self.from,
            given: self.given,
            way: self.way,
            pin,
            recovery: self.recovery,
        };
        let done = cx
            .background_executor()
            .spawn(async move { work.run(&notes) });
        cx.spawn(async move |this, cx| {
            let (given, done) = done.await;
            let _ = this.update(cx, |this, cx| {
                this.given |= given;
                this.set_busy(false, cx);
                this.finished(done, cx);
            });
        })
        .detach();
    }

    fn finished(&mut self, done: Result<Option<String>, Failure>, cx: &mut Context<Self>) {
        let hub = hub(cx);
        if self.given && self.from == From::Plain {
            // what shows behind can lock from now on
            hub.update(cx, Hub::encrypted);
        }
        if hub.read(cx).notes().is_some_and(|notes| !notes.is_open()) {
            // it stopped half way and they did not open again: they do as
            // they would at a start, or say why not
            hub.update(cx, Hub::start);
            if *hub.read(cx).stage() != Stage::Open {
                return cx.emit(Done(false));
            }
        }
        match done {
            Ok(Some(code)) => {
                let key = cx.new(|_| RecoveryKey::new(code));
                self.hold = Some(hub.read(cx).hold());
                cx.subscribe(&key, |this, _, _: &Saved, cx| {
                    this.hold = None;
                    cx.emit(Done(true));
                })
                .detach();
                self.step = Step::Recovery(key);
            }
            Ok(None) => cx.emit(Done(true)),
            // a question of Windows that was closed leaves the choice
            Err(failure) if failure.kind == "cancelled" => self.step = Step::Way,
            Err(failure) => {
                let mut error = shown(&failure, "SETUP");
                if failure.kind == "keyStore" && self.given && self.way != Way::Password {
                    // a Linux desktop with no secret service keeps none
                    let way = self.way;
                    self.ways.retain(|own| *own != way);
                    self.way = Way::Password;
                    error.reason = t("setup.keyStoreFallback");
                }
                if self.given || !matches!(self.step, Step::Password) {
                    self.step = Step::Way;
                }
                self.error = Some(error);
            }
        }
        cx.notify();
    }

    // --- the steps

    fn error(&self, cx: &App) -> Option<AnyElement> {
        outcome(
            "setup-error",
            self.error.clone().map(Outcome::Failed).as_ref(),
            cx,
        )
    }

    fn password_step(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let look = skin(cx).clone();
        let plain = self.from == From::Plain;
        let (title, help) = if plain {
            (t("setup.encryptTitle"), t("setup.encryptHelp"))
        } else {
            (t("setup.upgradeTitle"), t("setup.upgradeHelp"))
        };
        let (new, again) = self.typed(cx);
        let this = cx.weak_entity();
        let recovery = tick(
            "make-recovery",
            t("recovery.create"),
            self.recovery,
            cx,
            move |on, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.recovery = on;
                    cx.notify();
                });
            },
        );
        let about = if self.recovery {
            muted(t("recovery.createHelp"), cx)
        } else {
            muted(t("setup.noRecovery"), cx).text_color(look.warning)
        };
        let next = button("next", t("setup.next"))
            .primary()
            .disabled(problem(&new, &again).is_some() || self.busy)
            .on_press(cx.listener(|this, _, _, cx| this.password_typed(cx)));
        let mut own = vec![
            div()
                .flex()
                .justify_center()
                .child(knot("setup-knot", 48.))
                .into_any_element(),
            heading(title).into_any_element(),
            centred(help, cx).into_any_element(),
        ];
        let name = |own: &str| div().flex().flex_col().gap(s(4.)).child(t(own));
        own.push(
            name("setup.password")
                .child(password(
                    "eye-first",
                    &self.password,
                    t("setup.password"),
                    true,
                    cx,
                ))
                .when(self.ways.len() > 1, |this| {
                    this.child(muted(t("setup.passwordWhy"), cx))
                })
                .into_any_element(),
        );
        own.push(
            name("setup.confirm")
                .child(password(
                    "eye-second",
                    &self.again,
                    t("setup.confirm"),
                    false,
                    cx,
                ))
                .into_any_element(),
        );
        own.extend(remark(&new, &again).map(|said| warned(said, cx).into_any_element()));
        own.push(recovery.into_any_element());
        own.push(about.into_any_element());
        own.extend(self.error(cx));
        own.push(self.foot(next.into_any_element(), plain, cx));
        own
    }

    /// The button that goes on, and Back.
    fn foot(&self, on: AnyElement, back: bool, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .justify_end()
            .gap(s(8.))
            .child(on)
            .when(back, |this| {
                this.child(
                    button("back", t("common.back"))
                        .disabled(self.busy)
                        .on_press(cx.listener(|this, _, _, cx| this.back(cx))),
                )
            })
            .into_any_element()
    }

    fn way_step(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let look = skin(cx).clone();
        let choices = self.ways.iter().enumerate().map(|(at, way)| {
            let way = *way;
            let (drawn, name, help) = match way {
                Way::Guarded => (
                    Icon::Fingerprint,
                    fill("setup.quickBiometric", &[("method", &method())]),
                    t("setup.quickBiometricHelp"),
                ),
                Way::Pin => (
                    Icon::Key,
                    fill("setup.quickPin", &[("count", &PIN_LENGTH.to_string())]),
                    t("setup.quickPinHelp"),
                ),
                _ => (
                    Icon::Lock,
                    t("setup.quickPassword"),
                    t("setup.quickPasswordHelp"),
                ),
            };
            let picked = self.way == way;
            let this = cx.weak_entity();
            base::Radio::new(("way", at))
                .checked(picked)
                .set_position(at + 1, self.ways.len())
                .accessibility_label(name.clone())
                .disabled(self.busy)
                .on_change(move |_, _, _, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.way = way;
                        cx.notify();
                    });
                })
                .flex()
                .items_center()
                .gap(s(12.))
                .p(s(12.))
                .rounded(s(8.))
                .border_1()
                .border_color(if picked { look.accent } else { look.border })
                .when(picked, |this| this.bg(look.accent.opacity(0.08)))
                .focus_visible(|this| this.border_color(look.text))
                .cursor_pointer()
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(s(36.))
                        .rounded(s(4.))
                        .bg(look.raised)
                        .child(icon(drawn, s(18.))),
                )
                .child(
                    div()
                        .min_w_0()
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
                        .child(muted(help, cx)),
                )
        });
        let name = if self.busy {
            t("setup.working")
        } else if self.way == Way::Pin || self.given {
            t("setup.next")
        } else if self.from == From::Plain {
            t("settings.encrypt")
        } else {
            t("setup.start")
        };
        let on = button("next", name)
            .primary()
            .disabled(self.busy)
            .on_press(cx.listener(|this, _, window, cx| this.way_chosen(window, cx)));
        let mut own = vec![
            heading(t("setup.quickTitle")).into_any_element(),
            centred(t("setup.quickHelp"), cx).into_any_element(),
            base::RadioGroup::new("ways")
                .flex()
                .flex_col()
                .gap(s(8.))
                .children(choices)
                .into_any_element(),
        ];
        own.extend(self.error(cx));
        own.push(self.foot(on.into_any_element(), !self.given, cx));
        own
    }

    fn pin_step(&self, pin: &Entity<NewPin>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut own = vec![
            pin.clone().into_any_element(),
            centred(t("setup.quickPinHelp"), cx).into_any_element(),
        ];
        if self.busy {
            own.push(centred(t("setup.working"), cx).into_any_element());
        }
        own.extend(self.error(cx));
        own.push(
            div()
                .flex()
                .justify_center()
                .child(
                    button("back", t("common.back"))
                        .disabled(self.busy)
                        .on_press(cx.listener(|this, _, _, cx| this.back(cx))),
                )
                .into_any_element(),
        );
        own
    }
}

/// What is left to do once everything is chosen.
struct Work {
    password: Zeroizing<String>,
    from: From,
    given: bool,
    way: Way,
    pin: Option<Zeroizing<String>>,
    recovery: bool,
}

impl Work {
    /// Whether the notes have their password now, and the recovery key.
    fn run(&self, notes: &Notes) -> (bool, Result<Option<String>, Failure>) {
        let keys = keys();
        if !self.given {
            let given = match self.from {
                From::Plain => protecting::encrypt(notes, &self.password).map(Ok),
                From::NoPassword => protecting::give_password(notes, &self.password, &keys),
            };
            match given {
                Ok(Ok(())) => {}
                Ok(Err(failure)) => return (true, Err(failure)),
                Err(failure) => return (false, Err(failure)),
            }
        }
        let proof = Some(self.password.as_str());
        if self.way != Way::Password {
            let pin = self.pin.as_ref().map(|pin| pin.as_str());
            if let Err(failure) = protecting::set_way(notes, self.way, proof, pin, &keys) {
                return (true, Err(failure));
            }
        }
        let code = self
            .recovery
            .then(|| protecting::create_recovery(notes, proof, &keys));
        (true, code.transpose())
    }
}

impl Render for Encrypting {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let parts = match &self.step {
            Step::Password => self.password_step(cx),
            Step::Way => self.way_step(cx),
            Step::Pin(pin) => self.pin_step(&pin.clone(), cx),
            Step::Recovery(key) => vec![key.clone().into_any_element()],
        };
        let name = if self.from == From::Plain {
            t("setup.encryptTitle")
        } else {
            t("setup.upgradeTitle")
        };
        let inside = div()
            .id("setup")
            .test_support()
            .role(Role::Group)
            .aria_label(name)
            .flex()
            .flex_col()
            .gap(s(16.))
            .p(s(32.))
            .children(parts);
        if self.from == From::Plain {
            inside.into_any_element()
        } else {
            card("setup-screen", WIDTH, inside, cx).into_any_element()
        }
    }
}
