// SPDX-License-Identifier: AGPL-3.0-or-later

//! A PIN: a dot for each digit and a number pad. Typing works too. The last
//! digit sends it, and the dots empty for the next try.

use std::time::Duration;

use app_core::vault::PIN_LENGTH;
use gpui_kit::{
    Animation, AnimationExt, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    KeyDownEvent, MouseButton, Role, SharedString, TestSupportExt as _, Window, div, prelude::*,
};
use zeroize::Zeroizing;

use crate::icons::{Icon, icon};
use crate::look::{s, skin};
use crate::text::{fill, t};
use crate::ui::ringed;

/// How long the dots shake at a wrong one.
const SHAKES_FOR: Duration = Duration::from_millis(360);

/// All six digits were typed.
pub struct Typed(pub Zeroizing<String>);

pub struct PinPad {
    name: SharedString,
    typed: Zeroizing<String>,
    focus: FocusHandle,
    /// One is being checked.
    busy: bool,
    /// How many were wrong.
    wrong: usize,
}

impl EventEmitter<Typed> for PinPad {}

impl Focusable for PinPad {
    fn focus_handle(&self, _: &gpui_kit::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl PinPad {
    pub fn new(name: SharedString, cx: &mut Context<Self>) -> Self {
        Self {
            name,
            typed: Zeroizing::default(),
            focus: cx.focus_handle(),
            busy: false,
            wrong: 0,
        }
    }

    pub fn set_name(&mut self, name: SharedString, cx: &mut Context<Self>) {
        self.name = name;
        cx.notify();
    }

    /// Takes nothing while one is checked.
    pub fn set_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        self.busy = busy;
        cx.notify();
    }

    /// It was a wrong one: the dots shake.
    pub fn refuse(&mut self, cx: &mut Context<Self>) {
        self.wrong += 1;
        cx.notify();
    }

    fn add(&mut self, digits: &str, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        for digit in digits.chars().filter(char::is_ascii_digit) {
            if self.typed.len() < PIN_LENGTH {
                self.typed.push(digit);
            }
        }
        if self.typed.len() == PIN_LENGTH {
            cx.emit(Typed(std::mem::take(&mut self.typed)));
        }
        cx.notify();
    }

    fn erase(&mut self, cx: &mut Context<Self>) {
        if !self.busy {
            self.typed.pop();
            cx.notify();
        }
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        let held = &key.modifiers;
        if (held.control || held.platform) && key.key == "v" {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                self.add(&text, cx);
            }
        } else if held.control || held.alt || held.platform {
            return;
        } else if key.key == "backspace" {
            self.erase(cx);
        } else if let Some(digit) = key.key_char.as_deref().or(Some(&key.key))
            && digit.len() == 1
            && digit.as_bytes()[0].is_ascii_digit()
        {
            self.add(digit, cx);
        } else {
            return;
        }
        cx.stop_propagation();
    }

    fn dots(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = skin(cx).clone();
        let filled = self.typed.len();
        let dots = (0..PIN_LENGTH).map(|at| {
            div().size(s(14.)).rounded(s(4.)).border_2().map(|this| {
                if at < filled {
                    this.border_color(look.accent).bg(look.accent)
                } else {
                    this.border_color(look.edge)
                }
            })
        });
        let row = div().flex().gap(s(12.)).children(dots);
        let row = if self.wrong > 0 && look.lively {
            row.with_animation(
                ("shake", self.wrong),
                Animation::new(SHAKES_FOR),
                |row, at| {
                    // there and back twice, and still at the end
                    let away = (at * std::f32::consts::TAU * 2.).sin() * 6. * (1. - at);
                    row.relative().left(s(away))
                },
            )
            .into_any_element()
        } else {
            row.into_any_element()
        };
        div()
            .id("pin")
            .test_support()
            .role(Role::PasswordInput)
            .aria_label(self.name.clone())
            .aria_value(format!("{filled}/{PIN_LENGTH}"))
            .track_focus(&self.focus)
            .tab_index(0)
            .px(s(12.))
            .py(s(8.))
            .rounded(s(4.))
            .border_1()
            .border_color(gpui_kit::transparent_black())
            .focus(|this| this.border_color(look.accent.opacity(0.5)))
            .on_key_down(cx.listener(Self::key))
            .child(row)
    }

    /// A key of the pad. The keyboard goes on working: the digits have the
    /// focus still.
    fn pad_key(
        &self,
        id: &'static str,
        name: SharedString,
        cx: &mut Context<Self>,
    ) -> crate::ui::Seen {
        let look = skin(cx).clone();
        let base = div()
            .id(id)
            .test_support()
            .role(Role::Button)
            .aria_label(name)
            .flex()
            .items_center()
            .justify_center()
            .w(s(64.))
            .h(s(48.))
            .rounded(s(4.))
            .border_1()
            .border_color(gpui_kit::transparent_black())
            .text_size(s(22.))
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            });
        if self.busy {
            return base.opacity(0.4);
        }
        ringed(base, cx)
            .cursor_pointer()
            .hover(|this| this.bg(look.text.opacity(0.11)))
            .active(|this| this.bg(look.accent.opacity(0.25)))
    }
}

impl Render for PinPad {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const DIGITS: [&str; 10] = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"];
        let look = skin(cx).clone();
        let digit = |digit: &'static str, cx: &mut Context<Self>| {
            self.pad_key(digit, digit.into(), cx)
                .bg(look.text.opacity(0.06))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.focus.focus(window, cx);
                    this.add(digit, cx);
                }))
                .child(digit)
                .into_any_element()
        };
        let mut keys: Vec<_> = DIGITS[..9].iter().map(|own| digit(own, cx)).collect();
        keys.push(div().w(s(64.)).into_any_element());
        keys.push(digit(DIGITS[9], cx));
        keys.push(
            self.pad_key("erase", t("pin.erase"), cx)
                .text_color(look.muted)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.focus.focus(window, cx);
                    this.erase(cx);
                }))
                .child(icon(Icon::Erase, s(20.)))
                .into_any_element(),
        );
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(s(12.))
            .child(self.dots(cx))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .w(s(64. * 3. + 16. * 2.))
                    .gap_x(s(16.))
                    .gap_y(s(8.))
                    .children(keys),
            )
    }
}

/// A new PIN, typed twice.
pub struct NewPin {
    pub pad: Entity<PinPad>,
    first: Option<Zeroizing<String>>,
    differs: bool,
}

/// Both were the same.
pub struct Chosen(pub Zeroizing<String>);

impl EventEmitter<Chosen> for NewPin {}

impl NewPin {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let pad = cx.new(|cx| PinPad::new(first_name(), cx));
        cx.subscribe(&pad, |this, pad, Typed(pin), cx| {
            this.differs = false;
            match this.first.take() {
                None => this.first = Some(pin.clone()),
                Some(first) if first == *pin => cx.emit(Chosen(first)),
                Some(_) => {
                    this.differs = true;
                    pad.update(cx, PinPad::refuse);
                }
            }
            let name = this.name();
            pad.update(cx, |pad, cx| pad.set_name(name, cx));
            cx.notify();
        })
        .detach();
        Self {
            pad,
            first: None,
            differs: false,
        }
    }

    /// What is asked for now.
    fn name(&self) -> SharedString {
        if self.first.is_some() {
            t("pin.confirm")
        } else {
            first_name()
        }
    }
}

fn first_name() -> SharedString {
    fill("pin.choose", &[("count", &PIN_LENGTH.to_string())])
}

impl Render for NewPin {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = skin(cx).clone();
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(s(12.))
            .child(
                div()
                    .text_size(s(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.name()),
            )
            .child(self.pad.clone())
            .children(self.differs.then(|| {
                let said = t("pin.mismatch");
                div()
                    .id("pin-differs")
                    .test_support()
                    .role(Role::Alert)
                    .aria_label(said.clone())
                    .text_color(look.danger)
                    .child(said)
            }))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui_kit::TestAppContext;

    use super::*;

    #[gpui_kit::test]
    fn a_new_pin_is_the_one_typed_twice(cx: &mut TestAppContext) {
        let pin = cx.new(NewPin::new);
        let chosen = Rc::new(RefCell::new(Vec::new()));
        let heard = chosen.clone();
        cx.update(|cx| {
            cx.subscribe(&pin, move |_, Chosen(pin): &Chosen, _| {
                heard.borrow_mut().push(pin.to_string());
            })
            .detach();
        });
        let types = |digits: &str, cx: &mut TestAppContext| {
            let pad = pin.read_with(cx, |pin, _| pin.pad.clone());
            pad.update(cx, |pad, cx| pad.add(digits, cx));
            cx.run_until_parked();
        };
        // what is no digit is left out, a pasted PIN works
        types("48 29-15", cx);
        types("482916", cx);
        assert!(pin.read_with(cx, |pin, _| pin.differs && pin.first.is_none()));
        types("482915", cx);
        types("4829", cx);
        assert!(chosen.borrow().is_empty());
        types("15", cx);
        assert_eq!(*chosen.borrow(), ["482915"]);
    }
}
