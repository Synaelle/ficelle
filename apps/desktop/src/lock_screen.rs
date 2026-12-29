// SPDX-License-Identifier: AGPL-3.0-or-later

//! What shows while the notes are locked: the way they open day to day, and
//! behind it the password, the recovery key and starting again. It shows for
//! notes that could not be opened too, with why.

use app_core::commands::vault::{VaultStatus, Way};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{
    AnimationExt, AnyElement, App, Context, Div, Entity, FocusHandle, Focusable, FontWeight, Role,
    SharedString, TestSupportExt as _, Window, div, prelude::*,
};
use zeroize::{Zeroize, Zeroizing};

use crate::backups::{Backups, backups};
use crate::errors::{Shown, shown};
use crate::hub::{Hub, hub};
use crate::icons::Icon;
use crate::knot::{UNTIE, knot};
use crate::look::{s, skin};
use crate::motion;
use crate::pin_pad::{PinPad, Typed};
use crate::protecting;
use crate::session::{Failure, Key, Notes};
use crate::settings_window::controls::{Outcome, field, hidden, muted, outcome, password};
use crate::start_again;
use crate::text::{count, fill, t};
use crate::ui::{Seen, boxed_field, button};
use crate::unlocking::{keys, least_password};

/// What a person proves who they are with on this system.
pub fn method() -> SharedString {
    t("unlock.methodWindows")
}

/// The fields for a recovery key and the password that comes after.
struct Recovering {
    code: Entity<InputState>,
    new: Entity<InputState>,
    again: Entity<InputState>,
}

pub struct LockScreen {
    /// Why the notes did not open, for those that no key would.
    broken: Option<Failure>,
    /// `None` until it is read.
    status: Option<VaultStatus>,
    password: Entity<InputState>,
    pad: Entity<PinPad>,
    /// The card's own, and the button's that asks Windows Hello.
    focus: FocusHandle,
    hello: FocusHandle,
    /// The password was chosen over the quicker way.
    typing: bool,
    /// The quicker way is gone, for this time.
    gone: bool,
    /// The other ways show.
    trouble: bool,
    recovering: Option<Recovering>,
    busy: bool,
    /// They are open: the knot lets go, then they show.
    opening: bool,
    error: Option<Shown>,
}

impl LockScreen {
    pub fn new(broken: Option<Failure>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let own = hidden(window, cx);
        cx.subscribe_in(&own, window, |this, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => this.with_password(window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        })
        .detach();
        let pad = cx.new(|cx| PinPad::new(t("pin.label"), cx));
        cx.subscribe_in(&pad, window, |this, _, Typed(pin), window, cx| {
            this.unlock(Key::Pin(pin.to_string()), window, cx);
        })
        .detach();
        let error = broken.as_ref().map(why);
        let mut this = Self {
            broken,
            status: None,
            password: own,
            pad,
            focus: cx.focus_handle(),
            hello: cx.focus_handle(),
            typing: false,
            gone: false,
            trouble: false,
            recovering: None,
            busy: false,
            opening: false,
            error,
        };
        this.focus.focus(window, cx);
        this.look_up(window, cx);
        this
    }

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
            let _ = this.update_in(cx, |this, window, cx| {
                match read {
                    Ok(status) => this.status = Some(status),
                    Err(failure) if this.error.is_none() => this.error = Some(why(&failure)),
                    Err(_) => {}
                }
                this.focus_way(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The quicker way that shows, if any.
    fn quick(&self) -> Option<Way> {
        let way = self.status.as_ref()?.way;
        let quick = matches!(way, Way::Guarded | Way::Pin);
        (quick && !self.gone && self.broken.is_none()).then_some(way)
    }

    /// The keys go to what opens the notes.
    fn focus_way(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.broken.is_some() || self.status.is_none() || self.recovering.is_some() {
            return;
        }
        match self.quick().filter(|_| !self.typing) {
            Some(Way::Pin) => self.pad.focus_handle(cx).focus(window, cx),
            Some(_) => self.hello.focus(window, cx),
            None => self.password.focus_handle(cx).focus(window, cx),
        }
    }

    fn with_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.password.read(cx).value();
        if !typed.is_empty() {
            self.unlock(Key::Password(typed.to_string()), window, cx);
        }
    }

    fn with_hello(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Windows opens its question behind the app otherwise
        if !crate::hidden() {
            window.activate_window();
        }
        self.unlock(Key::Guarded, window, cx);
    }

    fn set_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        self.busy = busy;
        self.pad.update(cx, |pad, cx| pad.set_busy(busy, cx));
        cx.notify();
    }

    fn unlock(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) {
        let tried = match &key {
            Key::Password(_) => Way::Password,
            Key::Pin(_) => Way::Pin,
            Key::Guarded => Way::Guarded,
        };
        // turned on again in the settings, it asks anew
        let changed = self.gone
            && self
                .status
                .as_ref()
                .is_some_and(|own| own.way == Way::Guarded);
        self.run(
            move |notes| {
                let done = notes.unlock(&key);
                if changed && done.is_ok() {
                    // one that stays is only asked for in vain
                    let _ = protecting::forget_hello(notes, &keys());
                }
                if let Key::Password(mut own) | Key::Pin(mut own) = key {
                    own.zeroize();
                }
                // how many tries are left is only known after this one
                let status = done.is_err().then(|| protecting::status(notes, &keys()));
                (done, status.and_then(Result::ok))
            },
            move |this, failure, cx| {
                this.error = Some(match (tried, failure.kind) {
                    (Way::Pin, "wrongPassword") => {
                        this.pad.update(cx, PinPad::refuse);
                        let left = this.status.as_ref().and_then(|own| own.pin_tries_left);
                        said(count("pin.wrong", left.unwrap_or(0).into(), &[]))
                    }
                    (Way::Pin, "notRemembered") => {
                        this.gone = true;
                        said(t("pin.gone"))
                    }
                    // the sealed key will never open again
                    (Way::Guarded, "notRemembered") => {
                        this.gone = true;
                        said(fill("unlock.biometricChanged", &[("method", &method())]))
                    }
                    _ => shown(failure, "UNLOCK"),
                });
            },
            window,
            cx,
        );
    }

    /// Tries to open the notes off the window's thread, then shows them, or
    /// says with `failed` why not.
    fn run(
        &mut self,
        open: impl FnOnce(&Notes) -> (Result<(), Failure>, Option<VaultStatus>) + Send + 'static,
        failed: impl FnOnce(&mut Self, &Failure, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(notes) = hub(cx)
            .read(cx)
            .notes()
            .filter(|_| !self.busy && !self.opening)
        else {
            return;
        };
        self.error = None;
        self.set_busy(true, cx);
        let opened = cx.background_executor().spawn(async move { open(&notes) });
        cx.spawn_in(window, async move |this, cx| {
            let (done, status) = opened.await;
            let lively = this.update_in(cx, |this, window, cx| {
                this.set_busy(false, cx);
                match &done {
                    Ok(()) => this.opening = true,
                    // given up: nothing to say
                    Err(failure) if failure.kind == "cancelled" => {}
                    Err(failure) => {
                        // a way that is gone from the status shows until the
                        // next lock, with why
                        if let (Some(own), Some(now)) = (&mut this.status, status) {
                            own.pin_tries_left = now.pin_tries_left;
                        }
                        failed(this, failure, cx);
                        this.focus_way(window, cx);
                    }
                }
                skin(cx).lively
            });
            if done.is_ok() {
                let recovered = this.update(cx, |this, _| this.recovering.is_some());
                if lively.unwrap_or(false) {
                    cx.background_executor().timer(UNTIE).await;
                }
                let _ = cx.update(|_, cx| {
                    hub(cx).update(cx, Hub::opened);
                    if recovered.unwrap_or(false) {
                        backups(cx).update(cx, Backups::run_after_password_change);
                    }
                });
            }
        })
        .detach();
    }

    // --- the recovery key

    fn start_recovering(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let own = Recovering {
            code: cx.new(|cx| InputState::new(window, cx)),
            new: hidden(window, cx),
            again: hidden(window, cx),
        };
        for field in [&own.code, &own.new, &own.again] {
            cx.subscribe_in(field, window, |this, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } => this.recover(window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            })
            .detach();
        }
        own.code.focus_handle(cx).focus(window, cx);
        self.recovering = Some(own);
        self.error = None;
        cx.notify();
    }

    fn stop_recovering(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.recovering = None;
        self.error = self.broken.as_ref().map(why);
        self.focus_way(window, cx);
        cx.notify();
    }

    fn recover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(own) = &self.recovering else {
            return;
        };
        let value = |field: &Entity<InputState>| field.read(cx).value().to_string();
        let code = Zeroizing::new(value(&own.code));
        let (mut new, again) = (value(&own.new), value(&own.again));
        if code.trim().is_empty() || problem(&new, &again).is_some() {
            return;
        }
        self.run(
            move |notes| {
                let done = protecting::recover(notes, &code, &new, &keys());
                new.zeroize();
                (done, None)
            },
            |this, failure, _| {
                let error = shown(failure, "RECOVER");
                this.error = Some(match failure.kind {
                    "wrongPassword" | "invalid" => Shown {
                        reason: t("recovery.wrongKey"),
                        ..error
                    },
                    _ => error,
                });
            },
            window,
            cx,
        );
    }

    fn recovery_form(&self, own: &Recovering, cx: &mut Context<Self>) -> AnyElement {
        let value = |field: &Entity<InputState>| field.read(cx).value();
        let (new, again) = (value(&own.new), value(&own.again));
        let ready = !value(&own.code).is_empty() && problem(&new, &again).is_none();
        let said = remark(&new, &again);
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(s(12.))
            .child(heading(t("recovery.forgotTitle")))
            .child(centred(t("recovery.forgotHelp"), cx))
            .child(
                field(
                    t("recovery.keyLabel"),
                    boxed_field(&own.code, t("recovery.keyLabel"), cx),
                )
                .w_full(),
            )
            .child(
                field(
                    t("settings.newPassword"),
                    password("eye-new", &own.new, t("settings.newPassword"), true, cx),
                )
                .w_full(),
            )
            .child(
                field(
                    t("setup.confirm"),
                    password("eye-again", &own.again, t("setup.confirm"), false, cx),
                )
                .w_full(),
            )
            .children(said.map(|said| warned(said, cx)))
            .children(self.error(cx))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(s(8.))
                    .child(
                        button("recover", t("unlock.open"))
                            .primary()
                            .disabled(!ready || self.busy)
                            .on_press(cx.listener(|this, _, window, cx| this.recover(window, cx))),
                    )
                    .child(
                        button("stop-recovering", t("common.back"))
                            .disabled(self.busy)
                            .on_press(cx.listener(|this, _, window, cx| {
                                this.stop_recovering(window, cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    // --- the card

    fn error(&self, cx: &App) -> Option<AnyElement> {
        let error = self.error.clone().map(Outcome::Failed);
        let line = outcome("unlock-error", error.as_ref(), cx)?;
        Some(div().text_center().child(line).into_any_element())
    }

    /// The way in that shows, and the line over it.
    fn way(&self, cx: &mut Context<Self>) -> (SharedString, Option<AnyElement>) {
        if let Some(failure) = &self.broken {
            let line = if failure.kind == "notRemembered" {
                t("unlock.keyGoneHelp")
            } else {
                t("unlock.failedHelp")
            };
            let again = button("again", t("unlock.retry"))
                .primary()
                .on_press(|_, _, cx| hub(cx).update(cx, Hub::start));
            let again = div().flex().justify_center().child(again);
            return (line, Some(again.into_any_element()));
        }
        if self.status.is_none() {
            return (SharedString::default(), None);
        }
        match self.quick().filter(|_| !self.typing) {
            Some(Way::Pin) => (t("pin.help"), Some(self.pad.clone().into_any_element())),
            Some(_) => {
                let method = method();
                let hello = button(
                    "unlock-hello",
                    fill("unlock.biometric", &[("method", &method)]),
                )
                .icon(Icon::Fingerprint)
                .primary()
                .large()
                .focus(&self.hello)
                .disabled(self.busy)
                .on_press(cx.listener(|this, _, window, cx| this.with_hello(window, cx)));
                (
                    fill("unlock.guardedHelp", &[("method", &method)]),
                    Some(hello.into_any_element()),
                )
            }
            None => {
                let empty = self.password.read(cx).value().is_empty();
                let own = password("eye", &self.password, t("unlock.password"), true, cx)
                    .h(s(48.))
                    .text_size(s(16.));
                let row = div()
                    .flex()
                    .gap(s(8.))
                    .child(div().flex_1().min_w_0().child(own))
                    .child(
                        button("unlock", t("unlock.submit"))
                            .icon(Icon::Right)
                            .primary()
                            .square()
                            .disabled(empty || self.busy)
                            .on_press(cx.listener(|this, _, window, cx| {
                                this.with_password(window, cx);
                            })),
                    );
                (t("unlock.passwordHelp"), Some(row.into_any_element()))
            }
        }
    }

    /// Goes from the quick way to the password and back.
    fn other_way(&self, cx: &mut Context<Self>) -> Option<Seen> {
        let name = match (self.quick()?, self.typing) {
            (_, false) => t("unlock.usePassword"),
            (Way::Pin, true) => t("pin.use"),
            (_, true) => fill("unlock.biometric", &[("method", &method())]),
        };
        Some(
            link("other-way", name, cx).on_click(cx.listener(|this, _, window, cx| {
                this.typing = !this.typing;
                this.error = None;
                this.focus_way(window, cx);
                cx.notify();
            })),
        )
    }

    fn trouble(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = skin(cx).clone();
        let recovery = self.status.as_ref().is_some_and(|own| own.recovery);
        let own = self.trouble.then(|| {
            div()
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .gap(s(12.))
                .when(recovery, |this| {
                    this.child(
                        button("use-recovery", t("unlock.useRecovery"))
                            .icon(Icon::Key)
                            .on_press(cx.listener(|this, _, window, cx| {
                                this.start_recovering(window, cx);
                            })),
                    )
                })
                .child(centred(t("unlock.syncedHelp"), cx))
                .child(
                    button("start-again", t("unlock.startAgain"))
                        .on_press(|_, window, cx| start_again::ask(window, cx)),
                )
        });
        div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .gap(s(12.))
            .pt(s(12.))
            .border_t_1()
            .border_color(look.border)
            .child(
                link("trouble", t("unlock.trouble"), cx)
                    .aria_expanded(self.trouble)
                    .text_color(look.muted)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.trouble = !this.trouble;
                        cx.notify();
                    })),
            )
            .children(own)
    }
}

/// Why notes that need no key did not open.
fn why(failure: &Failure) -> Shown {
    let error = shown(failure, "UNLOCK");
    let reason = match failure.kind {
        // with no password there is no wrong key: the file is damaged
        "wrongKey" => t("errors.corrupt"),
        "notRemembered" => t("unlock.keyGone"),
        _ => return error,
    };
    Shown { reason, ..error }
}

fn said(reason: SharedString) -> Shown {
    Shown { reason, code: None }
}

/// Why a new password cannot be taken yet.
pub fn problem(new: &str, again: &str) -> Option<SharedString> {
    let least = least_password();
    if new.chars().count() < least {
        Some(count("setup.tooShort", least, &[]))
    } else {
        (new != again).then(|| t("setup.mismatch"))
    }
}

/// The same once there is something to say about what was typed.
pub fn remark(new: &str, again: &str) -> Option<SharedString> {
    if new.is_empty() {
        return None;
    }
    let short = new.chars().count() < least_password();
    problem(new, again).filter(|_| short || !again.is_empty())
}

pub fn warned(text: SharedString, cx: &App) -> impl IntoElement + use<> {
    div()
        .id("password-problem")
        .test_support()
        .role(Role::Status)
        .aria_label(text.clone())
        .text_color(skin(cx).danger)
        .child(text)
}

pub fn heading(text: SharedString) -> impl IntoElement {
    div()
        .id("card-title")
        .test_support()
        .role(Role::Heading)
        .aria_label(text.clone())
        .w_full()
        .text_center()
        .text_size(s(20.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

pub fn centred(text: SharedString, cx: &App) -> Div {
    muted(text, cx).w_full().text_center()
}

/// Words that do something, with no box.
fn link(id: &'static str, name: SharedString, cx: &App) -> Seen {
    let look = skin(cx).clone();
    div()
        .id(id)
        .test_support()
        .role(Role::Button)
        .aria_label(name.clone())
        .tab_index(0)
        .px(s(8.))
        .py(s(4.))
        .rounded(s(4.))
        .border_1()
        .border_color(gpui_kit::transparent_black())
        .text_size(s(14.))
        .text_color(look.link)
        .cursor_pointer()
        .hover(gpui_kit::Styled::underline)
        .focus_visible(|this| this.border_color(look.accent))
        .child(name)
}

/// A card in the middle of the window, over nothing. It scrolls when the
/// window is lower.
pub fn card(id: &'static str, width: f32, inside: impl IntoElement, cx: &App) -> Div {
    let look = skin(cx).clone();
    div()
        .font_family(look.font)
        .size_full()
        .bg(look.bg)
        .text_color(look.text)
        .text_size(s(14.))
        .child(
            div()
                .id(id)
                .test_support()
                .size_full()
                .overflow_y_scroll()
                .child(
                    div()
                        .min_h_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .p(s(16.))
                        .child(
                            div()
                                .w(s(width))
                                .max_w_full()
                                .rounded(s(8.))
                                .border_1()
                                .border_color(look.border)
                                .bg(look.surface)
                                .shadow_lg()
                                .child(inside),
                        ),
                ),
        )
}

impl Render for LockScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let low = self.recovering.is_none() && !self.typing && self.quick() == Some(Way::Pin);
        let side = if low { 74. } else { 102. };
        let mark = if self.opening {
            knot("untied", side).unties()
        } else {
            knot("tied", side).ties()
        };
        let body = if let Some(own) = &self.recovering {
            vec![self.recovery_form(own, cx)]
        } else {
            let (line, way) = self.way(cx);
            let title = if self.broken.is_some() {
                t("unlock.failedTitle")
            } else {
                t("unlock.title")
            };
            let own = div()
                .w_full()
                .flex()
                .flex_col()
                .gap(s(12.))
                .child(heading(title))
                .child(centred(line, cx))
                .children(way)
                .children(self.error(cx))
                .children(
                    self.other_way(cx)
                        .map(|link| div().flex().justify_center().child(link)),
                );
            vec![own.into_any_element(), self.trouble(cx).into_any_element()]
        };
        let gap = if low { 12. } else { 24. };
        let inside = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(s(gap))
            .pt(s(if low { 24. } else { 32. }))
            .px(s(24.))
            .pb(s(16.))
            .child(mark)
            .children(body);
        let screen = card("lock-screen", 380., inside, cx).track_focus(&self.focus);
        if !skin(cx).lively {
            screen.into_any_element()
        } else if self.opening {
            let fades = gpui_kit::Animation::new(UNTIE);
            screen
                .with_animation("opening", fades, |this, at| {
                    this.opacity(1. - ((at - 0.3) / 0.7).max(0.))
                })
                .into_any_element()
        } else {
            motion::arrives(screen, "comes", motion::LOCKED, cx).into_any_element()
        }
    }
}
