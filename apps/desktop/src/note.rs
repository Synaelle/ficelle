// SPDX-License-Identifier: AGPL-3.0-or-later

//! A window with one note: it saves on its own shortly after a change.

use std::io::{Error, ErrorKind};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use app_editor::{Editor, EditorEvent};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::{
    Context, Entity, Focusable, KeyDownEvent, SharedString, Subscription, Task, Window, div,
    prelude::*, px,
};

use crate::files::{Folder, stays_inside};
use crate::find::{Closed, FindBar};
use crate::look::{Skin, skin};

/// How long after the last key the note is saved.
const SAVE_AFTER: Duration = Duration::from_millis(500);

pub struct NoteWindow {
    editor: Entity<Editor>,
    path: Option<PathBuf>,
    /// The note's file as it was last read or saved.
    kept: String,
    skin: Skin,
    /// The field for a link's address, while it is asked.
    link: Option<(Entity<InputState>, Subscription)>,
    find: Option<(Entity<FindBar>, Subscription)>,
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
                Err(err) if err.kind() == ErrorKind::NotFound => (String::new(), None),
                Err(err) => (
                    String::new(),
                    Some(problem("could not be opened", &err, "READ")),
                ),
            },
            None => (String::new(), None),
        };
        // a note that could not be read must not be written over
        let path = path.filter(|_| problem.is_none());
        let kept = source.clone();
        let editor = cx.new(|cx| Editor::new(source, skin.note.clone(), cx));
        if let Some(folder) = path.as_ref().and_then(|path| path.parent()) {
            let folder = Rc::new(Folder(folder.to_owned()));
            editor.update(cx, |editor, cx| {
                editor.set_notes(folder.clone());
                editor.set_pictures(folder, cx);
            });
        }
        window.focus(&editor.focus_handle(cx), cx);
        let events = cx.subscribe_in(&editor, window, |this, _, event, window, cx| match event {
            EditorEvent::Changed => this.save_soon(cx),
            EditorEvent::OpenLink(url) if on_the_web(url) => cx.open_url(url),
            // a file or a program is not for a note to start
            EditorEvent::OpenLink(_) => {}
            EditorEvent::AskLink(url) => this.ask_link(url, window, cx),
            EditorEvent::OpenNote(title, heading) => this.open_note(title, heading, cx),
        });
        // what was typed in the last half second
        let closing = cx.on_release(|this, cx| {
            let source = this.editor.read(cx).source().to_owned();
            this.save(source);
        });
        Self {
            editor,
            path,
            kept,
            skin,
            link: None,
            find: None,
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
        if source == self.kept {
            return;
        }
        self.problem = write(path, &source, &self.kept)
            .err()
            .map(|err| problem("could not be saved", &err, "SAVE"));
        if self.problem.is_none() {
            self.kept = source;
        }
    }

    fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.is_none() {
            let (editor, skin) = (self.editor.clone(), self.skin.clone());
            let bar = cx.new(|cx| FindBar::new(editor, skin, window, cx));
            let events = cx.subscribe(&bar, |this, _, _: &Closed, cx| {
                this.find = None;
                cx.notify();
            });
            self.find = Some((bar, events));
        }
        if let Some((bar, _)) = &self.find {
            bar.update(cx, |bar, cx| bar.focus(window, cx));
        }
        cx.notify();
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

    /// Opens the note called `title` of the same folder, and goes to a heading
    /// in it.
    fn open_note(&mut self, title: &str, heading: &str, cx: &mut Context<Self>) {
        if !title.is_empty() {
            let source = self.editor.read(cx).source().to_owned();
            self.save(source);
            let name = format!("{title}.md");
            let alone = stays_inside(Path::new(&name)) && !name.contains(['/', '\\']);
            let Some(path) = self.path.as_ref().filter(|_| alone) else {
                return;
            };
            if self.problem.is_some() {
                // what could not be saved is only here
                return cx.notify();
            }
            let path = path.with_file_name(name);
            match std::fs::read_to_string(&path) {
                Ok(source) => {
                    self.path = Some(path);
                    self.kept.clone_from(&source);
                    self.editor.update(cx, |editor, cx| editor.open(source, cx));
                }
                Err(err) => self.problem = Some(problem("could not be opened", &err, "READ")),
            }
        }
        if !heading.is_empty() {
            self.editor.update(cx, |editor, cx| {
                editor.show_heading(heading, cx);
            });
        }
        cx.notify();
    }

    fn close_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.link = None;
        window.focus(&self.editor.focus_handle(cx), cx);
        cx.notify();
    }
}

/// Saves a note whose file was `kept`: one changed by something else since is
/// left as it is. The old file is there until the new one is whole.
fn write(path: &Path, source: &str, kept: &str) -> std::io::Result<()> {
    let now = match std::fs::read_to_string(path) {
        Err(err) if err.kind() == ErrorKind::NotFound => String::new(),
        now => now?,
    };
    if now != kept {
        return Err(Error::new(
            ErrorKind::AlreadyExists,
            "Its file was changed by another program.",
        ));
    }
    let new = path.with_extension("md.part");
    std::fs::write(&new, source)?;
    std::fs::rename(new, path)
}

/// Whether `url` is for the browser or for mail.
fn on_the_web(url: &str) -> bool {
    let scheme = url.split(':').next().unwrap_or_default();
    ["http", "https", "mailto"]
        .iter()
        .any(|known| scheme.eq_ignore_ascii_case(known))
}

/// What went wrong, with the code to send back.
fn problem(what: &str, err: &Error, code: &str) -> SharedString {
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
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if key.key == "f" && key.modifiers.control && !key.modifiers.shift {
                    this.find(window, cx);
                }
                // until there is a button for it
                if key.key == "f2" {
                    this.editor.update(cx, |editor, cx| {
                        editor.set_raw(!editor.raw(), cx);
                    });
                }
            }))
            .children(self.find.as_ref().map(|(bar, _)| bar.clone()))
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
                        .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                            if event.keystroke.key == "escape" {
                                this.close_link(window, cx);
                            }
                        }))
                        .child(Input::new(field)),
                )
            })
            .child(div().flex_1().min_h_0().child(self.editor.clone()))
    }
}
