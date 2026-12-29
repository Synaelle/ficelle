// SPDX-License-Identifier: AGPL-3.0-or-later

//! A Markdown or text file opened with the app: the editor for that one
//! file, without the notes. It needs none of them open, and nothing of the
//! file goes to them until the person imports it, which asks for the unlock
//! when they are locked.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use app_core::id::NoteId;
use app_editor::{Editor, EditorEvent, Typing};
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::{
    AnyElement, App, Context, Entity, Focusable, FontWeight, KeyDownEvent, Role, SharedString,
    Subscription, Task, TestSupportExt as _, Window, div, prelude::*, px,
};

use crate::app_windows::{self, framed};
use crate::clipboard::{self, Pasted};
use crate::dialogs::{ask, ask_texts};
use crate::errors::{Shown, shown};
use crate::files::{Folder, stays_inside};
use crate::find::{Closed, FindBar};
use crate::hub::{HubEvent, Stage, hub, watched};
use crate::icons::{Icon, icon};
use crate::links::on_the_web;
use crate::lock_screen::LockScreen;
use crate::look::{Skin, s, skin};
use crate::menus;
use crate::note_view::texts;
use crate::opened_files::{Around, Disk, Opened};
use crate::session::Failure;
use crate::settings::prefs;
use crate::spelling;
use crate::text::{fill, t};
use crate::toasts::Toasts;
use crate::trouble;
use crate::ui::button;
use crate::workspace::{Toast, name_of, note_of_file};

/// The wait after the last key before the file is written, as for notes.
const SAVE_AFTER: Duration = Duration::from_millis(1000);

/// How long the check that says the file is saved is seen.
const SAVED_FOR: Duration = Duration::from_millis(400);

/// Why the file is not written.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Problem {
    /// Another app changed it since.
    Changed,
    /// It was moved or deleted.
    Gone,
    ReadOnly,
    /// The write failed, with its code. The next pause tries again.
    NotSaved(Option<SharedString>),
}

impl Problem {
    fn of(failure: &Failure) -> Self {
        match failure.kind {
            "changedOnDisk" => Self::Changed,
            "fileGone" => Self::Gone,
            "readOnly" => Self::ReadOnly,
            _ => Self::NotSaved(shown(failure, "WRITE").code),
        }
    }

    fn said(&self) -> SharedString {
        t(match self {
            Self::Changed => "file.changedOnDisk",
            Self::Gone => "file.fileGone",
            Self::ReadOnly => "file.readOnly",
            Self::NotSaved(_) => "file.notSaved",
        })
    }
}

enum Body {
    /// The file could not be read.
    None(Shown),
    Markdown(Entity<Editor>),
    Plain(Entity<TextareaState>),
}

pub struct FileWindow {
    path: PathBuf,
    name: SharedString,
    disk: Arc<Mutex<Disk>>,
    body: Body,
    around: Around,
    /// The text as the file has it, without what is around it.
    kept: String,
    /// The text as it is typed.
    text: String,
    problem: Option<Problem>,
    /// Grows with each write asked for.
    turn: u64,
    timer: Task<()>,
    writing: Task<()>,
    /// It was written a moment ago.
    just_saved: bool,
    fading: Task<()>,
    find: Option<(Entity<FindBar>, Subscription)>,
    toasts: Entity<Toasts>,
    /// The note the file became.
    imported: Option<NoteId>,
    /// The import goes on once the notes open.
    waits: bool,
    /// The lock screen, while it waits for locked ones.
    unlocking: Option<Entity<LockScreen>>,
    /// The notes were made for it: the new one opens in the app.
    first_start: bool,
    /// The person was asked, and lets go of what is not saved.
    let_go: bool,
    /// Heard as long as they are kept.
    events: Vec<Subscription>,
}

/// The front matter over the text, folded.
struct Front {
    text: SharedString,
    open: bool,
}

impl Render for Front {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = skin(cx).clone();
        div()
            .w_full()
            .pt(s(16.))
            .pb(s(8.))
            .font_family(look.font.clone())
            .text_size(s(13.))
            .text_color(look.muted)
            .child(
                div()
                    .id("front-matter")
                    .test_support()
                    .role(Role::Button)
                    .aria_label(t("file.frontMatter"))
                    .aria_expanded(self.open)
                    .tab_index(0)
                    .flex()
                    .items_center()
                    .gap(s(4.))
                    .rounded(s(4.))
                    .border_1()
                    .border_color(gpui_kit::transparent_black())
                    .cursor_pointer()
                    .focus_visible(|this| this.border_color(look.accent))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open = !this.open;
                        cx.notify();
                    }))
                    .child(icon(Icon::Right, s(14.)).turned("front-arrow", self.open))
                    .child(t("file.frontMatter")),
            )
            .when(self.open, |this| {
                this.child(
                    div()
                        .id("front-matter-text")
                        .test_support()
                        .aria_label(self.text.clone())
                        .pt(s(8.))
                        .font_family(look.code_font.clone())
                        .children(self.text.lines().map(|line| div().child(line.to_owned()))),
                )
            })
    }
}

impl FileWindow {
    pub fn new(path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = path.file_name().unwrap_or(path.as_os_str());
        let name = SharedString::from(name.to_string_lossy().into_owned());
        let view = cx.entity().downgrade();
        app_windows::on_close(window, cx, move |window, cx| {
            view.update(cx, |this, cx| this.closes(window, cx))
                .unwrap_or(true)
        });
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.look_again(window, cx);
            } else {
                menus::close(window, cx);
            }
        })
        .detach();
        cx.on_app_quit(|this, cx| {
            this.save_now(cx);
            async {}
        })
        .detach();
        cx.subscribe_in(&hub(cx), window, |this, _, event, window, cx| {
            if *event == HubEvent::Stage {
                this.notes_changed(window, cx);
            }
        })
        .detach();
        // closed without being saved, as the person chose
        let own = cx.entity_id().as_u64();
        cx.on_release(move |_, _| trouble::release(own)).detach();
        cx.observe_global::<Skin>(Self::obey).detach();
        let mut disk = Disk::new(path.clone());
        let read = disk.read();
        let mut this = Self {
            path,
            name,
            disk: Arc::new(Mutex::new(disk)),
            body: Body::None(Shown {
                reason: SharedString::default(),
                code: None,
            }),
            around: Around::default(),
            kept: String::new(),
            text: String::new(),
            problem: None,
            turn: 0,
            timer: Task::ready(()),
            writing: Task::ready(()),
            just_saved: false,
            fading: Task::ready(()),
            find: None,
            toasts: cx.new(|_| Toasts::alone()),
            imported: None,
            waits: false,
            unlocking: None,
            first_start: false,
            let_go: false,
            events: Vec::new(),
        };
        match read {
            Ok(read) => this.show(read, window, cx),
            Err(err) => this.body = Body::None(Self::unread(&err)),
        }
        this
    }

    fn unread(failure: &Failure) -> Shown {
        let text = if failure.kind == "notText" {
            "file.notText"
        } else {
            "file.failed"
        };
        Shown {
            reason: t(text),
            code: Some(match shown(failure, "READ").code {
                Some(code) => code,
                None => "READ-NOT-TEXT".into(),
            }),
        }
    }

    /// Shows the file as it was read.
    fn show(&mut self, read: Opened, window: &mut Window, cx: &mut Context<Self>) {
        self.timer = Task::ready(());
        trouble::release(cx.entity_id().as_u64());
        self.kept.clone_from(&read.text);
        self.text.clone_from(&read.text);
        self.around = read.around;
        self.problem = read.read_only.then_some(Problem::ReadOnly);
        self.find = None;
        if read.plain {
            self.show_plain(read.text, window, cx);
        } else {
            self.show_markdown(read.text, window, cx);
        }
        cx.notify();
    }

    fn show_plain(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Body::Plain(field) = &self.body {
            field.update(cx, |field, cx| field.set_value(text, window, cx));
            return;
        }
        let field = cx.new(|cx| TextareaState::new(window, cx).default_value(text));
        self.events = vec![cx.subscribe(&field, |this, field, event, cx| match event {
            InputEvent::Change => {
                let text = field.read(cx).value().to_string();
                this.edited(text, cx);
            }
            InputEvent::Blur => this.save(false, cx),
            _ => {}
        })];
        field.update(cx, |field, cx| field.focus(window, cx));
        self.body = Body::Plain(field);
    }

    fn show_markdown(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let front = self.around.front.trim_end().to_owned();
        let head = (!front.is_empty()).then(|| {
            let front = cx.new(|_| Front {
                text: front.into(),
                open: false,
            });
            front.into()
        });
        if let Body::Markdown(editor) = &self.body {
            editor.update(cx, |editor, cx| {
                editor.set_head(head, cx);
                editor.open(text, cx);
            });
            return;
        }
        let copies = clipboard::copies(cx);
        let look = skin(cx).note.clone();
        let folder = self.path.parent().map(Path::to_owned);
        let editor = cx.new(|cx| {
            let mut editor = Editor::new(text, look, cx);
            editor.set_clipboard(copies);
            editor.set_head(head, cx);
            if let Some(folder) = folder {
                let folder = Rc::new(Folder(folder));
                editor.set_notes(folder.clone());
                editor.set_pictures(folder, cx);
            }
            editor
        });
        self.events = vec![cx.subscribe_in(&editor, window, Self::heard)];
        window.focus(&editor.focus_handle(cx), cx);
        self.body = Body::Markdown(editor);
        self.obey(cx);
    }

    /// Takes in the settings that are about the text.
    fn obey(&mut self, cx: &mut Context<Self>) {
        let Body::Markdown(editor) = &self.body else {
            return cx.notify();
        };
        let look = skin(cx).note.clone();
        let prefs = prefs(cx).clone();
        let spelling = spelling::spelling(cx);
        editor.update(cx, |editor, cx| {
            editor.set_spelling(spelling, cx);
            editor.set_look(look, cx);
            editor.set_texts(texts(), cx);
            editor.set_smooth(prefs.smooth_typing && prefs.animations, cx);
            let typing = Typing {
                lists: prefs.auto_lists,
                emoji: prefs.emoji_shortcodes,
                arrow: prefs.arrow.chars().next(),
            };
            editor.set_typing(typing, cx);
        });
        cx.notify();
    }

    fn heard(
        &mut self,
        editor: &Entity<Editor>,
        event: &EditorEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            EditorEvent::Changed => {
                let text = editor.read(cx).source().to_owned();
                self.edited(text, cx);
            }
            EditorEvent::OpenLink { url, at_once, .. } if on_the_web(url) => {
                if *at_once {
                    return cx.open_url(url);
                }
                let own = url.clone();
                ask(
                    fill("editor.openLinkAsk", &[("address", url)]),
                    t("menu.open"),
                    false,
                    window,
                    cx,
                    move |_, cx| cx.open_url(&own),
                );
            }
            // a file or a program is not for a text to start
            EditorEvent::OpenLink { .. } => {}
            EditorEvent::Menu { position, on } => match on.misspelled.clone() {
                Some(word) => {
                    let (at, found) = (*position, spelling::suggest(&word, cx));
                    cx.spawn_in(window, async move |this, cx| {
                        let found = found.await.unwrap_or_default();
                        let _ = this.update_in(cx, |this, window, cx| {
                            this.text_menu(at, Some((&word, &found)), window, cx);
                        });
                    })
                    .detach();
                }
                None => self.text_menu(*position, None, window, cx),
            },
            EditorEvent::AskLink { url, around, .. } => {
                let editor = editor.clone();
                let fields = vec![(t("editor.linkPrompt"), url.clone().into())];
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
            EditorEvent::OpenNote(title, heading) => self.open_note(title, heading, cx),
        }
    }

    /// Cut, copy and paste, by the pointer. Over them a word that is
    /// misspelled, with what could be meant.
    fn text_menu(
        &mut self,
        at: gpui_kit::Point<gpui_kit::Pixels>,
        misspelled: Option<(&str, &[String])>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Body::Markdown(editor) = &self.body else {
            return;
        };
        let act = |run: fn(&mut Editor, &mut Context<Editor>)| {
            let editor = editor.clone();
            move |_: &mut Window, cx: &mut App| editor.update(cx, run)
        };
        let nothing = !editor.read(cx).has_selection();
        let view = cx.entity();
        let mut items = Vec::new();
        if let Some((word, meant)) = misspelled {
            items.extend(spelling::rows(word, meant, editor));
            items.push(menus::Item::Line);
        }
        items.extend([
            menus::row(t("menu.cut"), act(Editor::cut))
                .disabled(nothing)
                .into(),
            menus::row(t("menu.copy"), act(Editor::copy))
                .disabled(nothing)
                .into(),
            menus::row(t("menu.paste"), move |_, cx| view.update(cx, Self::paste)).into(),
            menus::Item::Line,
            menus::row(t("menu.selectAll"), act(Editor::select_all)).into(),
        ]);
        menus::open_at("text", at, items, window, cx);
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        let Body::Markdown(editor) = &self.body else {
            return;
        };
        match clipboard::read(cx) {
            Pasted::Text(text) => clipboard::paste_text(editor, &text, cx),
            Pasted::Own(markdown) => {
                editor.update(cx, |editor, cx| editor.paste_markdown(&markdown, cx));
            }
            // there is nowhere to keep a file beside this one
            Pasted::Sources(_) | Pasted::Nothing => {}
        }
    }

    /// Goes to a heading of this file, or opens the file called `title` of
    /// the same folder.
    fn open_note(&mut self, title: &str, heading: &str, cx: &mut Context<Self>) {
        if title.is_empty() {
            if let Body::Markdown(editor) = &self.body {
                editor.update(cx, |editor, cx| {
                    editor.show_heading(heading, cx);
                });
            }
            return;
        }
        let name = format!("{title}.md");
        let alone = stays_inside(Path::new(&name)) && !name.contains(['/', '\\']);
        let path = self.path.with_file_name(name);
        if alone && path.is_file() {
            cx.defer(move |cx| app_windows::file_windows(vec![path], cx));
        }
    }

    // --- the file

    fn dirty(&self) -> bool {
        self.text != self.kept
    }

    fn edited(&mut self, text: String, cx: &mut Context<Self>) {
        if text == self.text {
            return;
        }
        self.text = text;
        if self.writes(false) {
            let (disk, whole) = (self.disk.clone(), self.around.whole(&self.text));
            trouble::keep(cx.entity_id().as_u64(), move || {
                if let Ok(mut disk) = disk.try_lock() {
                    // nobody is left to hear of a failure
                    let _ = disk.write(&whole, false, u64::MAX);
                }
            });
        }
        self.timer = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_AFTER).await;
            let _ = this.update(cx, |this, cx| this.save(false, cx));
        });
        cx.notify();
    }

    /// Whether there is something to write, and nothing against it. With
    /// `over`, a change another app made is written over, and a file that is
    /// gone is made again.
    fn writes(&self, over: bool) -> bool {
        let held = match &self.problem {
            None | Some(Problem::NotSaved(_)) => false,
            Some(Problem::ReadOnly) => true,
            Some(Problem::Changed | Problem::Gone) => !over,
        };
        (over || self.dirty()) && !held && !matches!(self.body, Body::None(_))
    }

    /// Writes the file in another thread.
    fn save(&mut self, over: bool, cx: &mut Context<Self>) {
        if !self.writes(over) {
            return;
        }
        self.timer = Task::ready(());
        self.turn += 1;
        let (disk, sent, turn) = (self.disk.clone(), self.text.clone(), self.turn);
        let whole = self.around.whole(&sent);
        let written = cx.background_executor().spawn(async move {
            let mut disk = disk.lock().unwrap_or_else(PoisonError::into_inner);
            disk.write(&whole, over, turn)
        });
        // a write on its way ends, whatever becomes of its answer
        self.writing = cx.spawn(async move |this, cx| {
            let written = written.await;
            let _ = this.update(cx, |this, cx| {
                if this.turn == turn {
                    this.wrote(sent, written, cx);
                }
            });
        });
    }

    /// Writes the file before the window goes, after a write on its way.
    fn save_now(&mut self, cx: &mut Context<Self>) {
        if !self.writes(false) {
            return;
        }
        self.timer = Task::ready(());
        self.turn += 1;
        let sent = self.text.clone();
        let whole = self.around.whole(&sent);
        let written = {
            let mut disk = self.disk.lock().unwrap_or_else(PoisonError::into_inner);
            disk.write(&whole, false, self.turn)
        };
        self.wrote(sent, written, cx);
    }

    fn wrote(&mut self, sent: String, written: Result<(), Failure>, cx: &mut Context<Self>) {
        match written {
            Ok(()) => {
                self.kept = sent;
                self.problem = None;
                if !self.dirty() {
                    trouble::release(cx.entity_id().as_u64());
                }
                self.just_saved = true;
                self.fading = cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(SAVED_FOR).await;
                    let _ = this.update(cx, |this, cx| {
                        this.just_saved = false;
                        cx.notify();
                    });
                });
            }
            Err(err) => {
                log::warn!("a file was not written: {} ({})", err.detail, err.kind);
                self.problem = Some(Problem::of(&err));
            }
        }
        cx.notify();
    }

    fn read(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let read = {
            let mut disk = self.disk.lock().unwrap_or_else(PoisonError::into_inner);
            disk.read()
        };
        match read {
            Ok(read) => self.show(read, window, cx),
            // it was moved or deleted since: what shows stays
            Err(_) => self.problem = Some(Problem::Gone),
        }
        cx.notify();
    }

    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.dirty() {
            return self.read(window, cx);
        }
        let view = cx.entity();
        ask(
            t("file.reloadSure"),
            t("file.reload"),
            true,
            window,
            cx,
            move |window, cx| view.update(cx, |this, cx| this.read(window, cx)),
        );
    }

    /// Another app changed the file while nothing was typed here: that shows
    /// at once.
    fn look_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dirty() || self.problem.is_some() || matches!(self.body, Body::None(_)) {
            return;
        }
        let changed = {
            let disk = self.disk.lock().unwrap_or_else(PoisonError::into_inner);
            disk.changed()
        };
        if changed {
            self.read(window, cx);
        }
    }

    /// Whether the window may close: the text is written, or the person lets
    /// go of it.
    fn closes(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.save_now(cx);
        if !self.dirty() || self.let_go {
            return true;
        }
        let view = cx.entity();
        ask(
            t("file.closeUnsaved"),
            t("file.closeAnyway"),
            true,
            window,
            cx,
            move |window, cx| {
                view.update(cx, |this, _| this.let_go = true);
                window.remove_window();
            },
        );
        false
    }

    // --- the import

    fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.waits = true;
        let hub = hub(cx);
        if hub.read(cx).first_start() {
            // the app's own first start makes the notes
            self.first_start = true;
            app_windows::main_window(cx, |_, _| {});
        } else if hub.read(cx).idle() {
            app_windows::reads_notes(window, cx);
            hub.update(cx, crate::hub::Hub::start);
        }
        self.notes_changed(window, cx);
    }

    /// The notes opened, or not: an import that waits for them goes on.
    fn notes_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        if self.unlocking.take().is_some() {
            self.focus_text(window, cx);
        }
        if !self.waits {
            return;
        }
        match hub(cx).read(cx).stage().clone() {
            Stage::Open => {
                self.waits = false;
                self.take_in(cx);
            }
            Stage::Problem(failure) => {
                self.waits = false;
                self.fail(&failure, cx);
            }
            // the app asks for the password first
            Stage::NeedsPassword => app_windows::main_window(cx, |_, _| {}),
            Stage::Locked => {
                // it takes the keys, and opens the notes for every window
                app_windows::reads_notes(window, cx);
                let screen = cx.new(|cx| LockScreen::new(None, window, cx));
                self.unlocking = Some(screen);
            }
        }
    }

    fn focus_text(&self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.body {
            Body::Markdown(editor) => editor.focus_handle(cx).focus(window, cx),
            Body::Plain(field) => field.focus_handle(cx).focus(window, cx),
            Body::None(_) => {}
        }
    }

    /// The lock screen over the file, which says what it is for.
    fn unlock(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let look = skin(cx).clone();
        let screen = self.unlocking.clone()?;
        let said = fill("file.unlockToImport", &[("name", &self.name)]);
        let cancel = button("cancel-import", t("common.cancel")).on_press(cx.listener(
            |this, _, window, cx| {
                this.waits = false;
                this.unlocking = None;
                this.focus_text(window, cx);
                cx.notify();
            },
        ));
        Some(
            div()
                .id("unlock-to-import")
                .test_support()
                .role(Role::Dialog)
                .aria_label(said.clone())
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .flex_col()
                .bg(look.bg)
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .flex_wrap()
                        .items_center()
                        .gap(s(8.))
                        .px(s(12.))
                        .py(s(8.))
                        .border_b_1()
                        .border_color(look.border)
                        .child(div().flex_1().min_w(s(120.)).child(said))
                        .child(cancel),
                )
                .child(div().flex_1().min_h_0().child(screen)),
        )
    }

    fn fail(&mut self, failure: &Failure, cx: &mut Context<Self>) {
        let error = shown(failure, "IMPORT");
        self.say(error.reason, error.code, cx);
    }

    fn say(&self, text: SharedString, code: Option<SharedString>, cx: &mut Context<Self>) {
        let toast = Toast {
            from: self.name.clone(),
            text,
            code,
            undo: None,
        };
        self.toasts.update(cx, |toasts, cx| toasts.push(toast, cx));
    }

    /// Makes a note of the file, which stays as it is.
    fn take_in(&mut self, cx: &mut Context<Self>) {
        let plain = matches!(self.body, Body::Plain(_));
        let text = format!("{}{}", self.around.front, self.text);
        let new = note_of_file(&self.path, &text, plain);
        let Some(notes) = hub(cx).read(cx).notes() else {
            return;
        };
        match notes.with(|s| s.store.create_note(&new)) {
            Ok(note) => {
                self.imported = Some(note.id);
                let name = name_of(&note.title, &note.first_line);
                self.say(fill("file.imported", &[("title", &name)]), None, cx);
                cx.defer(|cx| hub(cx).update(cx, crate::hub::Hub::changed));
                if std::mem::take(&mut self.first_start) {
                    Self::show_note(note.id, cx);
                }
            }
            Err(err) => self.fail(&err, cx),
        }
    }

    fn show_note(id: NoteId, cx: &mut Context<Self>) {
        cx.defer(move |cx| app_windows::show_note(id, cx));
    }

    /// Opens the note the file became in the app, and closes this window.
    fn open_in_app(&mut self, id: NoteId, window: &mut Window, cx: &mut Context<Self>) {
        let own = window.window_handle();
        cx.defer(move |cx| {
            app_windows::show_note(id, cx);
            // the app has a window by then, or it would end with this one
            app_windows::main_window(cx, move |_, cx| {
                cx.defer(move |cx| {
                    let _ = own.update(cx, |_, window, cx| app_windows::close(window, cx));
                });
            });
        });
    }

    // --- what is drawn

    fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Body::Markdown(editor) = &self.body else {
            return;
        };
        if self.find.is_none() {
            let editor = editor.clone();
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

    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = skin(cx).clone();
        let app = [("app", app_brand::DISPLAY_NAME)];
        let act = match (&self.body, self.imported) {
            (Body::None(_), _) => {
                button("close-file", t("common.close")).on_press(|_, window, cx| {
                    app_windows::close(window, cx);
                })
            }
            (_, Some(id)) => button("open-in-app", fill("file.openInApp", &app))
                .on_press(cx.listener(move |this, _, window, cx| this.open_in_app(id, window, cx))),
            _ => button("import-file", fill("file.import", &app))
                .primary()
                .on_press(cx.listener(|this, _, window, cx| this.import(window, cx))),
        };
        let mark = (self.problem.is_none() && (self.dirty() || self.just_saved)).then(|| {
            div()
                .flex_none()
                .text_color(look.muted)
                .opacity(if self.dirty() { 0.4 } else { 1. })
                .child(icon(Icon::Check, s(12.)))
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(s(8.))
            .px(s(12.))
            .py(s(8.))
            .border_b_1()
            .border_color(look.border)
            .child(
                div()
                    .id("file-name")
                    .test_support()
                    .role(Role::Heading)
                    .aria_label(self.name.clone())
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(s(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.name.clone()),
            )
            .children(mark)
            .child(act)
    }

    fn trouble(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let look = skin(cx).clone();
        let problem = self.problem.as_ref()?;
        let mut said = problem.said();
        if let Problem::NotSaved(Some(code)) = problem {
            let code = fill("common.errorCode", &[("code", code)]);
            said = format!("{said} {code}").into();
        }
        let acts = match problem {
            Problem::Changed => vec![
                button("reload", t("file.reload"))
                    .on_press(cx.listener(|this, _, window, cx| this.reload(window, cx))),
                button("keep-mine", t("file.keepMine"))
                    .on_press(cx.listener(|this, _, _, cx| this.save(true, cx))),
            ],
            Problem::Gone => vec![
                button("save-again", t("file.saveAgain"))
                    .on_press(cx.listener(|this, _, _, cx| this.save(true, cx))),
            ],
            Problem::ReadOnly | Problem::NotSaved(_) => Vec::new(),
        };
        Some(
            div()
                .id("file-problem")
                .test_support()
                .role(Role::Alert)
                .aria_label(said.clone())
                .flex()
                .flex_none()
                .flex_wrap()
                .items_center()
                .gap(s(8.))
                .px(s(12.))
                .py(s(8.))
                .border_b_1()
                .border_color(look.border)
                .text_color(look.warning)
                .child(div().flex_1().min_w(s(120.)).child(said))
                .children(acts),
        )
    }

    fn body(&self, cx: &mut Context<Self>) -> AnyElement {
        let look = skin(cx).clone();
        match &self.body {
            Body::None(why) => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .id("file-unread")
                        .test_support()
                        .role(Role::Alert)
                        .aria_label(why.said())
                        .p(s(16.))
                        .text_color(look.muted)
                        .child(why.said()),
                )
                .into_any_element(),
            Body::Markdown(editor) => editor.clone().into_any_element(),
            Body::Plain(field) => Textarea::new(field)
                .appearance(false)
                .bordered(false)
                .aria_label(self.name.clone())
                .h(gpui_kit::relative(1.))
                .p(s(16.))
                .font_family(look.code_font.clone())
                .text_size(s(14.))
                .line_height(s(21.7))
                .into_any_element(),
        }
    }
}

impl Render for FileWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = div()
            .id("file")
            .test_support()
            .role(Role::Group)
            .aria_label(self.name.clone())
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .text_size(s(14.))
            // whoever is here keeps the notes open that were opened here
            .child(watched())
            .capture_action(cx.listener(|this, _: &app_editor::Paste, window, cx| {
                let Body::Markdown(editor) = &this.body else {
                    return;
                };
                // a field over the text has its own paste
                if editor.focus_handle(cx).is_focused(window) {
                    this.paste(cx);
                    cx.stop_propagation();
                }
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if key.key == "f" && key.modifiers.control && !key.modifiers.shift {
                    this.find(window, cx);
                }
            }))
            .child(self.header(cx))
            .children(self.trouble(cx))
            .children(self.find.as_ref().map(|(bar, _)| bar.clone()))
            .child(div().flex_1().min_h(px(0.)).child(self.body(cx)))
            .children(self.unlock(cx))
            .child(self.toasts.clone())
            .children(menus::layer(window, cx));
        framed(self.name.clone(), content, window, cx)
    }
}
