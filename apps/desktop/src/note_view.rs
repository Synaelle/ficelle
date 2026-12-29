// SPDX-License-Identifier: AGPL-3.0-or-later

//! The open note: its bar, its text and what is around it.

mod conflict;
mod files;
mod head;
mod history;
mod toolbar;

use std::rc::Rc;
use std::time::Duration;

use app_core::id::{AttachmentId, NoteId};
use app_core::model::NoteVersion;
use app_editor::{Editor, EditorEvent, MenuOn, Place, Side, Texts, Typing, Wrap};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::{
    Animation, AnimationExt, AnyElement, App, Bounds, Context, Div, DragMoveEvent, Entity,
    ExternalPaths, FocusHandle, Focusable, Pixels, Point, Role, Subscription, Task,
    TestSupportExt as _, Window, div, prelude::*,
};

use crate::clipboard::{self, Pasted};
use crate::dialogs::{ask, ask_texts};
use crate::find::{Closed, FindBar};
use crate::icons::{Icon, icon};
use crate::keys;
use crate::knot::knot;
use crate::links::{allowed, on_the_web, slug, whole};
use crate::look::{Skin, s, skin};
use crate::menus::{self, Item, row};
use crate::motion;
use crate::move_to;
use crate::settings::{self, prefs};
use crate::shelf::Shelf;
use crate::sidebar::DraggedNote;
use crate::spelling;
use crate::text::{fill, t};
use crate::ui::{button, icon_button};
use crate::workspace::{PREFIX, Source, Toast, Workspace, WorkspaceEvent, is_markdown};

use files::Put;
use head::{Foot, Head, ToText};

pub use toolbar::tools;

/// How long the check that says a note is saved is seen.
const SAVED_FOR: Duration = Duration::from_secs(2);

pub struct NoteView {
    workspace: Entity<Workspace>,
    editor: Entity<Editor>,
    head: Entity<Head>,
    foot: Entity<Foot>,
    shelf: Rc<Shelf>,
    /// The note that is in the editor.
    note: Option<NoteId>,
    find: Option<(Entity<FindBar>, Subscription)>,
    /// What was looked for last.
    words: String,
    files: Vec<crate::workspace::NoteFileHere>,
    files_open: bool,
    /// The files that the text does not point at.
    apart: Vec<AttachmentId>,
    versions: Option<Vec<NoteVersion>>,
    sheet: FocusHandle,
    /// The note was saved a moment ago.
    just_saved: bool,
    /// The check that said so goes.
    check_fades: bool,
    fading: Task<()>,
    /// How wide the pane is, in the design's pixels.
    pub width: f32,
    /// The window is too narrow for more than the note.
    pub narrow: bool,
    /// The window has this note alone: no folders and no list to hide.
    pub alone: bool,
}

/// The words of the editor's own buttons and lists.
pub fn texts() -> Texts {
    Texts {
        note: t("editor.label"),
        languages: t("editor.codeLanguage"),
        plain_text: t("editor.plainText"),
        table: t("editor.tableMenu"),
        row_above: t("editor.rowAbove"),
        row_below: t("editor.rowBelow"),
        column_left: t("editor.columnLeft"),
        column_right: t("editor.columnRight"),
        remove: t("editor.tableRemove"),
        delete_row: t("editor.deleteRow"),
        delete_column: t("editor.deleteColumn"),
        delete_table: t("editor.deleteTable"),
        notes: t("editor.linkSuggestions"),
        no_note: t("editor.noLinkMatch"),
        image: t("editor.imageLayout"),
        in_text: t("editor.wrap_inline"),
        wrap_left: t("editor.wrap_left"),
        wrap_right: t("editor.wrap_right"),
        centered: t("editor.wrap_center"),
        full_width: t("editor.wrap_full"),
        on_the_web: t("editor.webImage"),
    }
}

impl NoteView {
    pub fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let look = skin(cx).note.clone();
        let head = cx.new(|cx| Head::new(workspace.clone(), window, cx));
        let foot = cx.new(|_| Foot::new(workspace.clone()));
        let shelf = Rc::new(Shelf::new(workspace.clone()));
        let copies = clipboard::copies(cx);
        let editor = cx.new(|cx| {
            let mut editor = Editor::new("", look, cx);
            editor.set_texts(texts(), cx);
            editor.set_notes(shelf.clone());
            editor.set_pictures(shelf.clone(), cx);
            editor.set_clipboard(copies);
            editor.set_head(Some(head.clone().into()), cx);
            editor
        });
        cx.subscribe_in(&editor, window, Self::heard).detach();
        cx.subscribe_in(&head, window, |this, _, _: &ToText, window, cx| {
            this.editor
                .update(cx, |editor, cx| editor.focus_start(window, cx));
        })
        .detach();
        cx.subscribe_in(
            &workspace,
            window,
            |this, _, event, window, cx| match event {
                WorkspaceEvent::Shown => this.show(window, cx),
                WorkspaceEvent::Kept => {
                    this.note = this.workspace.read(cx).current.as_ref().map(|note| note.id);
                    this.refresh_files(window, cx);
                }
                WorkspaceEvent::Merged => this.take_in(cx),
                WorkspaceEvent::FilesChanged => this.refresh_files(window, cx),
                WorkspaceEvent::Wrote | WorkspaceEvent::Toast(_) => {}
            },
        )
        .detach();
        cx.observe(&workspace, |this, workspace, cx| {
            if workspace.read(cx).dirty {
                this.just_saved = true;
                this.check_fades = false;
                this.fading = Task::ready(());
            } else if this.just_saved {
                this.fading = cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(SAVED_FOR).await;
                    let _ = this.update(cx, |this, cx| {
                        this.just_saved = false;
                        this.check_fades = true;
                        cx.notify();
                    });
                    cx.background_executor().timer(motion::CHECKED).await;
                    let _ = this.update(cx, |this, cx| {
                        this.check_fades = false;
                        cx.notify();
                    });
                });
            }
            cx.notify();
        })
        .detach();
        let mut view = Self {
            workspace,
            editor,
            head,
            foot,
            shelf,
            note: None,
            find: None,
            words: String::new(),
            files: Vec::new(),
            files_open: false,
            apart: Vec::new(),
            versions: None,
            sheet: cx.focus_handle(),
            just_saved: false,
            check_fades: false,
            fading: Task::ready(()),
            width: 0.,
            narrow: false,
            alone: false,
        };
        view.obey(cx);
        cx.observe_global::<Skin>(Self::obey).detach();
        crate::transfers::follow(cx);
        view.show(window, cx);
        view
    }

    /// Takes in the settings that are about notes.
    fn obey(&mut self, cx: &mut Context<Self>) {
        let look = skin(cx).note.clone();
        let prefs = prefs(cx).clone();
        let spelling = spelling::spelling(cx);
        self.editor.update(cx, |editor, cx| {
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
    }

    pub fn focus_text(&self, window: &mut Window, cx: &mut App) {
        self.editor.focus_handle(cx).focus(window, cx);
    }

    /// Remembers where the note is scrolled, for the next time it opens.
    pub fn keep_place(&self, cx: &mut App) {
        let Some(note) = self.note else {
            return;
        };
        let editor = self.editor.read(cx);
        if editor.raw() {
            // its rows are others
            return;
        }
        let (row, past) = editor.scroll_place();
        let past = f32::from(past);
        settings::change(cx, |prefs| {
            prefs.keep_place(settings::Place { note, row, past });
        });
    }

    /// Puts the note that is open now in the editor.
    fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (note, heading, fresh) = self.workspace.update(cx, |workspace, _| {
            let note = workspace.current.as_ref();
            let note = note.map(|note| (note.id, note.body.clone()));
            (note, workspace.heading.take(), workspace.fresh.take())
        });
        let id = note.as_ref().map(|(id, _)| *id);
        let same = id == self.note;
        self.versions = None;
        if !same {
            self.keep_place(cx);
            self.note = id;
            self.files_open = false;
        }
        cx.notify();
        let Some((id, body)) = note else {
            self.close_all(cx);
            self.editor.update(cx, |editor, cx| editor.open("", cx));
            return self.refresh_files(window, cx);
        };
        self.head.update(cx, |head, cx| head.follow(window, cx));
        if !same || self.editor.read(cx).source() != body {
            self.close_all(cx);
            let place = if same {
                Some(self.editor.read(cx).scroll_place())
            } else {
                let kept = prefs(cx).place_of(id);
                kept.map(|place| (place.row, gpui_kit::px(place.past)))
            };
            self.editor.update(cx, |editor, cx| {
                editor.set_raw(false, cx);
                editor.open(body, cx);
                if let Some(place) = place.filter(|_| heading.is_none()) {
                    editor.go_to_place(place, cx);
                }
            });
        }
        self.refresh_files(window, cx);
        self.refresh_links(cx);
        if let Some(heading) = heading {
            self.editor.update(cx, |editor, cx| {
                editor.show_heading(&heading, cx);
            });
        }
        if fresh == Some(id) {
            self.head
                .update(cx, |head, cx| head.focus_title(window, cx));
        }
    }

    /// Puts an edit made elsewhere in the text: the caret, the scroll and
    /// what can be undone stay.
    fn take_in(&mut self, cx: &mut Context<Self>) {
        let note = self.workspace.read(cx).current.as_ref();
        let note = note.filter(|note| Some(note.id) == self.note);
        if let Some(body) = note.map(|note| note.body.clone()) {
            self.editor
                .update(cx, |editor, cx| editor.take_in(&body, cx));
            self.look_for_files(cx);
            cx.notify();
        }
    }

    fn close_all(&mut self, cx: &mut Context<Self>) {
        if self.find.take().is_some() {
            self.editor.update(cx, Editor::end_find);
        }
    }

    fn refresh_links(&mut self, cx: &mut Context<Self>) {
        let links = self
            .workspace
            .update(cx, super::workspace::Workspace::backlinks);
        let foot = (!links.is_empty()).then(|| self.foot.clone().into());
        self.foot.update(cx, |foot, cx| {
            foot.links = links;
            cx.notify();
        });
        self.editor
            .update(cx, |editor, cx| editor.set_foot(foot, cx));
    }

    // --- what the editor asks for

    fn heard(
        &mut self,
        _: &Entity<Editor>,
        event: &EditorEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            EditorEvent::Changed => {
                let editor = self.editor.clone();
                self.workspace.update(cx, |workspace, cx| {
                    let open = workspace.current.as_ref().map(|note| note.id);
                    // never the text of one note in another
                    if open.is_some() && open == self.note {
                        let body = editor.read(cx).source().to_owned();
                        workspace.edit_body(&body, cx);
                    }
                });
                self.look_for_files(cx);
            }
            EditorEvent::OpenLink {
                url,
                at_once,
                position,
            } => self.follow(url, *at_once, *position, window, cx),
            EditorEvent::OpenNote(title, heading) => self.open_note(title, heading, window, cx),
            EditorEvent::AskLink {
                url,
                text_too,
                around,
            } => self.ask_link(url, *text_too, *around, window, cx),
            EditorEvent::Menu { position, on } => match &on.misspelled {
                Some(word) => {
                    let (at, on) = (*position, on.clone());
                    let found = spelling::suggest(word, cx);
                    cx.spawn_in(window, async move |this, cx| {
                        let found = found.await.unwrap_or_default();
                        let _ = this.update_in(cx, |this, window, cx| {
                            this.text_menu(at, &on, &found, window, cx);
                        });
                    })
                    .detach();
                }
                None => self.text_menu(*position, on, &[], window, cx),
            },
        }
    }

    fn follow(
        &mut self,
        url: &str,
        at_once: bool,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(anchor) = url.strip_prefix('#') {
            let wanted = crate::files::decoded(anchor).to_lowercase();
            self.editor.update(cx, |editor, cx| {
                let rows = editor.editing().document().rows();
                let heading = rows
                    .filter(|row| matches!(row.kind, app_editor::Kind::Heading(_)))
                    .map(|row| row.rich.said())
                    .find(|heading| slug(heading) == wanted);
                if let Some(heading) = heading {
                    editor.show_heading(&heading, cx);
                }
            });
        } else if url.starts_with(PREFIX) {
            let Some(file) = self.shelf.file(url) else {
                return;
            };
            let mut items: Vec<Item> = Vec::new();
            if file.mime_type.starts_with("image/") {
                let (view, own) = (cx.entity(), file.clone());
                items.push(
                    row(t("files.copyImage"), move |_, cx| {
                        view.update(cx, |view, cx| view.copy_picture(&own, false, cx));
                    })
                    .icon(Icon::Copy)
                    .into(),
                );
            }
            items.extend(self.file_rows(&file, cx).into_iter().map(Item::from));
            menus::open_at("file", at, items, window, cx);
        } else if on_the_web(url) {
            if at_once {
                return cx.open_url(url);
            }
            // the words of a link can say something else than its address
            let own = url.to_owned();
            ask(
                fill("editor.openLinkAsk", &[("address", url)]),
                t("menu.open"),
                false,
                window,
                cx,
                move |_, cx| cx.open_url(&own),
            );
        }
    }

    fn open_note(
        &mut self,
        title: &str,
        heading: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if title.is_empty() {
            self.editor.update(cx, |editor, cx| {
                editor.show_heading(heading, cx);
            });
            return;
        }
        let found = self.workspace.update(cx, |workspace, cx| {
            workspace.open_by_title(title, heading, cx)
        });
        if !found {
            let (own, name) = (self.workspace.clone(), title.to_owned());
            ask(
                fill("editor.createLinked", &[("title", title)]),
                t("menu.create"),
                false,
                window,
                cx,
                move |_, cx| own.update(cx, |workspace, cx| workspace.create(&name, cx)),
            );
        }
    }

    /// Asks for the address of a link, and for its words when it has none.
    fn ask_link(
        &mut self,
        url: &str,
        text_too: bool,
        around: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        const START: &str = "https://";
        let address = if url.is_empty() { START } else { url }.to_owned();
        let mut fields = vec![];
        if text_too {
            fields.push((t("editor.linkText"), "".into()));
            fields.push((t("editor.linkAddress"), address.into()));
        } else {
            fields.push((t("editor.linkPrompt"), address.into()));
        }
        let view = cx.entity();
        ask_texts(fields, 0, Some(around), window, cx, move |values, _, cx| {
            let typed = values.last().map_or("", |value| value.trim());
            // the start alone is no address
            let address = if typed == START {
                String::new()
            } else {
                whole(typed)
            };
            view.update(cx, |view, cx| {
                if !allowed(&address) {
                    return view.refuse_link(cx);
                }
                view.editor.update(cx, |editor, cx| {
                    if !text_too {
                        editor.set_link(&address, cx);
                    } else if !address.is_empty() {
                        editor.put_link(values[0].trim(), &address, cx);
                    }
                });
            });
        });
    }

    fn refuse_link(&mut self, cx: &mut Context<Self>) {
        let toast = Toast {
            from: t("editor.link"),
            text: t("editor.linkRefused"),
            code: Some("LINK-REFUSED".into()),
            undo: None,
        };
        self.workspace
            .update(cx, |workspace, cx| workspace.say(toast, cx));
    }

    /// Copies a picture of the note, and takes it out of the text when it is
    /// cut.
    fn copy_picture(
        &mut self,
        file: &app_core::model::Attachment,
        cut: bool,
        cx: &mut Context<Self>,
    ) {
        let brought = self
            .workspace
            .update(cx, |workspace, cx| workspace.bring(&file.sha256, cx));
        let (workspace, sha) = (self.workspace.clone(), file.sha256.clone());
        let name = file.file_name.clone();
        let (note, version) = (self.note, self.editor.read(cx).editing().version());
        cx.spawn(async move |this, cx| {
            let bytes = match brought.await {
                Ok(()) => {
                    let read = workspace.update(cx, |workspace, cx| workspace.picture(&sha, cx));
                    read.await
                }
                Err(err) => Err(err),
            };
            let _ = this.update(cx, |this, cx| {
                let copied = bytes.is_ok_and(|bytes| clipboard::copy_picture(&name, bytes, cx));
                // only as long as it is still what is selected
                let own = this.editor.read(cx);
                let there = this.note == note && own.editing().version() == version;
                if copied && cut && there && own.picked_image().is_some() {
                    this.editor
                        .update(cx, |editor, cx| editor.edit(cx, |e| e.delete(false)));
                }
                let (text, code) = if copied {
                    (t("files.imageCopied"), None)
                } else {
                    (t("files.imageNotCopied"), Some("COPY-IMAGE".into()))
                };
                let toast = Toast {
                    from: t("files.title"),
                    text,
                    code,
                    undo: None,
                };
                this.workspace
                    .update(cx, |workspace, cx| workspace.say(toast, cx));
            });
        })
        .detach();
    }

    /// Copies the picture selected, for the keys. False when it is something
    /// else, or none of the note's own.
    fn copy_picked(&mut self, cut: bool, cx: &mut Context<Self>) -> bool {
        let editor = self.editor.read(cx);
        let Some(file) = editor.picked_image().and_then(|url| self.shelf.file(url)) else {
            return false;
        };
        self.copy_picture(&file, cut, cx);
        true
    }

    /// The menu of the text, with what the pointer or the caret is on.
    fn text_menu(
        &mut self,
        at: Point<Pixels>,
        on: &MenuOn,
        meant: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = self.editor.clone();
        let act = |run: fn(&mut Editor, &mut Context<Editor>)| {
            let editor = editor.clone();
            move |_: &mut Window, cx: &mut App| editor.update(cx, run)
        };
        let raw = editor.read(cx).raw();
        let mut items: Vec<Item> = Vec::new();
        if let Some(word) = &on.misspelled {
            items.extend(spelling::rows(word, meant, &editor));
            items.push(Item::Line);
        }
        let picture = on.image.as_ref().and_then(|url| self.shelf.file(url));
        if let Some(file) = &picture {
            items.extend(self.file_rows(file, cx).into_iter().map(Item::from));
            items.push(Item::Line);
        } else if on.link.is_some() || on.note.is_some() {
            let open = row(t("menu.open"), act(Editor::follow)).icon(Icon::OpenFile);
            items.push(open.into());
            items.push(Item::Line);
        }
        if let Some(ticked) = on.task {
            let tick = row(t("editor.done"), act(Editor::tick)).checked(ticked);
            items.push(tick.into());
            items.push(Item::Line);
        }
        let nothing = !editor.read(cx).has_selection();
        if let Some(file) = &picture {
            for (name, cut) in [("menu.cut", true), ("menu.copy", false)] {
                let (view, file) = (cx.entity(), file.clone());
                items.push(
                    row(t(name), move |_, cx| {
                        view.update(cx, |view, cx| view.copy_picture(&file, cut, cx));
                    })
                    .into(),
                );
            }
        } else {
            items.push(
                row(t("menu.cut"), act(Editor::cut))
                    .disabled(nothing)
                    .into(),
            );
            items.push(
                row(t("menu.copy"), act(Editor::copy))
                    .disabled(nothing)
                    .into(),
            );
        }
        let view = cx.entity();
        items.push(
            row(t("menu.paste"), move |_, cx| {
                view.update(cx, Self::paste);
            })
            .into(),
        );
        items.push(Item::Line);
        items.push(row(t("menu.selectAll"), act(Editor::select_all)).into());
        if raw {
            return menus::open_at("text", at, items, window, cx);
        }
        items.push(Item::Line);
        items.extend(self.format_rows(on, picture.is_some()));
        menus::open_at("text", at, items, window, cx);
    }

    /// What of the text can be changed from its menu, for the keys to reach
    /// what the mouse does.
    fn format_rows(&self, on: &MenuOn, picture: bool) -> Vec<Item> {
        let editor = self.editor.clone();
        let act = |run: fn(&mut Editor, &mut Context<Editor>)| {
            let editor = editor.clone();
            move |_: &mut Window, cx: &mut App| editor.update(cx, run)
        };
        if picture {
            let wrap = |wrap: Wrap, name: &str| {
                let editor = editor.clone();
                row(t(name), move |_, cx| {
                    editor.update(cx, |editor, cx| editor.set_wrap(wrap, cx));
                })
            };
            return vec![Item::Sub {
                name: t("editor.imageLayout"),
                icon: Icon::Image,
                rows: vec![
                    wrap(Wrap::Inline, "editor.wrap_inline"),
                    wrap(Wrap::Left, "editor.wrap_left"),
                    wrap(Wrap::Right, "editor.wrap_right"),
                    wrap(Wrap::Center, "editor.wrap_center"),
                    wrap(Wrap::Full, "editor.wrap_full"),
                ],
            }];
        }
        if on.code {
            let language = row(t("editor.codeLanguage"), act(Editor::ask_language_here));
            return vec![language.icon(Icon::Code).into()];
        }
        let mark = |mark: app_editor::Mark, name: &str, icon: Icon| {
            let editor = editor.clone();
            row(t(name), move |_, cx| {
                editor.update(cx, |editor, cx| editor.edit(cx, |e| e.toggle(mark)));
            })
            .icon(icon)
            .into()
        };
        let mut items = vec![
            mark(app_editor::Mark::Bold, "editor.bold", Icon::Bold),
            mark(app_editor::Mark::Italic, "editor.italic", Icon::Italic),
            mark(app_editor::Mark::Strike, "editor.strike", Icon::Strike),
            row(t("editor.link"), act(Editor::ask_link))
                .icon(Icon::Link)
                .into(),
        ];
        if on.table {
            let add = |side: Side, name: &str| {
                let editor = editor.clone();
                row(t(name), move |_, cx| {
                    editor.update(cx, |editor, cx| editor.add_to_table(side, cx));
                })
            };
            items.push(Item::Line);
            items.push(Item::Sub {
                name: t("editor.tableMenu"),
                icon: Icon::Table,
                rows: vec![
                    add(Side::Above, "editor.rowAbove"),
                    add(Side::Below, "editor.rowBelow"),
                    add(Side::Left, "editor.columnLeft"),
                    add(Side::Right, "editor.columnRight"),
                    row(t("editor.deleteRow"), act(Editor::delete_row)),
                    row(t("editor.deleteColumn"), act(Editor::delete_column)),
                    row(t("editor.deleteTable"), act(Editor::delete_table)),
                ],
            });
        }
        items
    }

    // --- pastes and drops

    /// Pastes what is copied: files and pictures are attached, text comes
    /// with its looks.
    fn paste(&mut self, cx: &mut Context<Self>) {
        match clipboard::read(cx) {
            Pasted::Sources(sources) if !self.editor.read(cx).raw() => {
                if let Some(note) = self.note {
                    self.attach(note, sources, Put::AtCaret, cx).detach();
                }
            }
            Pasted::Own(markdown) => self
                .editor
                .update(cx, |editor, cx| editor.paste_markdown(&markdown, cx)),
            Pasted::Text(text) => clipboard::paste_text(&self.editor, &text, cx),
            Pasted::Sources(_) | Pasted::Nothing => {}
        }
    }

    fn drop_files(&mut self, paths: &ExternalPaths, at: Option<Place>, cx: &mut Context<Self>) {
        let (notes, files): (Vec<_>, Vec<_>) = paths
            .paths()
            .iter()
            .cloned()
            .partition(|path| is_markdown(path));
        let Some(note) = self.note else {
            return;
        };
        let sources: Vec<_> = files.into_iter().map(Source::Path).collect();
        let attached = if sources.is_empty() {
            Task::ready(())
        } else {
            self.attach(note, sources, at.map_or(Put::AtEnd, Put::At), cx)
        };
        if notes.is_empty() {
            return attached.detach();
        }
        // they open another note: the files are in this one first
        cx.spawn(async move |this, cx| {
            attached.await;
            let _ = this.update(cx, |this, cx| {
                this.workspace
                    .update(cx, |workspace, cx| workspace.import(&notes, cx));
            });
        })
        .detach();
    }

    /// A note from the list becomes a link to it, where the line showed that
    /// it would.
    fn drop_note(&mut self, id: NoteId, at: Option<Place>, cx: &mut Context<Self>) {
        if at.is_none() {
            return;
        }
        let title = self.workspace.read(cx).title_of(id);
        // links go by title, and a note has none to itself
        if let Some(title) = title.filter(|_| self.note != Some(id)) {
            self.editor.update(cx, |editor, cx| {
                editor.put(at, &format!("[[{title}]] "), true, cx);
            });
        }
    }

    /// The note's text as a place to drop things on.
    fn droppable(&self, element: Div, cx: &Context<Self>) -> Div {
        element
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<ExternalPaths>, _, cx| {
                    this.show_drop(event.event.position, event.bounds, cx);
                }),
            )
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<DraggedNote>, _, cx| {
                    this.show_drop(event.event.position, event.bounds, cx);
                }),
            )
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                let at = this.dropped_at(window, cx);
                if !this.editor.read(cx).raw() {
                    this.drop_files(paths, at, cx);
                }
                cx.stop_propagation();
            }))
            .on_drop(cx.listener(|this, note: &DraggedNote, window, cx| {
                let at = this.dropped_at(window, cx);
                if !this.editor.read(cx).raw() {
                    this.drop_note(note.id, at, cx);
                }
                cx.stop_propagation();
            }))
    }

    fn show_drop(&self, at: Point<Pixels>, over: Bounds<Pixels>, cx: &mut Context<Self>) {
        let at = over.contains(&at).then_some(at);
        self.editor.update(cx, |editor, cx| {
            editor.show_drop(at.filter(|_| !editor.raw()), cx);
        });
    }

    fn dropped_at(&self, window: &Window, cx: &mut Context<Self>) -> Option<Place> {
        let at = window.mouse_position();
        self.editor.update(cx, |editor, cx| {
            editor.show_drop(None, cx);
            editor.drop_place(at)
        })
    }

    // --- the bar over the note

    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.note.is_none() {
            return;
        }
        if self.find.is_none() {
            let (editor, words) = (self.editor.clone(), self.words.clone());
            let bar = cx.new(|cx| FindBar::new(editor, &words, window, cx));
            let events = cx.subscribe(&bar, |this, bar, _: &Closed, cx| {
                this.words = bar.read(cx).words(cx);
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

    fn more(&mut self, at: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(note) = &self.workspace.read(cx).current else {
            return;
        };
        let (id, folders) = (note.id, note.tags.clone());
        let (view, own) = (cx.entity(), self.workspace.clone());
        let moving = own.clone();
        let place = gpui_kit::point(at.right() - crate::look::scaled(264., cx), at.bottom());
        let mut items: Vec<Item> = vec![
            row(t("find.label"), {
                let view = view.clone();
                move |window, cx| view.update(cx, |view, cx| view.open_find(window, cx))
            })
            .icon(Icon::Search)
            .into(),
            row(t("note.history"), {
                let view = view.clone();
                move |window, cx| view.update(cx, |view, cx| view.show_history(window, cx))
            })
            .icon(Icon::History)
            .into(),
            row(t("note.duplicate"), {
                let own = own.clone();
                move |_, cx| own.update(cx, |workspace, cx| workspace.duplicate(id, cx))
            })
            .icon(Icon::Copy)
            .into(),
            row(t("note.exportMarkdown"), {
                let own = own.clone();
                move |_, cx| export(&own, id, cx)
            })
            .icon(Icon::Export)
            .into(),
            row(t("note.moveTo"), move |window, cx| {
                move_to::open(moving.clone(), id, folders.clone(), place, window, cx);
            })
            .icon(Icon::Move)
            .into(),
            Item::Line,
            row(t("note.trash"), move |_, cx| {
                own.update(cx, |workspace, cx| workspace.trash(id, cx));
            })
            .icon(Icon::Trash)
            .into(),
        ];
        if !self.alone {
            let own = self.workspace.clone();
            let apart = row(t("menu.openInWindow"), move |_, cx| {
                own.update(cx, |workspace, cx| workspace.open_in_window(id, cx));
            });
            items.splice(0..0, [apart.icon(Icon::Window).into(), Item::Line]);
        }
        menus::open_under("more", at, items, window, cx);
        cx.notify();
    }

    /// A small mark, not words that would flash with every pause: a dot
    /// while something waits, a check once it is saved. Only a failure is
    /// said.
    fn saved_mark(&self, cx: &Context<Self>) -> AnyElement {
        let look = skin(cx);
        let workspace = self.workspace.read(cx);
        if workspace.unsaved {
            return div()
                .id("not-saved")
                .test_support()
                .role(Role::Alert)
                .aria_label(t("note.notSaved"))
                .text_size(s(12.))
                .text_color(look.danger)
                .child(t("note.notSaved"))
                .into_any_element();
        }
        let dot = div().size(s(6.)).rounded_full().bg(look.muted);
        let mark = if !workspace.dirty {
            self.check(cx)
        } else if look.lively {
            let breath = Animation::new(Duration::from_millis(2800))
                .repeat()
                .with_max_fps(20.)
                .with_easing(|at| 1. - (at * 2. - 1.).abs());
            dot.with_animation("saving", breath, |dot, at| dot.opacity(0.35 + at * 0.55))
                .into_any_element()
        } else {
            dot.opacity(0.6).into_any_element()
        };
        let said = t(if workspace.dirty {
            "note.saving"
        } else {
            "note.saved"
        });
        div()
            .id("saved-mark")
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(s(32.))
            .text_color(look.muted)
            .tooltip(move |window, cx| Tooltip::new(said.clone()).build(window, cx))
            .child(mark)
            .into_any_element()
    }

    /// The check comes, stays a moment and fades.
    fn check(&self, cx: &Context<Self>) -> AnyElement {
        if !self.just_saved && !self.check_fades {
            return div().into_any_element();
        }
        if !skin(cx).lively {
            return div()
                .when(self.just_saved, |this| {
                    this.child(icon(Icon::Check, s(12.)))
                })
                .into_any_element();
        }
        let check = icon(Icon::Check, s(12.));
        if self.just_saved {
            motion::checked(check.svg(skin(cx).muted), "saved").into_any_element()
        } else {
            motion::fades(div().child(check), "saved-goes", motion::CHECKED).into_any_element()
        }
    }

    fn bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let look = skin(cx).clone();
        let workspace = self.workspace.read(cx);
        let Some(note) = &workspace.current else {
            return div().into_any_element();
        };
        let (id, pinned) = (note.id, note.pinned);
        let linked = !workspace.trail.is_empty();
        let unsaved = workspace.unsaved;
        let sides_hidden = prefs(cx).sides_hidden;
        let raw = self.editor.read(cx).raw();
        let formats = self.editor.read(cx).formats();
        let back = if self.narrow {
            Some(
                icon_button("back", Icon::Back, t("common.back")).on_press(cx.listener(
                    |this, _, _, cx| {
                        this.workspace
                            .update(cx, |workspace, cx| workspace.open(None, cx));
                    },
                )),
            )
        } else {
            linked.then(|| {
                icon_button("back", Icon::Back, t("note.backToLinked"))
                    .key(keys::said("back", cx))
                    .on_press(cx.listener(|this, _, _, cx| {
                        this.workspace.update(cx, Workspace::back);
                    }))
            })
        };
        let sides = (!self.narrow && !self.alone).then(|| {
            let name = if sides_hidden {
                "note.showSides"
            } else {
                "note.hideSides"
            };
            icon_button("sides", Icon::Sides, t(name))
                .key(keys::said("sides", cx))
                .on_press(|_, _, cx| {
                    settings::change(cx, |prefs| prefs.sides_hidden = !prefs.sides_hidden);
                    cx.refresh_windows();
                })
        });
        // the other buttons, the gaps and the edges take the rest
        let others = 4 + usize::from(back.is_some()) + usize::from(sides.is_some());
        #[expect(clippy::cast_precision_loss, reason = "a few buttons")]
        let taken = 36. + others as f32 * 36. + if unsaved { 150. } else { 0. };
        let tools = if raw {
            div().flex_1().into_any_element()
        } else {
            toolbar::toolbar(formats, self.width - taken, cx)
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(s(4.))
            .pt(s(12.))
            .pb(s(8.))
            .pl(s(if self.narrow { 4. } else { 24. }))
            .pr(s(12.))
            .border_b_1()
            .border_color(look.border)
            .children(back)
            .children(sides)
            .child(tools)
            .child(self.saved_mark(cx))
            .child(
                icon_button("raw", Icon::Code, t("note.raw"))
                    .lit(raw)
                    .on_press(cx.listener(|this, _, _, cx| {
                        this.editor.update(cx, |editor, cx| {
                            editor.set_raw(!editor.raw(), cx);
                        });
                        cx.notify();
                    })),
            )
            .child(
                icon_button(
                    "pin",
                    Icon::Pin,
                    t(if pinned { "note.unpin" } else { "note.pin" }),
                )
                .lit(pinned)
                .on_press(cx.listener(move |this, _, _, cx| {
                    this.workspace.update(cx, |workspace, cx| {
                        workspace.set_pinned(id, !pinned, cx);
                    });
                })),
            )
            .child(
                icon_button("more", Icon::More, t("note.options"))
                    .open(menus::open_for("more", cx))
                    .on_unfold({
                        let view = cx.entity();
                        move |at, window, cx| {
                            view.update(cx, |view, cx| view.more(at, window, cx));
                        }
                    }),
            )
            .into_any_element()
    }

    fn none(cx: &mut Context<Self>) -> AnyElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(s(12.))
            .text_color(skin(cx).muted)
            .child(knot("knot", 56.))
            .child(t("note.none"))
            .child(
                button("new-note-here", t("list.newNote"))
                    .icon(Icon::NewNote)
                    .after(keys::said("newNote", cx))
                    .on_press(cx.listener(|this, _, _, cx| {
                        this.workspace
                            .update(cx, |workspace, cx| workspace.create("", cx));
                    })),
            )
            .into_any_element()
    }
}

/// Asks where a note goes as a Markdown file, and writes it.
fn export(workspace: &Entity<Workspace>, id: NoteId, cx: &mut App) {
    let file = workspace.update(cx, |workspace, cx| {
        let file = workspace.markdown_of(id, cx);
        file.map_err(|err| workspace.report(&err, "EXPORT", cx))
    });
    let Ok(file) = file else {
        return;
    };
    let home = std::env::home_dir().unwrap_or_default();
    let documents = home.join("Documents");
    let folder = if documents.is_dir() { documents } else { home };
    let picked = cx.prompt_for_new_path(&folder, Some(&file.name));
    let own = workspace.downgrade();
    cx.spawn(async move |cx| {
        if let Ok(Ok(Some(path))) = picked.await
            && let Err(err) = std::fs::write(path, file.text)
        {
            let _ = own.update(cx, |workspace, cx| {
                workspace.report(&err.into(), "EXPORT", cx);
            });
        }
    })
    .detach();
}

impl Render for NoteView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = skin(cx).clone();
        let base = div()
            .id("note-view")
            .test_support()
            .aria_label(t("note.label"))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(look.surface)
            .text_size(s(14.));
        if self.note.is_none() {
            return base.child(Self::none(cx));
        }
        if !cx.has_active_drag() {
            // one that was given up over the note says nothing more
            self.editor
                .update(cx, |editor, cx| editor.show_drop(None, cx));
        }
        let text = div().flex_1().min_h_0().child(self.editor.clone());
        base.capture_action(cx.listener(|this, _: &app_editor::Paste, window, cx| {
            // a field over the note has its own paste
            if this.editor.focus_handle(cx).is_focused(window) {
                this.paste(cx);
                cx.stop_propagation();
            }
        }))
        .capture_action(cx.listener(|this, _: &app_editor::Copy, window, cx| {
            if this.editor.focus_handle(cx).is_focused(window) && this.copy_picked(false, cx) {
                cx.stop_propagation();
            }
        }))
        .capture_action(cx.listener(|this, _: &app_editor::Cut, window, cx| {
            if this.editor.focus_handle(cx).is_focused(window) && this.copy_picked(true, cx) {
                cx.stop_propagation();
            }
        }))
        .child(self.bar(cx))
        .children(self.find.as_ref().map(|(bar, _)| bar.clone()))
        .child(self.droppable(text, cx))
        .child(self.files_bar(window, cx))
        .children(self.history(cx))
    }
}
