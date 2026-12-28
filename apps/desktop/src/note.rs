// SPDX-License-Identifier: AGPL-3.0-or-later

//! A window with one note: it saves on its own shortly after a change.

use std::path::PathBuf;
use std::time::Duration;

use app_editor::{Editor, EditorEvent};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::{
    Context, Entity, Focusable, SharedString, Subscription, Task, Window, div, prelude::*, px,
};

use crate::look::{Skin, skin};

/// How long after the last key the note is saved.
const SAVE_AFTER: Duration = Duration::from_millis(500);

pub struct NoteWindow {
    editor: Entity<Editor>,
    path: Option<PathBuf>,
    skin: Skin,
    /// The field for a link's address, while it is asked.
    link: Option<(Entity<InputState>, Subscription)>,
    /// Why the note could not be read or saved, with its code.
    problem: Option<SharedString>,
    saving: Task<()>,
    _events: Vec<Subscription>,
}

impl NoteWindow {
    pub fn new(path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let skin = skin(std::env::var_os("LIGHT").is_some());
        let (source, problem) = match &path {
            Some(path) => match std::fs::read_to_string(path) {
                Ok(source) => (source, None),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => (String::new(), None),
                Err(err) => (
                    String::new(),
                    Some(problem("could not be opened", &err, "READ")),
                ),
            },
            None => (String::new(), None),
        };
        // a note that could not be read must not be written over
        let path = path.filter(|_| problem.is_none());
        let editor = cx.new(|cx| Editor::new(source, skin.note.clone(), cx));
        window.focus(&editor.focus_handle(cx), cx);
        let events = cx.subscribe_in(&editor, window, |this, _, event, window, cx| match event {
            EditorEvent::Changed => this.save_soon(cx),
            EditorEvent::OpenLink(url) => cx.open_url(url),
            EditorEvent::AskLink(url) => this.ask_link(url, window, cx),
        });
        // what was typed in the last half second
        let closing = cx.on_release(|this, cx| {
            let source = this.editor.read(cx).source().to_owned();
            this.save(source);
        });
        Self {
            editor,
            path,
            skin,
            link: None,
            problem,
            saving: Task::ready(()),
            _events: vec![events, closing],
        }
    }

    fn save_soon(&mut self, cx: &mut Context<Self>) {
        self.saving = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_AFTER).await;
            let _ = this.update(cx, |this, cx| {
                let source = this.editor.read(cx).source().to_owned();
                this.save(source);
                cx.notify();
            });
        });
    }

    fn save(&mut self, source: String) {
        let Some(path) = &self.path else {
            return;
        };
        self.problem = std::fs::write(path, source)
            .err()
            .map(|err| problem("could not be saved", &err, "SAVE"));
    }

    fn ask_link(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        let url = url.to_owned();
        let field = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Link address")
                .default_value(url)
        });
        let events = cx.subscribe_in(&field, window, |this, field, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                let url = field.read(cx).value().to_string();
                this.editor
                    .update(cx, |editor, cx| editor.set_link(&url, cx));
                this.close_link(window, cx);
            }
        });
        window.focus(&field.focus_handle(cx), cx);
        self.link = Some((field, events));
        cx.notify();
    }

    fn close_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.link = None;
        window.focus(&self.editor.focus_handle(cx), cx);
        cx.notify();
    }
}

/// What went wrong, with the code to send back.
fn problem(what: &str, err: &std::io::Error, code: &str) -> SharedString {
    format!("The note {what}. {err} ({code}-{:?})", err.kind()).into()
}

impl Render for NoteWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let skin = &self.skin;
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(skin.surface)
            .font_family(skin.font.clone())
            .text_color(skin.note.text)
            .when_some(self.problem.clone(), |this, problem| {
                this.child(div().p(px(12.)).text_color(skin.danger).child(problem))
            })
            .when_some(self.link.as_ref(), |this, (field, _)| {
                this.child(
                    div()
                        .id("link")
                        .p(px(8.))
                        .bg(skin.raised)
                        .border_b_1()
                        .border_color(skin.border)
                        .on_key_down(cx.listener(
                            |this, event: &gpui_kit::KeyDownEvent, window, cx| {
                                if event.keystroke.key == "escape" {
                                    this.close_link(window, cx);
                                }
                            },
                        ))
                        .child(Input::new(field)),
                )
            })
            .child(div().flex_1().min_h_0().child(self.editor.clone()))
    }
}
