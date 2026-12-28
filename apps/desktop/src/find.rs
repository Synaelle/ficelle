// SPDX-License-Identifier: AGPL-3.0-or-later

//! The bar over a note that finds words in it.

use app_editor::Editor;
use gpui_kit::component::input::{InputEvent, InputState, SelectAll};
use gpui_kit::{
    Context, Entity, EventEmitter, Focusable, KeyDownEvent, Role, SharedString, Subscription,
    TestSupportExt as _, Window, div, prelude::*,
};

use crate::icons::{Icon, icon};
use crate::look::{s, skin};
use crate::text::{fill, t};
use crate::ui::{boxed_field, icon_button};

/// The bar was closed.
pub struct Closed;

pub struct FindBar {
    editor: Entity<Editor>,
    field: Entity<InputState>,
    _events: Vec<Subscription>,
}

impl EventEmitter<Closed> for FindBar {}

impl FindBar {
    pub fn new(
        editor: Entity<Editor>,
        words: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let words = words.to_owned();
        editor.update(cx, |editor, cx| editor.find(&words, cx));
        let field = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t("find.placeholder"))
                .default_value(words)
        });
        let typed = cx.subscribe(&field, |this, field, event, cx| match event {
            InputEvent::Change => {
                let wanted = field.read(cx).value().to_string();
                this.editor
                    .update(cx, |editor, cx| editor.find(&wanted, cx));
            }
            InputEvent::PressEnter { shift, .. } => this.next(*shift, cx),
            _ => {}
        });
        // an edit of the note changes how many there are
        let counted = cx.observe(&editor, |_, _, cx| cx.notify());
        Self {
            editor,
            field,
            _events: vec![typed, counted],
        }
    }

    /// What is looked for, for the next time.
    pub fn words(&self, cx: &gpui_kit::App) -> String {
        self.field.read(cx).value().to_string()
    }

    /// Puts the typing in the field, its words selected.
    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self.field.focus_handle(cx);
        focus.focus(window, cx);
        window.defer(cx, move |window, cx| {
            focus.dispatch_action(&SelectAll, window, cx);
        });
    }

    fn next(&mut self, back: bool, cx: &mut Context<Self>) {
        self.editor
            .update(cx, |editor, cx| editor.find_next(back, cx));
        cx.notify();
    }

    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.update(cx, Editor::end_find);
        window.focus(&self.editor.focus_handle(cx), cx);
        cx.emit(Closed);
    }
}

impl Render for FindBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = skin(cx).clone();
        let (at, total) = self.editor.read(cx).matches();
        let empty = self.field.read(cx).value().is_empty();
        let counter = match (empty, total) {
            (true, _) => SharedString::default(),
            (false, 0) => t("find.none"),
            _ => fill(
                "find.count",
                &[("current", &at.to_string()), ("count", &total.to_string())],
            ),
        };
        div()
            .id("find")
            .test_support()
            .role(Role::Search)
            .aria_label(t("find.label"))
            .flex()
            .flex_none()
            .items_center()
            .gap(s(8.))
            .pl(s(24.))
            .pr(s(12.))
            .py(s(8.))
            .border_b_1()
            .border_color(look.border)
            .text_color(look.muted)
            .text_size(s(14.))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    this.close(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(icon(Icon::Search, s(16.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(look.text)
                    .child(boxed_field(&self.field, t("find.label"), cx)),
            )
            .child(
                div()
                    .min_w(s(64.))
                    .text_right()
                    .text_size(s(12.))
                    .child(counter),
            )
            .when(total > 0, |this| {
                this.child(
                    icon_button("previous", Icon::Up, t("find.previous"))
                        .on_press(cx.listener(|this, _, _, cx| this.next(true, cx))),
                )
                .child(
                    icon_button("next", Icon::Down, t("find.next"))
                        .on_press(cx.listener(|this, _, _, cx| this.next(false, cx))),
                )
            })
            .child(
                icon_button("close-find", Icon::Close, t("common.close"))
                    .on_press(cx.listener(|this, _, window, cx| this.close(window, cx))),
            )
    }
}
