// SPDX-License-Identifier: AGPL-3.0-or-later

//! The bar to find words in a note.

use app_editor::Editor;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::{
    Context, Entity, EventEmitter, Focusable, KeyDownEvent, Subscription, Window, div, prelude::*,
    px,
};

use crate::look::Skin;

/// The bar was closed.
pub struct Closed;

pub struct FindBar {
    editor: Entity<Editor>,
    field: Entity<InputState>,
    skin: Skin,
    _events: Vec<Subscription>,
}

impl EventEmitter<Closed> for FindBar {}

impl FindBar {
    pub fn new(
        editor: Entity<Editor>,
        skin: Skin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = cx.new(|cx| InputState::new(window, cx).placeholder("Find"));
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
            skin,
            _events: vec![typed, counted],
        }
    }

    /// Puts the typing in the field.
    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.field.focus_handle(cx), cx);
    }

    fn next(&mut self, back: bool, cx: &mut Context<Self>) {
        self.editor
            .update(cx, |editor, cx| editor.find_next(back, cx));
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.update(cx, Editor::end_find);
        window.focus(&self.editor.focus_handle(cx), cx);
        cx.emit(Closed);
    }
}

impl Render for FindBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (at, count) = self.editor.read(cx).matches();
        let empty = self.field.read(cx).value().is_empty();
        let counter = match (empty, count) {
            (true, _) => String::new(),
            (false, 0) => "No matches".to_owned(),
            _ => format!("{at} of {count}"),
        };
        let button = |id: &'static str, sign: &'static str| {
            div()
                .id(id)
                .px(px(8.))
                .py(px(4.))
                .rounded(px(4.))
                .hover(|button| button.bg(self.skin.raised))
                .child(sign)
        };
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .p(px(8.))
            .border_b_1()
            .border_color(self.skin.border)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    this.close(window, cx);
                }
            }))
            .child(div().flex_1().child(Input::new(&self.field)))
            .child(
                div()
                    .min_w(px(72.))
                    .text_right()
                    .text_size(px(12.))
                    .child(counter),
            )
            .child(
                button("previous", "\u{2191}")
                    .aria_label("Previous match")
                    .on_click(cx.listener(|this, _, _, cx| this.next(true, cx))),
            )
            .child(
                button("next", "\u{2193}")
                    .aria_label("Next match")
                    .on_click(cx.listener(|this, _, _, cx| this.next(false, cx))),
            )
            .child(
                button("close", "\u{d7}")
                    .aria_label("Close")
                    .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
            )
    }
}
