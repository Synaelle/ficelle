// SPDX-License-Identifier: AGPL-3.0-or-later

//! The files of the open note, folded under it: adding one never needs a
//! scroll.

use app_core::id::NoteId;
use app_core::model::Attachment;
use gpui_kit::{
    AnyElement, App, Context, Entity, FontWeight, PathPromptOptions, Role, SharedString, Task,
    TestSupportExt as _, Window, div, prelude::*,
};

use super::NoteView;
use crate::icons::{Icon, icon};
use crate::look::{s, skin};
use crate::menus::{Row, row};
use crate::text::{count, t};
use crate::ui::{button, icon_button};
use crate::when::bytes;
use crate::workspace::{NoteFileHere, Source, Workspace, mention, mentioned};

fn size_of(file: &Attachment) -> u64 {
    u64::try_from(file.size).unwrap_or(0)
}

/// Asks where a copy of a file goes, and writes it there.
pub fn save_copy(workspace: &Entity<Workspace>, file: Attachment, cx: &mut App) {
    let home = std::env::home_dir().unwrap_or_default();
    let downloads = home.join("Downloads");
    let folder = if downloads.is_dir() { downloads } else { home };
    let picked = cx.prompt_for_new_path(&folder, Some(&file.file_name));
    let own = workspace.downgrade();
    cx.spawn(async move |cx| {
        if let Ok(Ok(Some(path))) = picked.await {
            let _ = own.update(cx, |workspace, cx| workspace.save_file(&file, path, cx));
        }
    })
    .detach();
}

/// Where in the text the files attached go too.
pub(super) enum Put {
    Nowhere,
    AtCaret,
    /// On a line of their own at the end.
    AtEnd,
    At(app_editor::Place),
}

impl NoteView {
    /// What a file can do, for its menu in the text.
    pub(super) fn file_rows(&self, file: &Attachment, cx: &Context<Self>) -> Vec<Row> {
        let view = cx.entity();
        let act = |run: fn(&mut Self, &Attachment, &mut Context<Self>)| {
            let (view, file) = (view.clone(), file.clone());
            move |_: &mut Window, cx: &mut App| view.update(cx, |view, cx| run(view, &file, cx))
        };
        vec![
            row(t("files.open"), act(Self::open_file)).icon(Icon::OpenFile),
            row(
                t("files.saveCopy"),
                act(|view, file, cx| {
                    save_copy(&view.workspace, file.clone(), cx);
                }),
            )
            .icon(Icon::Export),
            row(t("files.remove"), act(Self::remove_file)).icon(Icon::Trash),
        ]
    }

    fn open_file(&mut self, file: &Attachment, cx: &mut Context<Self>) {
        self.workspace
            .update(cx, |workspace, cx| workspace.open_file(file, cx));
    }

    /// Takes a file off the note, and out of its text.
    fn remove_file(&mut self, file: &Attachment, cx: &mut Context<Self>) {
        let address = crate::workspace::address(&file.file_name);
        self.editor
            .update(cx, |editor, cx| editor.remove_target(&address, cx));
        self.workspace
            .update(cx, |workspace, cx| workspace.remove_file(file.id, cx));
    }

    /// Asks for files to attach, `pictures` to put in the text.
    fn pick(&mut self, pictures: bool, cx: &mut Context<Self>) {
        // another note may be open once they are picked
        let Some(note) = self.note else {
            return;
        };
        let name = if pictures {
            "editor.image"
        } else {
            "files.attach"
        };
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(t(name)),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                let sources = paths.into_iter().map(Source::Path).collect();
                let _ = this.update(cx, |this, cx| {
                    let attached = this.attach(
                        note,
                        sources,
                        if pictures { Put::AtCaret } else { Put::Nowhere },
                        cx,
                    );
                    attached.detach();
                });
            }
        })
        .detach();
    }

    pub(super) fn pick_pictures(&mut self, cx: &mut Context<Self>) {
        self.pick(true, cx);
    }

    /// Attaches files to a note, and puts them in its text as `put` says
    /// when it is still open.
    pub(super) fn attach(
        &mut self,
        note: NoteId,
        sources: Vec<Source>,
        put: Put,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let version = self.editor.read(cx).editing().version();
        let work = self
            .workspace
            .update(cx, |workspace, cx| workspace.attach(note, sources, cx));
        cx.spawn(async move |this, cx| {
            let files = work.await;
            let _ = this.update(cx, |this, cx| {
                // another note is open now: they are attached all the same
                let place = match put {
                    _ if this.note != Some(note) => return,
                    Put::Nowhere => return,
                    Put::AtCaret | Put::AtEnd => None,
                    Put::At(place) => Some(place),
                };
                let text: Vec<_> = files.iter().map(mention).collect();
                if text.is_empty() {
                    return;
                }
                this.editor.update(cx, |editor, cx| {
                    // the place is of the note as it was
                    let place = place.filter(|_| editor.editing().version() == version);
                    if matches!(put, Put::AtEnd) {
                        editor.edit(cx, app_editor::Editing::write_at_end);
                    }
                    editor.put(place, &text.join(" "), true, cx);
                });
            });
        })
    }

    /// Reads the files of the open note again.
    pub(super) fn refresh_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.files = match self.note {
            Some(note) => self
                .workspace
                .update(cx, |workspace, cx| workspace.files_of(note, cx)),
            None => Vec::new(),
        };
        let shown = self.files.iter().map(|own| own.file.clone());
        self.shelf.hold(shown, window, cx);
        self.look_for_files(cx);
        let pictures = self.shelf.clone();
        self.editor
            .update(cx, |editor, cx| editor.set_pictures(pictures, cx));
        cx.notify();
    }

    /// Looks for the files that the text does not point at. Only while they
    /// are shown: each key asks again.
    pub(super) fn look_for_files(&mut self, cx: &App) {
        self.apart.clear();
        if self.files_open {
            let body = self.editor.read(cx).source();
            let apart = self.files.iter().map(|own| &own.file);
            let apart = apart.filter(|file| !mentioned(body, &file.file_name));
            self.apart.extend(apart.map(|file| file.id));
        }
    }

    fn file(&self, own: &NoteFileHere, cx: &mut Context<Self>) -> AnyElement {
        let look = skin(cx).clone();
        let file = &own.file;
        let inside = !self.apart.contains(&file.id);
        let kind = match file.file_name.rsplit_once('.') {
            Some((_, end)) => end.to_uppercase(),
            None => file.mime_type.clone(),
        };
        let mut about = vec![kind, bytes(size_of(file)).to_string()];
        if let Some(why) = &own.refused {
            about.push(t(&format!("errors.{why}")).to_string());
        } else if !own.here {
            about.push(t("files.notHere").to_string());
        }
        if !inside {
            about.push(t("files.notMentioned").to_string());
        }
        let id = |name: &str| SharedString::from(format!("{name}-{}", file.id));
        let act = |run: fn(&mut Self, &Attachment, &mut Context<Self>)| {
            let file = file.clone();
            cx.listener(move |this, _: &gpui_kit::ClickEvent, _, cx| run(this, &file, cx))
        };
        let raw = self.editor.read(cx).raw();
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap_x(s(12.))
            .gap_y(s(4.))
            .py(s(4.))
            .text_size(s(13.))
            .child(
                div()
                    .flex_1()
                    .min_w(s(200.))
                    .child(file.file_name.clone())
                    .child(div().text_color(look.muted).child(about.join(", "))),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(s(8.))
                    .when(!inside && !raw, |this| {
                        this.child(
                            button(id("mention"), t("files.mention"))
                                .small()
                                .on_press(act(|view, file, cx| {
                                    let text = mention(file);
                                    view.editor.update(cx, |editor, cx| {
                                        editor.put_on_own_line(&text, cx);
                                    });
                                })),
                        )
                    })
                    .child(
                        button(id("open"), t("files.open"))
                            .small()
                            .on_press(act(Self::open_file)),
                    )
                    .child(
                        button(id("save"), t("files.saveCopy"))
                            .small()
                            .on_press(act(|view, file, cx| {
                                save_copy(&view.workspace, file.clone(), cx);
                            })),
                    )
                    .child(
                        icon_button(id("remove"), Icon::Trash, t("files.remove"))
                            .small(24., 14.)
                            .on_press(act(Self::remove_file)),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn files_bar(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let look = skin(cx).clone();
        let open = self.files_open && !self.files.is_empty();
        let total: u64 = self.files.iter().map(|own| size_of(&own.file)).sum();
        let none = self.files.is_empty();
        let name = if none {
            t("files.attach").to_string()
        } else {
            count("files.inNote", self.files.len(), &[]).to_string()
        };
        let line = div()
            .id("note-files")
            .test_support()
            .role(Role::Button)
            .aria_label(name.clone())
            .when(!none, |this| this.aria_expanded(open))
            .tab_index(0)
            .flex()
            .items_center()
            .gap(s(8.))
            .rounded(s(4.))
            .border_1()
            .border_color(gpui_kit::transparent_black())
            .text_size(s(13.))
            .text_color(if open { look.text } else { look.muted })
            .cursor_pointer()
            .hover(|this| this.text_color(look.text))
            .focus_visible(|this| this.border_color(look.accent))
            .on_click(cx.listener(move |this, _, _, cx| {
                if none {
                    this.pick(false, cx);
                } else {
                    this.files_open = !this.files_open;
                    this.look_for_files(cx);
                    cx.notify();
                }
            }))
            .child(icon(Icon::Attachment, s(14.)))
            .map(|this| {
                if none {
                    return this.child(name);
                }
                this.font_weight(FontWeight::SEMIBOLD)
                    .child(format!("{name}, {}", bytes(total)))
            });
        let rows: Vec<_> = if open {
            self.files.iter().map(|own| self.file(own, cx)).collect()
        } else {
            Vec::new()
        };
        let high = window.viewport_size().height * 0.3;
        div()
            .flex_none()
            .px(s(32.))
            .py(s(12.))
            .border_t_1()
            .border_color(look.border)
            .child(div().flex().child(line))
            .when(open, |this| {
                this.child(
                    div()
                        .id("files")
                        .test_support()
                        .flex()
                        .flex_col()
                        .gap(s(4.))
                        .mt(s(8.))
                        .max_h(high)
                        .overflow_y_scroll()
                        .children(rows),
                )
                .child(
                    div().flex().mt(s(8.)).child(
                        button("add-files", t("files.attach"))
                            .icon(Icon::Plus)
                            .small()
                            .on_press(cx.listener(|this, _, _, cx| this.pick(false, cx))),
                    ),
                )
            })
            .into_any_element()
    }
}
