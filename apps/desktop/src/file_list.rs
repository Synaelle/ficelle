// SPDX-License-Identifier: AGPL-3.0-or-later

//! The files of every note, in place of the list: each opens its note, and
//! its button the file itself.

use std::cell::RefCell;
use std::cmp::Reverse;
use std::ops::Range;
use std::rc::Rc;

use app_core::id::AttachmentId;
use app_core::model::NoteAttachment;
use gpui_kit::component::input::InputState;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::{
    AnyElement, Context, Entity, EventEmitter, FontWeight, Role, SharedString, TestSupportExt as _,
    UniformListScrollHandle, Window, div, prelude::*, uniform_list,
};

use crate::icons::{Icon, icon};
use crate::look::{Skin, s, skin};
use crate::menus::{self, row};
use crate::note_list::OpenFolders;
use crate::settings_window;
use crate::text::{count, fill, t};
use crate::transfers;
use crate::ui::{icon_button, placed, search_field};
use crate::when::{bytes, day};
use crate::workspace::{Workspace, WorkspaceEvent};

const ROW: f32 = 54.;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sort {
    Newest,
    Largest,
    Name,
}

const SORTS: [(Sort, &str); 3] = [
    (Sort::Newest, "files.sort_newest"),
    (Sort::Largest, "files.sort_largest"),
    (Sort::Name, "files.sort_name"),
];

pub struct FileList {
    workspace: Entity<Workspace>,
    files: Rc<[NoteAttachment]>,
    find: Entity<InputState>,
    sort: Sort,
    /// The file whose note was opened from here: the others of that note stay
    /// as they are.
    chosen: Option<AttachmentId>,
    /// The files listed, for these words and this order. Kept from one frame
    /// to the next, there can be thousands.
    listed: RefCell<Option<Listed>>,
    /// The window is too narrow for the folders: the title opens them.
    pub narrow: bool,
    scroll: UniformListScrollHandle,
}

struct Listed {
    from: Rc<[NoteAttachment]>,
    words: String,
    sort: Sort,
    files: Rc<[NoteAttachment]>,
}

impl EventEmitter<OpenFolders> for FileList {}

impl FileList {
    pub fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let find = cx.new(|cx| InputState::new(window, cx).placeholder(t("files.filter")));
        cx.observe(&find, |_, _, cx| cx.notify()).detach();
        // another language, maybe
        cx.observe_global_in::<Skin>(window, |this, window, cx| {
            this.find.update(cx, |field, cx| {
                field.set_placeholder(t("files.filter"), window, cx);
            });
        })
        .detach();
        cx.observe(&workspace, |this, workspace, cx| {
            if workspace.read(cx).files {
                cx.notify();
            } else {
                // read again when it is shown again
                this.files = Rc::default();
            }
        })
        .detach();
        cx.subscribe(&workspace, |this, _, event, cx| {
            if *event == WorkspaceEvent::FilesChanged {
                this.read(cx);
            }
        })
        .detach();
        transfers::follow(cx);
        Self {
            workspace,
            files: Rc::default(),
            find,
            sort: Sort::Newest,
            chosen: None,
            listed: RefCell::default(),
            narrow: false,
            scroll: UniformListScrollHandle::new(),
        }
    }

    /// Reads the files again, as the list is shown.
    pub fn read(&mut self, cx: &mut Context<Self>) {
        if self.workspace.read(cx).files {
            let files = self.workspace.update(cx, Workspace::all_files);
            self.files = files.into();
            cx.notify();
        }
    }

    fn shown(&self, cx: &Context<Self>) -> Rc<[NoteAttachment]> {
        let words = self.find.read(cx).value().trim().to_lowercase();
        let mut kept = self.listed.borrow_mut();
        if let Some(kept) = kept.as_ref().filter(|kept| {
            Rc::ptr_eq(&kept.from, &self.files) && kept.words == words && kept.sort == self.sort
        }) {
            return kept.files.clone();
        }
        let has = |text: &str| text.to_lowercase().contains(&words);
        let found = self.files.iter().filter(|own| {
            words.is_empty() || has(&own.attachment.file_name) || has(&own.note_title)
        });
        let mut files: Vec<_> = found.cloned().collect();
        match self.sort {
            Sort::Newest => {}
            Sort::Largest => files.sort_by_key(|own| Reverse(own.attachment.size)),
            Sort::Name => files.sort_by_cached_key(|own| own.attachment.file_name.to_lowercase()),
        }
        let files: Rc<[_]> = files.into();
        *kept = Some(Listed {
            from: self.files.clone(),
            words,
            sort: self.sort,
            files: files.clone(),
        });
        files
    }

    /// Its name, which opens the folders where they have no room beside it.
    fn title(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = skin(cx).clone();
        let title = div()
            .id("files-title")
            .test_support()
            .role(Role::Heading)
            .aria_label(t("files.allTitle"))
            .flex()
            .items_baseline()
            .text_size(s(20.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(t("files.allTitle"));
        if !self.narrow {
            return title;
        }
        title
            .cursor_pointer()
            .tab_index(0)
            .focus_visible(|this| this.text_color(look.link))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(OpenFolders)))
            .child(
                div()
                    .pl(s(8.))
                    .text_color(look.muted)
                    .child(icon(Icon::Down, s(18.))),
            )
    }

    fn row(&self, own: &NoteAttachment, cx: &mut Context<Self>) -> AnyElement {
        let look = skin(cx).clone();
        let file = own.attachment.clone();
        let open = self.workspace.read(cx).current.as_ref().map(|note| note.id);
        let active = self.chosen == Some(file.id) && open == Some(file.note_id);
        let kind = if file.mime_type.starts_with("image/") {
            Icon::Image
        } else {
            Icon::Attachment
        };
        let (id, note) = (file.id, file.note_id);
        let title: SharedString = if own.note_title.is_empty() {
            t("note.untitled")
        } else {
            own.note_title.clone().into()
        };
        let size = bytes(u64::try_from(file.size).unwrap_or(0));
        let small = || div().flex_none().text_size(s(12.)).text_color(look.muted);
        div()
            .flex()
            .items_center()
            .w_full()
            .h(s(ROW))
            .px(s(8.))
            .child(
                div()
                    .id(SharedString::from(format!("file-{id}")))
                    .test_support()
                    .role(Role::Button)
                    .aria_label(format!("{}, {title}", file.file_name))
                    .aria_selected(active)
                    .tab_index(0)
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .justify_center()
                    .gap(s(2.))
                    .px(s(8.))
                    .rounded(s(4.))
                    .border_1()
                    .border_color(gpui_kit::transparent_black())
                    .cursor_pointer()
                    .focus_visible(|this| this.border_color(look.accent))
                    .map(|this| {
                        if active {
                            this.bg(look.selection)
                        } else {
                            this.hover(|this| this.bg(look.hover))
                        }
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.chosen = Some(id);
                        this.workspace
                            .update(cx, |workspace, cx| workspace.open(Some(note), cx));
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(s(8.))
                            .child(icon(kind, s(14.)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(file.file_name.clone()),
                            )
                            .child(small().child(size)),
                    )
                    .child(match transfers::of(&file.sha256, cx) {
                        Some(moving) => moving,
                        None => div()
                            .flex()
                            .gap(s(8.))
                            .child(small().flex_1().min_w_0().truncate().child(title))
                            .child(small().child(day(file.created_at)))
                            .into_any_element(),
                    }),
            )
            .child(
                icon_button(
                    SharedString::from(format!("open-file-{id}")),
                    Icon::OpenFile,
                    fill("files.openNamed", &[("name", &file.file_name)]),
                )
                .small(32., 16.)
                .on_press(cx.listener(move |this, _, _, cx| {
                    this.workspace
                        .update(cx, |workspace, cx| workspace.open_file(&file, cx));
                })),
            )
            .into_any_element()
    }

    fn sorter(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = skin(cx).clone();
        let now = self.sort;
        let name = SORTS.iter().find(|(sort, _)| *sort == now);
        let name = name.map_or_else(SharedString::default, |(_, name)| t(name));
        let (place, element) = placed(
            div()
                .id("sort-files")
                .test_support()
                .role(Role::ComboBox)
                .aria_label(format!("{}, {name}", t("files.sort")))
                .aria_expanded(menus::open_for("sort-files", cx)),
        );
        element
            .tab_index(0)
            .flex()
            .flex_none()
            .items_center()
            .gap(s(8.))
            .h(s(36.))
            .max_w(s(140.))
            .px(s(8.))
            .rounded(s(4.))
            .border_1()
            .border_color(look.edge)
            .bg(look.surface)
            .text_color(look.muted)
            .cursor_pointer()
            .focus_visible(|this| this.border_color(look.accent))
            .on_click(cx.listener(move |_, _, window, cx| {
                let view = cx.entity();
                let rows = SORTS.map(|(sort, name)| {
                    let view = view.clone();
                    row(t(name), move |_, cx| {
                        view.update(cx, |this, cx| {
                            this.sort = sort;
                            cx.notify();
                        });
                    })
                    .checked(sort == now)
                    .into()
                });
                menus::open_under("sort-files", place.get(), rows.into(), window, cx);
            }))
            .child(div().min_w_0().truncate().child(name))
            .child(icon(Icon::Down, s(14.)))
    }
}

impl Render for FileList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = skin(cx).clone();
        let files = self.shown(cx);
        let total = files.len();
        let size: u64 = self
            .files
            .iter()
            .map(|own| u64::try_from(own.attachment.size).unwrap_or(0))
            .sum();
        let none = if self.files.is_empty() {
            t("files.none")
        } else {
            t("files.noMatch")
        };
        let rows = uniform_list(
            "file-rows",
            total,
            cx.processor(move |this, range: Range<usize>, _, cx| {
                files[range]
                    .iter()
                    .map(|own| this.row(own, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.scroll)
        .size_full();
        let any = !self.files.is_empty();
        let all = self.files.len();
        div()
            .id("file-list")
            .test_support()
            .role(Role::Group)
            .aria_label(t("files.allTitle"))
            .size_full()
            .flex()
            .flex_col()
            .bg(look.bg)
            .text_size(s(14.))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .min_h(s(52.))
                    .pt(s(12.))
                    .pb(s(8.))
                    .pl(s(16.))
                    .pr(s(8.))
                    .child(self.title(cx))
                    // the row that opens them is away with the folders
                    .children(self.narrow.then(|| {
                        icon_button("settings-gear", Icon::Settings, t("sidebar.settings"))
                            .on_press(|_, window, cx| settings_window::open(None, window, cx))
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(s(8.))
                    .px(s(16.))
                    .pb(s(8.))
                    .child(
                        search_field(
                            "clear-filter",
                            &self.find,
                            t("files.filter"),
                            t("files.clearFilter"),
                            window,
                            cx,
                        )
                        .flex_1()
                        .min_w_0(),
                    )
                    .child(self.sorter(cx)),
            )
            .child(div().relative().flex_1().min_h_0().map(|this| {
                if total == 0 {
                    this.child(
                        div()
                            .px(s(16.))
                            .py(s(24.))
                            .text_color(look.muted)
                            .child(none),
                    )
                } else {
                    this.child(rows).vertical_scrollbar(&self.scroll)
                }
            }))
            .when(any, |this| {
                this.child(
                    div()
                        .flex_none()
                        .px(s(16.))
                        .py(s(8.))
                        .border_t_1()
                        .border_color(look.border)
                        .text_size(s(12.))
                        .text_color(look.muted)
                        .child(count("files.allCount", all, &[("size", &bytes(size))])),
                )
            })
    }
}
