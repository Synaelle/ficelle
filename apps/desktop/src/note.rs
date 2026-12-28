// SPDX-License-Identifier: AGPL-3.0-or-later

//! A window with one note: it saves on its own shortly after a change.

use std::io::{Error, ErrorKind};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use app_editor::{Editor, EditorEvent};
use gpui_kit::{
    Context, Entity, Focusable, KeyDownEvent, SharedString, Subscription, Task, Window, div,
    prelude::*, px,
};

use crate::clipboard::{self, Pasted};
use crate::dialogs::ask_texts;
use crate::files::{Folder, stays_inside};
use crate::find::{Closed, FindBar};
use crate::links::on_the_web;
use crate::look::skin;
use crate::menus;

/// How long after the last key the note is saved.
const SAVE_AFTER: Duration = Duration::from_millis(500);

pub struct NoteWindow {
    editor: Entity<Editor>,
    path: Option<PathBuf>,
    /// The note's file as it was last read or saved.
    kept: String,
    find: Option<(Entity<FindBar>, Subscription)>,
    /// Why the note could not be read or saved, with its code.
    problem: Option<SharedString>,
    saving: Task<()>,
    _events: Vec<Subscription>,
}

impl NoteWindow {
    pub fn new(path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let look = skin(cx).note.clone();
        let path = Some(path);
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
        let editor = cx.new(|cx| Editor::new(source, look, cx));
        let copies = clipboard::copies(cx);
        editor.update(cx, |editor, _| editor.set_clipboard(copies));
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
            EditorEvent::OpenLink { url, .. } if on_the_web(url) => cx.open_url(url),
            // a file or a program is not for a note to start
            EditorEvent::OpenLink { .. } | EditorEvent::Menu { .. } => {}
            EditorEvent::AskLink { url, around, .. } => {
                let editor = this.editor.clone();
                let fields = vec![("Link address".into(), url.clone().into())];
                ask_texts(
                    fields,
                    0,
                    Some(*around),
                    window,
                    cx,
                    move |values, _, cx| {
                        editor.update(cx, |editor, cx| editor.set_link(&values[0], cx));
                    },
                );
            }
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
            let editor = self.editor.clone();
            let bar = cx.new(|cx| FindBar::new(editor, "", window, cx));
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

/// What went wrong, with the code to send back.
fn problem(what: &str, err: &Error, code: &str) -> SharedString {
    format!("The note {what}. {err} ({code}-{:?})", err.kind()).into()
}

impl Render for NoteWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = skin(cx).clone();
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(look.surface)
            .font_family(look.font.clone())
            .text_color(look.text)
            .capture_action(cx.listener(|this, _: &app_editor::Paste, window, cx| {
                if !this.editor.focus_handle(cx).is_focused(window) {
                    return;
                }
                match clipboard::read(cx) {
                    Pasted::Text(text) => clipboard::paste_text(&this.editor, &text, cx),
                    Pasted::Own(markdown) => this
                        .editor
                        .update(cx, |editor, cx| editor.paste_markdown(&markdown, cx)),
                    // there is nowhere to keep a file beside this one
                    Pasted::Sources(_) | Pasted::Nothing => {}
                }
                cx.stop_propagation();
            }))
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
                this.child(div().p(px(12.)).text_color(look.danger).child(problem))
            })
            .child(div().flex_1().min_h_0().child(self.editor.clone()))
            .children(menus::layer(window, cx))
    }
}
