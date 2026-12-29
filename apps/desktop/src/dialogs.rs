// SPDX-License-Identifier: AGPL-3.0-or-later

//! The questions the app asks.

use std::rc::Rc;

use gpui_kit::component::WindowExt;
use gpui_kit::component::dialog::{Dialog, DialogEntrance};
use gpui_kit::component::input::{InputEvent, InputState, SelectAll};
use gpui_kit::{
    AnyElement, App, Bounds, Context, Entity, Focusable, FontWeight, Pixels, Role, SharedString,
    Subscription, TestSupportExt as _, Window, div, prelude::*, px,
};

use crate::icons::Icon;
use crate::look::{s, scaled, skin};
use crate::settings_window::controls::password;
use crate::text::t;
use crate::ui::{boxed_field, button, icon_button};

/// A window over the window, as wide as `width` at most.
pub fn dressed(dialog: Dialog, width: f32, cx: &App) -> Dialog {
    let look = skin(cx);
    dialog
        .entrance(DialogEntrance::FadeSlide)
        .w(scaled(width, cx))
        .p(scaled(24., cx))
        .bg(look.surface)
        .border_1()
        .border_color(look.edge)
        .rounded(s(8.))
        .text_size(s(14.))
}

pub fn buttons(children: Vec<AnyElement>) -> AnyElement {
    div()
        .flex()
        .flex_wrap()
        .justify_end()
        .gap(s(8.))
        .pt(s(16.))
        .children(children)
        .into_any_element()
}

/// Asks something, and does `yes` when that is the answer. A question about
/// what cannot be taken back starts on Cancel: Enter by habit keeps all.
pub fn ask(
    question: SharedString,
    confirm: SharedString,
    danger: bool,
    window: &mut Window,
    cx: &mut App,
    yes: impl Fn(&mut Window, &mut App) + 'static,
) {
    let yes = Rc::new(yes);
    window.open_dialog(cx, move |dialog, _, cx| {
        let yes = yes.clone();
        dressed(dialog, 420., cx)
            .close_button(false)
            .centered()
            .child(div().child(question.clone()))
            .child(buttons(vec![
                button("confirm", confirm.clone())
                    .primary()
                    .tab(if danger { 2 } else { 0 })
                    .on_press(move |_, window, cx| {
                        window.close_dialog(cx);
                        yes(window, cx);
                    })
                    .into_any_element(),
                button("cancel", t("common.cancel"))
                    .tab(1)
                    .on_press(|_, window, cx| window.close_dialog(cx))
                    .into_any_element(),
            ]))
    });
}

/// A view in a window over the window, under its title. While `busy` it
/// cannot be closed.
pub fn show<V: Render>(
    title: impl Into<SharedString>,
    width: f32,
    view: &Entity<V>,
    busy: fn(&V) -> bool,
    window: &mut Window,
    cx: &mut App,
) {
    let (title, view) = (title.into(), view.clone());
    // a button that is pressed may be gone after: the keys stay here
    let focus = cx.focus_handle();
    view.update(cx, |_, cx| {
        let focus = focus.clone();
        cx.on_focus_lost(window, move |_, window, cx| focus.focus(window, cx))
            .detach();
    });
    window.open_dialog(cx, move |dialog, _, cx| {
        let busy = busy(view.read(cx));
        let close = icon_button("close-dialog", Icon::Close, t("common.close"))
            .disabled(busy)
            .on_press(|_, window, cx| window.close_dialog(cx));
        let head = div()
            .flex()
            .items_center()
            .gap(s(8.))
            .child(
                div()
                    .flex_1()
                    .text_size(s(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title.clone()),
            )
            .child(close);
        dressed(dialog, width, cx)
            .close_button(false)
            .keyboard(!busy)
            .overlay_closable(!busy)
            .centered()
            // Enter in a field is its view's
            .on_ok(|_, _, _| false)
            .child(
                div()
                    .id("dialog")
                    .test_support()
                    .track_focus(&focus)
                    .role(Role::Group)
                    .aria_label(title.clone())
                    .flex()
                    .flex_col()
                    .gap(s(12.))
                    .child(head)
                    .child(view.clone()),
            )
    });
}

type Answer = Rc<dyn Fn(&[SharedString], &mut Window, &mut App)>;

/// The fields of a question.
struct Asked {
    fields: Vec<(SharedString, Entity<InputState>)>,
    /// What is typed is a password.
    hides: bool,
    answer: Answer,
    _events: Vec<Subscription>,
}

impl Asked {
    fn done(&self, window: &mut Window, cx: &mut Context<Self>) {
        let values: Vec<_> = self
            .fields
            .iter()
            .map(|(_, field)| field.read(cx).value())
            .collect();
        let answer = self.answer.clone();
        window.close_dialog(cx);
        // after the focus is back where it was
        window.defer(cx, move |window, cx| answer(&values, window, cx));
    }
}

impl Render for Asked {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fields = self.fields.iter().map(|(name, field)| {
            let boxed = if self.hides {
                password("eye-asked", field, name.clone(), true, cx)
            } else {
                boxed_field(field, name.clone(), cx)
            };
            div()
                .flex()
                .flex_col()
                .gap(s(8.))
                .child(name.clone())
                .child(boxed)
        });
        div()
            .flex()
            .flex_col()
            .gap(s(16.))
            .children(fields)
            .child(buttons(vec![
                button("ok", t("common.ok"))
                    .primary()
                    .on_press(cx.listener(|this, _, window, cx| this.done(window, cx)))
                    .into_any_element(),
                button("cancel", t("common.cancel"))
                    .on_press(|_, window, cx| window.close_dialog(cx))
                    .into_any_element(),
            ]))
    }
}

/// Asks for lines of text, each with its name and what it starts with. The
/// field `first` has the keys, all of it selected. With `around`, the window
/// stays clear of that part of the page, which it is about.
pub fn ask_texts(
    fields: Vec<(SharedString, SharedString)>,
    first: usize,
    around: Option<Bounds<Pixels>>,
    window: &mut Window,
    cx: &mut App,
    answer: impl Fn(&[SharedString], &mut Window, &mut App) + 'static,
) {
    asked(fields, first, around, false, window, cx, answer);
}

/// Asks for a password. Nothing typed is an empty one.
pub fn ask_hidden(
    name: SharedString,
    window: &mut Window,
    cx: &mut App,
    answer: impl Fn(&str, &mut Window, &mut App) + 'static,
) {
    let fields = vec![(name, SharedString::default())];
    asked(
        fields,
        0,
        None,
        true,
        window,
        cx,
        move |typed, window, cx| {
            answer(&typed[0], window, cx);
        },
    );
}

fn asked(
    fields: Vec<(SharedString, SharedString)>,
    first: usize,
    around: Option<Bounds<Pixels>>,
    hides: bool,
    window: &mut Window,
    cx: &mut App,
    answer: impl Fn(&[SharedString], &mut Window, &mut App) + 'static,
) {
    let asked = cx.new(|cx| {
        let mut events = Vec::new();
        let fields = fields
            .into_iter()
            .map(|(name, value)| {
                let field = cx.new(|cx| {
                    InputState::new(window, cx)
                        .masked(hides)
                        .default_value(value)
                });
                events.push(cx.subscribe_in(
                    &field,
                    window,
                    |this: &mut Asked, _, event, window, cx| {
                        if matches!(event, InputEvent::PressEnter { .. }) {
                            this.done(window, cx);
                        }
                    },
                ));
                (name, field)
            })
            .collect();
        Asked {
            fields,
            hides,
            answer: Rc::new(answer),
            _events: events,
        }
    });
    #[expect(clippy::cast_precision_loss, reason = "a few fields")]
    let high = scaled(110. + 70. * asked.read(cx).fields.len() as f32, cx);
    let field = asked.read(cx).fields[first].1.clone();
    let name = asked.read(cx).fields[first].0.clone();
    window.open_dialog(cx, {
        let asked = asked.clone();
        move |dialog, window, cx| {
            // Enter in a field answers by itself. Left to the dialog too, it
            // would close what is under this one
            let dialog = dressed(dialog, 420., cx)
                .close_button(false)
                .on_ok(|_, _, _| false);
            let dialog = match around {
                Some(about) => dialog.margin_top(beside(about, high, window)),
                None => dialog.centered(),
            };
            dialog.child(
                div()
                    .id("asked")
                    .test_support()
                    .aria_label(name.clone())
                    .child(asked.clone()),
            )
        }
    });
    window.defer(cx, move |window, cx| {
        let focus = field.focus_handle(cx);
        focus.focus(window, cx);
        window.defer(cx, move |window, cx| {
            focus.dispatch_action(&SelectAll, window, cx);
        });
    });
}

/// How far down a window `high` pixels high goes, to be under `about`, or
/// over it when there is more room there.
fn beside(about: Bounds<Pixels>, high: Pixels, window: &Window) -> Pixels {
    let view = window.viewport_size().height;
    let gap = px(8.);
    let top = if about.top() <= view - about.bottom() {
        about.bottom() + gap
    } else {
        about.top() - gap - high
    };
    top.min(view - high - gap * 2.).max(gap * 2.)
}

/// Asks for one line of text.
pub fn ask_text(
    name: SharedString,
    value: SharedString,
    window: &mut Window,
    cx: &mut App,
    answer: impl Fn(&str, &mut Window, &mut App) + 'static,
) {
    ask_texts(
        vec![(name, value)],
        0,
        None,
        window,
        cx,
        move |values, window, cx| {
            answer(&values[0], window, cx);
        },
    );
}
