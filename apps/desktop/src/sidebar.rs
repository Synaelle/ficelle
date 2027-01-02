// SPDX-License-Identifier: AGPL-3.0-or-later

//! The folders: the notes in none, all of them, the tree, the files and the
//! trash. A note dropped on one goes there.

use std::collections::HashSet;

use app_core::id::{NoteId, TagId};
use app_core::model::Tag;
use app_core::store::TAG_COLORS;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::{
    AnyElement, App, Bounds, Context, Div, Entity, EventEmitter, Focusable, Hsla, KeyDownEvent,
    MouseButton, MouseDownEvent, Pixels, Point, Role, ScrollHandle, SharedString, Subscription,
    Task, TestSupportExt as _, Window, div, prelude::*, px, rgb,
};

use crate::dialogs::{ask, ask_text};
use crate::folder_window;
use crate::hub::{Hub, hub};
use crate::icons::{Icon, icon};
use crate::look::{s, scaled, skin};
use crate::menus::{self, Item, row};
use crate::motion;
use crate::settings::Scope;
use crate::settings_window;
use crate::text::{count, fill, t};
use crate::ui::{Seen, boxed_field, high, icon_button, placed, ringed};
use crate::workspace::{Workspace, depth, key, leaf, parent, path_said, within};

/// The height of a row.
const FOLDER: f32 = 32.;

/// A folder that opens or closes just now.
struct Folding {
    turn: usize,
    folder: String,
    opens: bool,
    _over: Task<()>,
}

/// A note on its way from the list.
#[derive(Clone)]
pub struct DraggedNote {
    pub id: NoteId,
    pub name: SharedString,
}

/// A folder on its way to another.
#[derive(Clone)]
struct DraggedFolder(SharedString);

/// What is under the pointer while something is dragged.
pub struct Carried(pub SharedString);

impl Render for Carried {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = skin(cx);
        div()
            .px(s(8.))
            .py(s(4.))
            .max_w(s(260.))
            .truncate()
            .rounded(s(4.))
            .border_1()
            .border_color(look.edge)
            .bg(look.surface)
            .text_color(look.text)
            .text_size(s(14.))
            .font_family(look.font.clone())
            .child(self.0.clone())
    }
}

/// The colour a folder is marked with.
pub fn mark_color(name: &str, cx: &App) -> Hsla {
    let color = match name {
        "red" => 0x00C2_564A,
        "amber" => 0x00C4_9A3C,
        "green" => 0x007D_9E68,
        "blue" => 0x006A_93C4,
        "purple" => 0x009B_82C6,
        _ => return skin(cx).muted,
    };
    rgb(color).into()
}

/// The mark beside a folder's name.
pub fn mark(tag: &Tag, cx: &App) -> Option<Div> {
    let color = mark_color(tag.color.as_deref()?, cx);
    Some(div().flex_none().size(s(6.)).rounded(px(1.)).bg(color))
}

/// The field a folder is named in.
struct Naming {
    /// The folder renamed, `None` for a new one.
    folder: Option<TagId>,
    field: Entity<InputState>,
    _events: Subscription,
}

pub struct Sidebar {
    workspace: Entity<Workspace>,
    /// The folders whose own are put away, by key.
    folded: HashSet<String>,
    folding: Option<Folding>,
    naming: Option<Naming>,
    scroll: ScrollHandle,
    /// It is over the list, in a window with no room for both.
    pub over: bool,
}

/// A list was picked, the one shown already too.
pub struct Picked;

impl EventEmitter<Picked> for Sidebar {}

/// What a folder's menu does the same way everywhere. `rename` opens the
/// place's own field.
pub fn folder_menu(
    workspace: &Entity<Workspace>,
    tag: &Tag,
    cx: &App,
    rename: impl Fn(&mut Window, &mut App) + 'static,
) -> Vec<Item> {
    let (id, path) = (tag.id, tag.name.clone());
    let own = workspace.clone();
    let inside = row(t("folders.newInsideMenu"), {
        let (own, path) = (own.clone(), path.clone());
        move |window, cx| {
            let (own, path) = (own.clone(), path.clone());
            let name = fill("folders.newInside", &[("name", leaf(&path))]);
            ask_text(name, "".into(), window, cx, move |name, _, cx| {
                if !name.trim().is_empty() {
                    let path = format!("{path}/{name}");
                    own.update(cx, |workspace, cx| workspace.create_folder(&path, cx));
                }
            });
        }
    });
    let others = workspace.read(cx).tags.clone();
    let merge = others
        .iter()
        .filter(|other| !within(&other.name, &path))
        .map(|other| {
            let (own, into) = (own.clone(), other.name.clone());
            row(path_said(&into), move |_, cx| {
                own.update(cx, |workspace, cx| workspace.rename_folder(id, &into, cx));
            })
        })
        .collect();
    let color = |name: Option<&'static str>, said: &str| {
        let own = own.clone();
        row(t(said), move |_, cx| {
            own.update(cx, |workspace, cx| workspace.set_folder_color(id, name, cx));
        })
        .checked(tag.color.as_deref() == name)
    };
    let mut colors = vec![color(None, "folders.noColour")];
    colors.extend(
        TAG_COLORS
            .iter()
            .map(|name| color(Some(name), &format!("folders.colour_{name}"))),
    );
    let notes = usize::try_from(tag.note_count).unwrap_or(0);
    let question = count(
        "folders.confirmDelete",
        notes,
        &[("name", &path_said(&path))],
    );
    let delete = row(t("folders.deleteFolder"), move |window, cx| {
        let own = own.clone();
        ask(
            question.clone(),
            t("folders.delete"),
            true,
            window,
            cx,
            move |_, cx| own.update(cx, |workspace, cx| workspace.delete_folder(id, cx)),
        );
    });
    vec![
        inside.icon(Icon::Plus).into(),
        row(t("folders.rename"), rename).icon(Icon::Pencil).into(),
        Item::Sub {
            name: t("folders.merge"),
            icon: Icon::Move,
            rows: merge,
        },
        Item::Sub {
            name: t("folders.colour"),
            icon: Icon::Palette,
            rows: colors,
        },
        Item::Line,
        delete.icon(Icon::Trash).into(),
    ]
}

impl Sidebar {
    pub fn new(workspace: Entity<Workspace>, cx: &mut Context<Self>) -> Self {
        cx.observe(&workspace, |_, _, cx| cx.notify()).detach();
        Self {
            workspace,
            folded: HashSet::new(),
            folding: None,
            naming: None,
            scroll: ScrollHandle::new(),
            over: false,
        }
    }

    // --- naming

    fn name(&mut self, folder: Option<&Tag>, window: &mut Window, cx: &mut Context<Self>) {
        let value = folder.map_or("", |tag| leaf(&tag.name)).to_owned();
        let field = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t("folders.name"))
                .default_value(value)
        });
        let events = cx.subscribe_in(&field, window, |this, _, event, window, cx| match event {
            // left for something else: a name begun is kept, as in a list of
            // files, and an empty one is none
            InputEvent::PressEnter { .. } => this.named(window, cx),
            // not for another window: the name goes on after it
            InputEvent::Blur if window.is_window_active() => this.named(window, cx),
            _ => {}
        });
        field.focus_handle(cx).focus(window, cx);
        self.naming = Some(Naming {
            folder: folder.map(|tag| tag.id),
            field,
            _events: events,
        });
        cx.notify();
    }

    fn named(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let Some(naming) = self.naming.take() else {
            return;
        };
        cx.notify();
        let name = naming.field.read(cx).value().trim().to_owned();
        if name.is_empty() {
            return;
        }
        self.workspace.update(cx, |workspace, cx| {
            let Some(id) = naming.folder else {
                return workspace.create_folder(&name, cx);
            };
            let Some(old) = workspace.tag(id).map(|tag| tag.name.clone()) else {
                return;
            };
            if name != leaf(&old) {
                let over = parent(&old);
                let path = if over.is_empty() {
                    name
                } else {
                    format!("{over}/{name}")
                };
                workspace.rename_folder(id, &path, cx);
            }
        });
    }

    fn naming_field(&self, name: SharedString, cx: &Context<Self>) -> Option<impl IntoElement> {
        let naming = self.naming.as_ref()?;
        Some(
            div()
                .flex_1()
                .min_w_0()
                .py(px(1.))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                    if event.keystroke.key == "escape" {
                        this.naming = None;
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .child(high(boxed_field(&naming.field, name, cx), 30.)),
        )
    }

    // --- the rows

    /// A row of the sidebar, before what it does.
    fn row(id: impl Into<gpui_kit::ElementId>, name: SharedString, active: bool, cx: &App) -> Seen {
        let look = skin(cx);
        let (hover, selection) = (look.hover, look.selection);
        let row = div()
            .id(id)
            .test_support()
            .role(Role::Button)
            .aria_label(name)
            .aria_selected(active)
            .tab_index(0)
            .flex()
            .items_center()
            .gap(s(8.))
            .h(s(FOLDER))
            .px(s(8.))
            .min_w_0()
            .rounded(s(4.))
            .border_1()
            .border_color(gpui_kit::transparent_black())
            .cursor_pointer();
        ringed(row, cx).map(|this| {
            if active {
                this.bg(selection)
            } else {
                this.hover(|this| this.bg(hover))
            }
        })
    }

    fn drawn(own: Icon, active: bool, cx: &App) -> Div {
        let color = if active { skin(cx).link } else { skin(cx).text };
        div().flex_none().text_color(color).child(icon(own, s(16.)))
    }

    /// The edge of what takes the note over it.
    fn takes_notes(
        row: Seen,
        cx: &Context<Self>,
        drop: impl Fn(&mut Workspace, NoteId, &mut Context<Workspace>) + 'static,
    ) -> Seen {
        let accent = skin(cx).accent;
        row.drag_over::<DraggedNote>(move |style, _, _, _| style.border_color(accent))
            .on_drop(cx.listener(move |this, note: &DraggedNote, _, cx| {
                this.workspace
                    .update(cx, |workspace, cx| drop(workspace, note.id, cx));
            }))
    }

    fn place(&self, scope: Scope, own: Icon, name: &'static str, cx: &Context<Self>) -> Seen {
        let workspace = self.workspace.read(cx);
        let active = !workspace.files && workspace.scope == scope;
        Self::row(name, t(name), active, cx)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.workspace.update(cx, |workspace, cx| {
                    // the list already open is left as it is
                    if workspace.files || workspace.scope != scope {
                        workspace.set_scope(scope, cx);
                    }
                });
                cx.emit(Picked);
            }))
            .child(Self::drawn(own, active, cx))
            .child(div().flex_1().truncate().child(t(name)))
    }

    /// The folders in sight, those put away left out. What a folder that
    /// closes just now held is still there.
    fn shown(&self, cx: &App) -> Vec<Tag> {
        let tags = self.workspace.read(cx).tags.clone();
        let mut hidden: Option<String> = None;
        let closing = self.folding.as_ref().filter(|folding| !folding.opens);
        tags.iter()
            .filter(|tag| {
                if hidden.as_ref().is_some_and(|over| within(&tag.name, over)) {
                    return false;
                }
                let own = key(&tag.name);
                let closes = closing.is_some_and(|folding| folding.folder == own);
                hidden = (self.folded.contains(&own) && !closes).then(|| tag.name.clone());
                true
            })
            .cloned()
            .collect()
    }

    /// Opens a folder or puts away what it holds.
    fn fold(&mut self, folder: &str, cx: &mut Context<Self>) {
        let opens = self.folded.remove(folder);
        if !opens {
            self.folded.insert(folder.to_owned());
        }
        cx.notify();
        if !skin(cx).lively {
            return;
        }
        self.folding = Some(Folding {
            turn: motion::turn(),
            folder: folder.to_owned(),
            opens,
            _over: cx.spawn(async move |this, cx| {
                cx.background_executor().timer(motion::FOLDS).await;
                let _ = this.update(cx, |this, cx| {
                    this.folding = None;
                    cx.notify();
                });
            }),
        });
    }

    /// The rows of the folders. Those in the one that opens or closes are in
    /// a box that grows or shrinks.
    fn folders(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let holding = self.workspace.read(cx).holding();
        let mut rows = Vec::new();
        let mut inside = Vec::new();
        let mut at = 0;
        for tag in self.shown(cx) {
            let own = key(&tag.name);
            let row = self.folder(&tag, holding.contains(&own), cx);
            let folding = self.folding.as_ref().map(|folding| folding.folder.as_str());
            if folding == Some(own.as_str()) {
                rows.push(row);
                at = rows.len();
            } else if folding.is_some_and(|folder| within(&own, folder)) {
                inside.push(row);
            } else {
                rows.push(row);
            }
        }
        if let Some(folding) = self.folding.as_ref().filter(|_| !inside.is_empty()) {
            #[expect(clippy::cast_precision_loss, reason = "folders are few")]
            let high = (scaled(FOLDER, cx) + px(1.)) * inside.len() as f32 - px(1.);
            let held = div()
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(1.))
                .overflow_hidden()
                .children(inside);
            let name = ("folds", folding.turn);
            rows.insert(
                at,
                motion::folds(held, name, high, folding.opens).into_any_element(),
            );
        }
        rows
    }

    fn folder(&self, tag: &Tag, holds: bool, cx: &Context<Self>) -> AnyElement {
        let look = skin(cx);
        let own_key = key(&tag.name);
        let open = holds && !self.folded.contains(&own_key);
        #[expect(clippy::cast_precision_loss, reason = "folders are a few deep")]
        let inset = s(depth(&tag.name) as f32 * 12.);
        let toggle = if holds {
            let name = if open {
                t("folders.collapse")
            } else {
                t("folders.expand")
            };
            icon_button(
                SharedString::from(format!("fold-{}", tag.id)),
                Icon::Right,
                name,
            )
            .small(16., 12.)
            .open(open)
            .folds()
            .plain()
            .on_press(cx.listener(move |this, _, _, cx| this.fold(&own_key, cx)))
            .into_any_element()
        } else {
            div().flex_none().w(s(16.)).into_any_element()
        };
        let named = self.naming.as_ref().and_then(|naming| naming.folder) == Some(tag.id);
        let line = div()
            .flex()
            .items_center()
            .min_w_0()
            .pl(inset)
            .child(toggle);
        if named {
            return line
                .children(self.naming_field(t("folders.rename"), cx))
                .into_any_element();
        }
        line.child(self.folder_row(tag, open, look.muted, cx).flex_1())
            .into_any_element()
    }

    fn folder_row(&self, tag: &Tag, open: bool, muted: Hsla, cx: &Context<Self>) -> Seen {
        let workspace = self.workspace.read(cx);
        let scope = Scope::Tag { id: tag.id };
        let active = !workspace.files && workspace.scope == scope;
        let menu_id = SharedString::from(format!("folder-{}", tag.id));
        let marked = active || menus::open_for(&menu_id, cx);
        let accent = skin(cx).accent;
        let path = tag.name.clone();
        let name: SharedString = leaf(&tag.name).to_owned().into();
        let (bounds, row) = placed(Self::row(menu_id, path_said(&path).into(), marked, cx));
        let row = Self::takes_notes(row, cx, {
            let path = path.clone();
            move |workspace, note, cx| workspace.move_note(note, Some(&path), cx)
        });
        let own = tag.clone();
        let by_keys = tag.clone();
        row.drag_over::<DraggedFolder>(move |style, _, _, _| style.border_color(accent))
            .on_drop(cx.listener({
                let path = path.clone();
                move |this, folder: &DraggedFolder, _, cx| {
                    this.workspace.update(cx, |workspace, cx| {
                        workspace.move_folder(&folder.0, &path, cx);
                    });
                }
            }))
            .on_drag(DraggedFolder(path.into()), {
                let name = name.clone();
                move |_, _, _, cx| {
                    let name = name.clone();
                    cx.new(|_| Carried(name))
                }
            })
            .on_click(cx.listener({
                let tag = tag.clone();
                move |this, event: &gpui_kit::ClickEvent, window, cx| {
                    if event.click_count() == 2 {
                        // the first click may have left it
                        this.workspace
                            .update(cx, |workspace, cx| workspace.set_scope(scope, cx));
                        return this.name(Some(&tag), window, cx);
                    }
                    let over = this.over;
                    this.workspace.update(cx, |workspace, cx| {
                        // a click on the folder shown goes back out of it
                        let shown = !workspace.files && workspace.scope == scope;
                        let to = if shown && !over {
                            Scope::Untagged
                        } else {
                            scope
                        };
                        workspace.set_scope(to, cx);
                    });
                    cx.emit(Picked);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.menu(&own, event.position, window, cx);
                }),
            )
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if menu_key(event) {
                    let at: Bounds<Pixels> = bounds.get();
                    this.menu(&by_keys, at.bottom_left(), window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(Self::drawn(
                if open { Icon::FolderOpen } else { Icon::Folder },
                active,
                cx,
            ))
            .child(div().min_w_0().truncate().child(name))
            .children(mark(tag, cx))
            .child(
                div()
                    .ml_auto()
                    .text_size(s(12.))
                    .text_color(muted)
                    .child(tag.note_count.to_string()),
            )
    }

    fn menu(&mut self, tag: &Tag, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity();
        let own = tag.clone();
        let items = folder_menu(&self.workspace, tag, cx, move |window, cx| {
            this.update(cx, |this, cx| this.name(Some(&own), window, cx));
        });
        // what is made in it has to be seen
        self.folded.remove(&key(&tag.name));
        menus::open_at(format!("folder-{}", tag.id), at, items, window, cx);
        cx.notify();
    }
}

/// The keys that open the menu of what has the focus.
pub fn menu_key(event: &KeyDownEvent) -> bool {
    let key = &event.keystroke;
    key.key == "menu" || key.key == "f10" && key.modifiers.shift
}

impl Render for Sidebar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = skin(cx).clone();
        let folders = self.folders(cx);
        let any = !folders.is_empty();
        let adding = self
            .naming
            .as_ref()
            .is_some_and(|naming| naming.folder.is_none());
        let accent = look.accent;
        let heading = div()
            .id("folders-heading")
            .test_support()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .px(s(8.))
            .rounded(s(4.))
            .border_1()
            .border_color(gpui_kit::transparent_black())
            .text_size(s(12.))
            .text_color(look.muted)
            // a folder dropped here goes back to the top
            .drag_over::<DraggedFolder>(move |style, _, _, _| style.border_color(accent))
            .on_drop(cx.listener(|this, folder: &DraggedFolder, _, cx| {
                this.workspace
                    .update(cx, |workspace, cx| workspace.move_folder(&folder.0, "", cx));
            }))
            .child(t("sidebar.folders"))
            .child(
                icon_button("new-folder", Icon::Plus, t("folders.new"))
                    .small(24., 14.)
                    .on_press(cx.listener(|this, _, window, cx| this.name(None, window, cx))),
            );
        let manage = div()
            .id("manage-folders")
            .test_support()
            .role(Role::Button)
            .aria_label(t("folders.manage"))
            .tab_index(0)
            .flex_none()
            .px(s(8.))
            .py(s(4.))
            .rounded(s(4.))
            .border_1()
            .border_color(gpui_kit::transparent_black())
            .text_size(s(12.))
            .text_color(look.muted)
            .cursor_pointer()
            .hover(|this| this.text_color(look.text))
            .focus_visible(|this| this.border_color(accent))
            .on_click(cx.listener(|this, _, window, cx| {
                folder_window::open(this.workspace.clone(), window, cx);
            }))
            .child(t("folders.manage"));
        let unfiled = self.place(Scope::Untagged, Icon::NoFolder, "sidebar.unfiled", cx);
        let trash = self.place(Scope::Trash, Icon::Trash, "sidebar.trash", cx);
        let files = self.workspace.read(cx).files;
        let lockable = hub(cx).read(cx).lockable();
        div()
            .id("sidebar")
            .test_support()
            .role(Role::Navigation)
            .aria_label(t("sidebar.label"))
            .size_full()
            .flex()
            .flex_col()
            .gap(s(16.))
            .px(s(8.))
            .py(s(12.))
            .bg(look.bg)
            .text_size(s(14.))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(Self::takes_notes(unfiled, cx, |workspace, note, cx| {
                        workspace.move_note(note, None, cx);
                    }))
                    .child(self.place(Scope::All, Icon::AllNotes, "sidebar.allNotes", cx)),
            )
            .child(
                // many folders scroll by themselves: the trash stays in sight
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(heading)
                    .child(
                        div()
                            .id("folders")
                            .test_support()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .children(folders)
                            .when(adding, |this| {
                                this.child(
                                    div()
                                        .flex()
                                        .flex_none()
                                        .px(s(8.))
                                        .children(self.naming_field(t("folders.name"), cx)),
                                )
                            })
                            .when(any, |this| this.child(div().flex().child(manage))),
                    )
                    .vertical_scrollbar(&self.scroll),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .when(lockable, |this| {
                        this.child(
                            Self::row("sidebar.lock", t("sidebar.lock"), false, cx)
                                .on_click(|_, _, cx| {
                                    hub(cx).update(cx, Hub::lock);
                                })
                                .child(Self::drawn(Icon::Lock, false, cx))
                                .child(div().flex_1().truncate().child(t("sidebar.lock"))),
                        )
                    })
                    .child(
                        Self::row("sidebar.files", t("sidebar.files"), files, cx)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.workspace.update(cx, |workspace, cx| {
                                    workspace.files = !workspace.files;
                                    cx.notify();
                                });
                                cx.emit(Picked);
                            }))
                            .child(Self::drawn(Icon::Attachment, files, cx))
                            .child(div().flex_1().truncate().child(t("sidebar.files"))),
                    )
                    .child(Self::takes_notes(trash, cx, Workspace::trash))
                    .child(
                        Self::row("sidebar.settings", t("sidebar.settings"), false, cx)
                            .on_click(cx.listener(|_, _, window, cx| {
                                settings_window::open(None, window, cx);
                                cx.emit(Picked);
                            }))
                            .child(Self::drawn(Icon::Settings, false, cx))
                            .child(div().flex_1().truncate().child(t("sidebar.settings"))),
                    ),
            )
    }
}
