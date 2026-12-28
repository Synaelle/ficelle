// SPDX-License-Identifier: AGPL-3.0-or-later

//! Pairing with another device: this one shows a code for the other to type,
//! or takes the code that is shown on the other.

use std::time::Duration;

use gpui_kit::component::WindowExt;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{
    AnyElement, App, ClipboardItem, Context, Entity, Focusable, FontWeight, Role, SharedString,
    Task, TestSupportExt as _, Window, div, prelude::*,
};

use super::super::controls::{Outcome, field, muted, outcome};
use crate::dialogs::dressed;
use crate::errors::shown;
use crate::hub::hub;
use crate::icons::{Icon, icon};
use crate::look::{s, skin};
use crate::session::Failure;
use crate::sync::local::{DeviceState, Paired, Pairing};
use crate::sync::state::{apart, engines, syncing};
use crate::text::{fill, t};
use crate::ui::{boxed_field, button, icon_button};

/// Long enough to type a code, short enough to say why nothing comes.
const UNREACHED: Duration = Duration::from_secs(30);

/// The longest name of a device.
pub(super) const NAME: usize = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Side {
    Shows,
    Types,
}

struct Dialog {
    side: Side,
    /// This device's name as the other one shows it: two computers often
    /// have the same.
    name: Entity<InputState>,
    code: Entity<InputState>,
    address: Entity<InputState>,
    /// What is for a device that is not found is unfolded.
    by_address: bool,
    /// Pairing gives the other device every note, kept its own way.
    encrypted: bool,
    /// The code this device was given to show. What is told of an earlier
    /// one is not looked at.
    given: Option<String>,
    /// How it goes with that code.
    showing: Option<Pairing>,
    /// The other side is asked: nothing closes the window meanwhile.
    busy: bool,
    unreached: bool,
    waiting: Task<()>,
    copied: bool,
    paired: Option<Paired>,
    failed: Option<Outcome>,
}

/// Why a pairing failed, some of it in words of its own.
fn explained(failure: &Failure) -> Outcome {
    let mut error = shown(failure, "PAIR");
    if ["wrongCode", "notFound", "serverLinked", "locked"].contains(&failure.kind) {
        error.reason = t(&format!("local.error.{}", failure.kind));
    }
    Outcome::Failed(error)
}

/// `123 456`
fn grouped(code: &str) -> String {
    match code.split_at_checked(3) {
        Some((first, rest)) => format!("{first} {rest}"),
        None => code.to_owned(),
    }
}

/// Takes the code away. On a thread: it may stop listening.
fn hide_code(cx: &App) {
    if let Some(engines) = engines(cx) {
        let turn = engines.local.turn();
        drop(apart(move || engines.local.hide_code(turn)));
    }
}

pub(super) fn open(side: Side, window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| Dialog::new(side, window, cx));
    let first = view.read(cx).code.focus_handle(cx);
    window.open_dialog(cx, move |dialog, _, cx| {
        let (held, busy) = (view.clone(), view.read(cx).busy);
        dressed(dialog, 440., cx)
            .close_button(false)
            .centered()
            .overlay_closable(!busy)
            // Enter in the field of the code is what pairs
            .on_ok(|_, _, _| false)
            .on_cancel(move |_, _, cx| !held.read(cx).busy)
            .on_close(move |_, _, cx| {
                if side == Side::Shows {
                    hide_code(cx);
                }
            })
            .child(view.clone())
    });
    if side == Side::Types {
        window.defer(cx, move |window, cx| first.focus(window, cx));
    }
}

impl Dialog {
    fn new(side: Side, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let own = syncing(cx).read(cx).local.name.clone();
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(own)
                .validate(|typed, _| typed.chars().count() <= NAME)
        });
        cx.subscribe(&name, |this, _, event, cx| {
            if matches!(event, InputEvent::Blur) {
                this.save_name(cx).detach();
            }
        })
        .detach();
        let code = cx.new(|cx| InputState::new(window, cx).mask_pattern("999 999"));
        let address = cx.new(|cx| InputState::new(window, cx));
        for own in [&code, &address] {
            cx.subscribe(own, |this, _, event, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => this.pair(cx),
                _ => {}
            })
            .detach();
        }
        cx.observe(&syncing(cx), |this, _, cx| this.look(cx))
            .detach();
        let mut dialog = Self {
            side,
            name,
            code,
            address,
            by_address: false,
            encrypted: hub(cx).read(cx).lockable(),
            given: None,
            showing: None,
            busy: false,
            unreached: false,
            waiting: Task::ready(()),
            copied: false,
            paired: None,
            failed: None,
        };
        if side == Side::Shows {
            dialog.show_code(cx);
        }
        dialog
    }

    fn close(&self, window: &mut Window, cx: &mut App) {
        if self.side == Side::Shows {
            hide_code(cx);
        }
        window.close_dialog(cx);
    }

    /// Gives this device the name in the field.
    fn save_name(&self, cx: &mut Context<Self>) -> Task<bool> {
        let name = self.name.read(cx).value().trim().to_owned();
        let same = name.is_empty() || name == syncing(cx).read(cx).local.name;
        let Some(engines) = engines(cx).filter(|_| !same) else {
            return Task::ready(true);
        };
        let saved = apart(move || engines.local.rename(&name));
        cx.spawn(async move |this, cx| {
            let Some(Err(err)) = saved.await else {
                return true;
            };
            let _ = this.update(cx, |this, cx| {
                this.failed = Some(explained(&err));
                cx.notify();
            });
            false
        })
    }

    // --- the side that shows the code

    fn show_code(&mut self, cx: &mut Context<Self>) {
        let Some(engines) = engines(cx) else {
            return;
        };
        (self.given, self.showing) = (None, None);
        self.unreached = false;
        self.failed = None;
        cx.notify();
        let turn = engines.local.turn();
        let shown = apart(move || engines.local.show_code(turn));
        self.waiting = cx.spawn(async move |this, cx| {
            let shown = shown.await;
            let going = this.update(cx, |this, cx| {
                match shown {
                    Some(Ok(code)) => this.given = Some(code),
                    Some(Err(err)) => this.failed = Some(explained(&err)),
                    None => {
                        let stopped = Failure::new("unavailable", "the code was not made");
                        this.failed = Some(explained(&stopped));
                    }
                }
                this.look(cx);
                cx.notify();
            });
            if going.is_err() {
                return;
            }
            cx.background_executor().timer(UNREACHED).await;
            let _ = this.update(cx, |this, cx| {
                this.unreached = true;
                cx.notify();
            });
        });
    }

    /// Looks at what became of the code that is shown, and of the device that
    /// is paired.
    fn look(&mut self, cx: &mut Context<Self>) {
        let syncing = syncing(cx);
        let now = &syncing.read(cx).local.pairing;
        if let (Some(given), Some(now)) = (&self.given, now) {
            // an earlier code may still be told of, until this one was
            if self.showing.is_some() || now.code == *given {
                if self.paired.is_none() {
                    self.paired.clone_from(&now.paired);
                }
                self.showing = Some(now.clone());
            }
        }
        cx.notify();
    }

    // --- the side that types it

    fn typed(&self, cx: &App) -> String {
        let typed = self.code.read(cx).value();
        typed.chars().filter(char::is_ascii_digit).collect()
    }

    /// The address counts only while its field is there.
    fn typed_address(&self, cx: &App) -> Option<String> {
        self.by_address
            .then(|| self.address.read(cx).value().trim().to_owned())
    }

    fn ready(&self, cx: &App) -> bool {
        let addressed = self
            .typed_address(cx)
            .is_none_or(|address| !address.is_empty());
        !self.busy && self.typed(cx).len() == 6 && addressed
    }

    fn pair(&mut self, cx: &mut Context<Self>) {
        let Some(engines) = engines(cx).filter(|_| self.ready(cx)) else {
            return;
        };
        let (code, address) = (self.typed(cx), self.typed_address(cx));
        self.busy = true;
        self.failed = None;
        cx.notify();
        let named = self.save_name(cx);
        cx.spawn(async move |this, cx| {
            // the name goes to the other device as they meet
            let done = if named.await {
                apart(move || engines.local.pair(&code, address.as_deref())).await
            } else {
                None
            };
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match done {
                    Some(Ok(paired)) => this.paired = Some(paired),
                    Some(Err(err)) => this.failed = Some(explained(&err)),
                    None => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    // --- what is drawn

    fn title(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let name = match (&self.paired, self.side) {
            (Some(paired), _) => fill("local.pairing.paired", &[("name", &paired.name)]),
            (None, Side::Shows) => t("local.pairing.title"),
            (None, Side::Types) => t("local.code.title"),
        };
        div()
            .flex()
            .items_center()
            .gap(s(8.))
            .child(
                div()
                    .id("pairing-title")
                    .test_support()
                    .role(Role::Heading)
                    .aria_label(name.clone())
                    .flex_1()
                    .min_w_0()
                    .text_size(s(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name),
            )
            .child(
                icon_button("close-pairing", Icon::Close, t("common.close"))
                    .disabled(self.busy)
                    .on_press(cx.listener(|this, _, window, cx| this.close(window, cx))),
            )
    }

    /// What is asked on both sides before they pair.
    fn before(&self, cx: &App) -> impl IntoElement + use<> {
        let kept = if self.encrypted {
            "local.pairing.encryptedHere"
        } else {
            "local.pairing.plainHere"
        };
        let name = t("local.pairing.ownName");
        div()
            .flex()
            .flex_col()
            .gap(s(8.))
            .child(field(name.clone(), boxed_field(&self.name, name, cx)).w_full())
            .child(muted(t(kept), cx))
    }

    /// A line that unfolds what is under it.
    fn fold(&self, name: &str, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = skin(cx).clone();
        let open = self.by_address;
        div()
            .id("pairing-address")
            .test_support()
            .role(Role::Button)
            .aria_label(t(name))
            .aria_expanded(open)
            .tab_index(0)
            .flex()
            .items_center()
            .gap(s(4.))
            .rounded(s(4.))
            .border_1()
            .border_color(gpui_kit::transparent_black())
            .text_color(look.muted)
            .cursor_pointer()
            .hover(|this| this.text_color(look.text))
            .focus_visible(|this| this.border_color(look.accent))
            .on_click(cx.listener(|this, _, _, cx| {
                this.by_address = !this.by_address;
                cx.notify();
            }))
            .child(icon(if open { Icon::Up } else { Icon::Down }, s(16.)))
            .child(t(name))
    }

    fn shown_code(&self, own: &Pairing, cx: &mut Context<Self>) -> AnyElement {
        let look = skin(cx).clone();
        let code = grouped(&own.code);
        let left = format!("{}:{:02}", own.seconds_left / 60, own.seconds_left % 60);
        let left = fill("local.pairing.left", &[("time", &left)]);
        let unreached = self.unreached && !own.reached;
        let error = unreached.then(|| {
            let mut error = shown(&Failure::new("unreached", ""), "PAIR");
            error.reason = t("local.pairing.unreached");
            Outcome::Failed(error)
        });
        div()
            .flex()
            .flex_col()
            .gap(s(8.))
            .child(t("local.pairing.typeOn"))
            .child(
                div()
                    .id("pairing-code")
                    .test_support()
                    .role(Role::Label)
                    .aria_label(code.clone())
                    .py(s(8.))
                    .text_size(s(36.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(code),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(s(8.))
                    .text_color(look.muted)
                    .child(icon(Icon::Syncing, s(16.)))
                    .child(div().flex_1().child(t("local.pairing.waiting")))
                    .child(muted(left, cx)),
            )
            .when(cfg!(windows), |this| {
                this.child(muted(t("local.pairing.windowsFirewall"), cx))
            })
            .children(outcome("unreached", error.as_ref(), cx))
            .children(
                own.address
                    .clone()
                    .map(|address| self.found_at(address, cx)),
            )
            .into_any_element()
    }

    /// Where the other device finds this one when it does not by itself.
    fn found_at(&self, address: String, cx: &mut Context<Self>) -> AnyElement {
        let fold = self.fold("local.pairing.cantFind", cx);
        let copied = if self.copied {
            "local.pairing.copied"
        } else {
            "local.pairing.copy"
        };
        let said: SharedString = address.clone().into();
        div()
            .flex()
            .flex_col()
            .gap(s(8.))
            .child(div().flex().child(fold))
            .when(self.by_address, |this| {
                this.child(muted(t("local.pairing.cantFindHelp"), cx))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(s(8.))
                            .child(
                                div()
                                    .id("own-address")
                                    .test_support()
                                    .aria_label(said.clone())
                                    .flex_1()
                                    .font_family(skin(cx).code_font.clone())
                                    .child(said),
                            )
                            .child(button("copy-address", t(copied)).on_press(cx.listener(
                                move |this, _, _, cx| {
                                    let address = address.clone();
                                    cx.write_to_clipboard(ClipboardItem::new_string(address));
                                    this.copied = true;
                                    cx.notify();
                                },
                            ))),
                    )
            })
            .into_any_element()
    }

    fn shows(&self, cx: &mut Context<Self>) -> AnyElement {
        let body = match &self.showing {
            Some(own) if !own.code.is_empty() => Some(self.shown_code(&own.clone(), cx)),
            Some(own) => own.failed.map(|why| {
                let said = t(&format!("local.pairing.{why}"));
                div()
                    .id("pairing-failed")
                    .test_support()
                    .role(Role::Alert)
                    .aria_label(said.clone())
                    .text_color(skin(cx).danger)
                    .child(said)
                    .into_any_element()
            }),
            None if self.failed.is_some() => None,
            None => Some(muted(t("local.pairing.starting"), cx).into_any_element()),
        };
        div()
            .flex()
            .flex_col()
            .gap(s(16.))
            .child(self.before(cx))
            .children(body)
            .children(outcome("pairing-error", self.failed.as_ref(), cx))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(s(8.))
                    .child(
                        button("new-code", t("local.pairing.newCode"))
                            .on_press(cx.listener(|this, _, _, cx| this.show_code(cx))),
                    )
                    .child(
                        button("cancel", t("common.cancel"))
                            .on_press(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    ),
            )
            .into_any_element()
    }

    fn types(&self, cx: &mut Context<Self>) -> AnyElement {
        let (code, address) = (t("local.code.label"), t("local.code.address"));
        let fold = self.fold("local.code.typeAddress", cx);
        let pair = if self.busy {
            "local.code.pairing"
        } else {
            "local.code.pair"
        };
        div()
            .flex()
            .flex_col()
            .gap(s(16.))
            .child(self.before(cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(s(4.))
                    .child(code.clone())
                    .child(muted(t("local.code.where"), cx))
                    .child(
                        boxed_field(&self.code, code, cx)
                            .text_size(s(20.))
                            .h(s(44.)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(s(8.))
                    .child(div().flex().child(fold))
                    .when(self.by_address, |this| {
                        this.child(
                            field(address.clone(), boxed_field(&self.address, address, cx))
                                .w_full(),
                        )
                    }),
            )
            .children(outcome("pairing-error", self.failed.as_ref(), cx))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(s(8.))
                    .child(
                        button("pair", t(pair))
                            .primary()
                            .disabled(!self.ready(cx))
                            .on_press(cx.listener(|this, _, _, cx| this.pair(cx))),
                    )
                    .child(
                        button("cancel", t("common.cancel"))
                            .disabled(self.busy)
                            .on_press(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    ),
            )
            .into_any_element()
    }

    /// The two are paired: how the first sync goes.
    fn done(&self, paired: &Paired, cx: &mut Context<Self>) -> AnyElement {
        let syncing = syncing(cx);
        let devices = &syncing.read(cx).local.devices;
        let device = devices.iter().find(|device| device.key == paired.key);
        let (drawn, said) = match device.map(|device| device.state) {
            Some(DeviceState::Synced) => (Icon::Check, t("local.state.synced")),
            Some(DeviceState::NeedsUpdate) => (Icon::Warning, t("local.state.needsUpdate")),
            Some(DeviceState::UpdateThis) => (Icon::Warning, t("local.state.updateThis")),
            Some(DeviceState::ClockOff) => (Icon::Warning, t("local.state.clockOff")),
            Some(DeviceState::Failed) => (Icon::Warning, t("local.state.failed")),
            _ => (Icon::Syncing, t("local.pairing.firstSync")),
        };
        div()
            .flex()
            .flex_col()
            .gap(s(16.))
            .child(
                div()
                    .id("first-sync")
                    .test_support()
                    .role(Role::Status)
                    .aria_label(said.clone())
                    .flex()
                    .items_center()
                    .gap(s(8.))
                    .child(icon(drawn, s(16.)))
                    .child(said),
            )
            .child(
                div().flex().justify_end().child(
                    button("done", t("local.pairing.done"))
                        .primary()
                        .on_press(cx.listener(|this, _, window, cx| this.close(window, cx))),
                ),
            )
            .into_any_element()
    }
}

impl Render for Dialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match (self.paired.clone(), self.side) {
            (Some(paired), _) => self.done(&paired, cx),
            (None, Side::Shows) => self.shows(cx),
            (None, Side::Types) => self.types(cx),
        };
        div()
            .id("pairing")
            .test_support()
            .role(Role::Group)
            .aria_label(t("local.pairing.title"))
            .flex()
            .flex_col()
            .gap(s(16.))
            .child(self.title(cx))
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_is_said_in_two_halves() {
        assert_eq!(grouped("123456"), "123 456");
        assert_eq!(grouped(""), "");
    }

    #[test]
    fn a_failure_of_pairing_has_words_of_its_own() {
        let said = |kind| match explained(&Failure::new(kind, "why")) {
            Outcome::Failed(error) => (error.reason.to_string(), error.code.unwrap().to_string()),
            Outcome::Done(_) => unreachable!("it failed"),
        };
        assert_eq!(
            said("wrongCode"),
            ("Wrong code.".into(), "PAIR-WRONG-CODE".into())
        );
        assert_eq!(said("notFound").1, "PAIR-NOT-FOUND");
        assert!(said("notFound").0.starts_with("No device found"));
        assert_eq!(said("network").0, "The other device is unreachable.");
    }
}
