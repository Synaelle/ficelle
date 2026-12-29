// SPDX-License-Identifier: AGPL-3.0-or-later

//! The main window: the folders, the list and the note beside each other. A
//! narrow window shows the list or the note, never both.

use gpui_kit::component::WindowExt;
use gpui_kit::{
    AnyElement, App, Context, CursorStyle, Div, DragMoveEvent, Entity, ExternalPaths, FocusHandle,
    KeyDownEvent, Orientation, Role, SharedString, TestSupportExt as _, Window, deferred, div,
    prelude::*, px,
};

use crate::file_list::FileList;
use crate::hub::hub;
use crate::icons::Icon;
use crate::keys;
use crate::look::{s, skin};
use crate::menus;
use crate::note_list::{NoteList, OpenFolders};
use crate::note_view::NoteView;
use crate::session::Notes;
use crate::settings::{self, prefs};
use crate::settings_window;
use crate::sidebar::{Picked, Sidebar};
use crate::text::t;
use crate::toasts::Toasts;
use crate::ui::{Seen, icon_button};
use crate::updates::Asks;
use crate::workspace::{Place, Workspace};

// widths before the size of the interface is counted. The note keeps at
// least its own: narrower, its title and its buttons no longer fit
const SIDEBAR: (f32, f32) = (170., 400.);
const LIST_LEAST: f32 = 240.;
const NOTE_LEAST: f32 = 360.;

/// How far an arrow key moves a divider.
const STEP: f32 = 16.;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Divider {
    Sidebar,
    List,
}

/// The divider that is held, and nothing to draw for it.
struct Held(Divider);

impl Render for Held {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// How wide the panes are.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Widths {
    sidebar: f32,
    list: f32,
    narrow: bool,
}

/// A smaller window narrows the list, then the folders, and leaves the widths
/// that were chosen for when it grows again.
fn widths(room: f32, sidebar: f32, list: f32) -> Widths {
    let shown = list.min((room - sidebar - NOTE_LEAST).max(LIST_LEAST));
    Widths {
        sidebar: sidebar.min((room - shown - NOTE_LEAST).max(SIDEBAR.0)),
        list: shown,
        narrow: room < SIDEBAR.0 + LIST_LEAST + NOTE_LEAST,
    }
}

pub struct Desk {
    workspace: Entity<Workspace>,
    sidebar: Entity<Sidebar>,
    list: Entity<NoteList>,
    files: Entity<FileList>,
    note: Entity<NoteView>,
    toasts: Entity<Toasts>,
    _asks: Entity<Asks>,
    focus: FocusHandle,
    /// The folders are over the list, in a narrow window.
    folders_open: bool,
    files_shown: bool,
    /// Closing the window was refused, since the note is not saved.
    warned: bool,
}

impl Desk {
    pub fn new(
        notes: Notes,
        place: Option<Place>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let workspace = cx.new(|cx| Workspace::new(notes, place, cx));
        hub(cx).update(cx, |hub, cx| hub.join(&workspace, cx));
        let list = cx.new(|cx| NoteList::new(workspace.clone(), window, cx));
        cx.subscribe(&list, |this, _, _: &OpenFolders, cx| {
            this.folders_open = true;
            cx.notify();
        })
        .detach();
        let files = cx.new(|cx| FileList::new(workspace.clone(), window, cx));
        cx.observe(&workspace, |this, workspace, cx| {
            let shown = workspace.read(cx).files;
            if shown != this.files_shown {
                this.files_shown = shown;
                this.files.update(cx, FileList::read);
                this.folders_open = false;
            }
            cx.notify();
        })
        .detach();
        cx.subscribe(&files, |this, _, _: &OpenFolders, cx| {
            this.folders_open = true;
            cx.notify();
        })
        .detach();
        let sidebar = cx.new(|cx| Sidebar::new(workspace.clone(), cx));
        // the list has the room again
        cx.subscribe(&sidebar, |this, _, _: &Picked, cx| {
            this.folders_open = false;
            cx.notify();
        })
        .detach();
        cx.on_focus_lost(window, Self::find_focus).detach();
        let view = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            if hub(cx).read(cx).held() {
                return false;
            }
            view.update(cx, |this, cx| {
                this.leave(cx);
                // What could not be saved is only here. The window stays once
                // and says why, and goes when it is closed again
                let stays = this.workspace.read(cx).unsaved && !this.warned;
                this.warned = stays;
                !stays
            })
            .unwrap_or(true)
        });
        // a menu has no business over a window that is not in use
        cx.observe_window_activation(window, |_, window, cx| {
            if !window.is_window_active() {
                menus::close(window, cx);
            }
        })
        .detach();
        cx.on_app_quit(|this, cx| {
            this.leave(cx);
            async {}
        })
        .detach();
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        Self {
            sidebar,
            note: cx.new(|cx| NoteView::new(workspace.clone(), window, cx)),
            toasts: cx.new(|cx| Toasts::new(workspace.clone(), cx)),
            _asks: cx.new(|cx| Asks::new(window, cx)),
            files_shown: workspace.read(cx).files,
            workspace,
            list,
            files,
            focus,
            folders_open: false,
            warned: false,
        }
    }

    /// What had the keys is gone, a row or a menu: another thing has them, or
    /// the shortcuts would go nowhere.
    fn find_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) || menus::any_open(cx) {
            return;
        }
        let shown = widths(Self::room(window, cx), 0., 0.);
        let open = self.workspace.read(cx).current.is_some();
        let listed = !self.workspace.read(cx).files;
        if listed && !(open && (shown.narrow || prefs(cx).sides_hidden)) {
            self.list.update(cx, |list, cx| list.focus_rows(window, cx));
        } else {
            self.focus.focus(window, cx);
        }
    }

    /// Saves what is typed and where the note is, before the window goes.
    pub fn leave(&mut self, cx: &mut Context<Self>) {
        self.note.update(cx, |note, cx| note.keep_place(cx));
        self.workspace.update(cx, Workspace::flush);
    }

    /// Where it is, to open there again.
    pub fn place(&self, cx: &App) -> Place {
        self.workspace.read(cx).place()
    }

    fn room(window: &Window, cx: &App) -> f32 {
        f32::from(window.viewport_size().width) / skin(cx).scale
    }

    fn set_width(divider: Divider, to: f32, window: &Window, cx: &mut App) {
        let room = Self::room(window, cx);
        let own = prefs(cx);
        let now = widths(room, own.sidebar_width, own.list_width);
        settings::change(cx, |prefs| match divider {
            Divider::Sidebar => {
                let most = (room - LIST_LEAST - NOTE_LEAST).clamp(SIDEBAR.0, SIDEBAR.1);
                prefs.sidebar_width = to.clamp(SIDEBAR.0, most).round();
            }
            Divider::List => {
                let most = (room - now.sidebar - NOTE_LEAST).max(LIST_LEAST);
                prefs.list_width = to.clamp(LIST_LEAST, most).round();
            }
        });
    }

    /// The line between two panes, which the mouse and the arrows move. A
    /// double click puts it back.
    fn divider(
        &self,
        divider: Divider,
        at: f32,
        now: Widths,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let accent = skin(cx).accent;
        let (id, name, width, first) = match divider {
            Divider::Sidebar => (
                "resize-sidebar",
                "workspace.resizeSidebar",
                now.sidebar,
                220.,
            ),
            Divider::List => ("resize-list", "workspace.resizeList", now.list, 320.),
        };
        let line = div()
            .id(id)
            .test_support()
            .role(Role::Splitter)
            .aria_label(t(name))
            .aria_orientation(Orientation::Vertical)
            .aria_numeric_value(width.into())
            .tab_index(0)
            .occlude()
            .absolute()
            .top_0()
            .bottom_0()
            .left(s(at))
            .w(s(8.))
            .cursor(CursorStyle::ResizeLeftRight)
            .group(id)
            .child(
                div()
                    .h_full()
                    .w(px(2.))
                    .group_hover(id, |this| this.bg(accent)),
            )
            .focus_visible(|this| this.bg(accent.opacity(0.4)))
            .on_drag(Held(divider), |held, _, _, cx| cx.new(|_| Held(held.0)))
            .on_click(move |event, window, cx| {
                if event.click_count() == 2 {
                    Self::set_width(divider, first, window, cx);
                    window.refresh();
                }
            })
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                let by = match event.keystroke.key.as_str() {
                    "left" => -STEP,
                    "right" => STEP,
                    _ => return,
                };
                Self::set_width(divider, width + by, window, cx);
                cx.stop_propagation();
                window.refresh();
            });
        // over the pane on its right alone: the scroll bar of the other one
        // is at its edge
        deferred(line)
    }

    fn drag(&mut self, event: &DragMoveEvent<Held>, window: &mut Window, cx: &mut Context<Self>) {
        let divider = event.drag(cx).0;
        let at = f32::from(event.event.position.x) / skin(cx).scale;
        let own = prefs(cx);
        let now = widths(Self::room(window, cx), own.sidebar_width, own.list_width);
        let to = match divider {
            Divider::Sidebar => at,
            Divider::List => at - now.sidebar,
        };
        Self::set_width(divider, to, window, cx);
        cx.notify();
    }

    // --- the keys

    fn acts(&self, element: Seen, cx: &mut Context<Self>) -> Seen {
        element
            .key_context(keys::CONTEXT)
            .on_action(cx.listener(|this, _: &keys::NewNote, _, cx| {
                this.workspace
                    .update(cx, |workspace, cx| workspace.create("", cx));
            }))
            .on_action(cx.listener(|this, _: &keys::Search, window, cx| this.search(window, cx)))
            .on_action(cx.listener(|this, _: &keys::FindInNote, window, cx| {
                // with no note open the list is what is searched
                if this.workspace.read(cx).current.is_some() {
                    this.note.update(cx, |note, cx| note.open_find(window, cx));
                } else {
                    this.search(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &keys::Pin, _, cx| {
                this.workspace.update(cx, |workspace, cx| {
                    let open = workspace.current.as_ref();
                    if let Some((id, pinned)) = open.map(|note| (note.id, note.pinned)) {
                        workspace.set_pinned(id, !pinned, cx);
                    }
                });
            }))
            .on_action(cx.listener(|this, _: &keys::Trash, _, cx| {
                this.workspace.update(cx, |workspace, cx| {
                    let open = workspace.current.as_ref();
                    // one in the trash is there already
                    let id = open
                        .filter(|note| note.trashed_at.is_none())
                        .map(|note| note.id);
                    if let Some(id) = id {
                        workspace.trash(id, cx);
                    }
                });
            }))
            .on_action(cx.listener(|this, _: &keys::Back, _, cx| {
                this.workspace.update(cx, Workspace::back);
            }))
            .on_action(cx.listener(|this, _: &keys::Sides, window, cx| {
                // a narrow window has none beside the note
                let narrow = widths(Self::room(window, cx), 0., 0.).narrow;
                if !narrow && this.workspace.read(cx).current.is_some() {
                    settings::change(cx, |prefs| prefs.sides_hidden = !prefs.sides_hidden);
                    cx.notify();
                }
            }))
            .on_action(|_: &keys::Settings, window, cx| settings_window::open(None, window, cx))
            .on_action(cx.listener(|this, _: &keys::Save, _, cx| {
                this.workspace.update(cx, Workspace::save_now);
            }))
    }

    fn search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        settings::change(cx, |prefs| prefs.sides_hidden = false);
        let narrow = widths(Self::room(window, cx), 0., 0.).narrow;
        self.workspace.update(cx, |workspace, cx| {
            workspace.files = false;
            // the list has no room beside the note there
            if narrow {
                workspace.open(None, cx);
            }
            cx.notify();
        });
        self.list
            .update(cx, |list, cx| list.focus_search(window, cx));
        cx.notify();
    }

    /// What went wrong, over the foot of the window until it is closed.
    fn error(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let look = skin(cx).clone();
        let error = self.workspace.read(cx).error.clone()?;
        let said: SharedString = error.said();
        Some(
            deferred(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(s(24.))
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .id("error")
                            .test_support()
                            .role(Role::Alert)
                            .aria_label(said.clone())
                            .occlude()
                            .flex()
                            .items_center()
                            .gap(s(12.))
                            .mx(s(16.))
                            .max_w(s(720.))
                            .py(s(8.))
                            .pl(s(16.))
                            .pr(s(8.))
                            .rounded(s(8.))
                            .border_1()
                            .border_color(look.edge)
                            .bg(look.raised)
                            .text_size(s(14.))
                            .child(div().min_w_0().child(said))
                            .child(
                                icon_button("close-error", Icon::Close, t("common.close"))
                                    .small(32., 16.)
                                    .on_press(cx.listener(|this, _, _, cx| {
                                        this.workspace.update(cx, Workspace::close_error);
                                    })),
                            ),
                    ),
            )
            .with_priority(2),
        )
    }
}

/// A pane of a width, with its edge.
fn pane(width: f32, edge: gpui_kit::Hsla) -> Div {
    div()
        .flex_none()
        .h_full()
        .w(s(width))
        .border_r_1()
        .border_color(edge)
}

impl Render for Desk {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = skin(cx).clone();
        let own = prefs(cx).clone();
        let room = Self::room(window, cx);
        let now = widths(room, own.sidebar_width, own.list_width);
        let open = self.workspace.read(cx).current.is_some();
        let alone = !now.narrow && own.sides_hidden && open;
        let sides = !now.narrow && !alone;
        let note_width = if sides {
            room - now.sidebar - now.list
        } else {
            room
        };
        self.note.update(cx, |note, _| {
            (note.width, note.narrow) = (note_width, now.narrow);
        });
        self.list.update(cx, |list, _| list.narrow = now.narrow);
        self.files.update(cx, |files, _| files.narrow = now.narrow);
        self.sidebar
            .update(cx, |sidebar, _| sidebar.over = now.narrow);
        let middle: AnyElement = if self.workspace.read(cx).files {
            self.files.clone().into_any_element()
        } else {
            self.list.clone().into_any_element()
        };
        let base = div()
            .id("desk")
            .test_support()
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .bg(look.surface)
            .text_color(look.text)
            .font_family(look.font.clone())
            .on_drag_move(cx.listener(Self::drag))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if this.folders_open && event.keystroke.key == "escape" {
                    this.folders_open = false;
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            // Markdown files become notes wherever they are dropped
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                let paths = paths.paths().to_vec();
                this.workspace
                    .update(cx, |workspace, cx| workspace.import(&paths, cx));
            }));
        let base = self.acts(base, cx);
        let base = if now.narrow {
            let shown = if open {
                self.note.clone().into_any_element()
            } else {
                middle
            };
            base.child(div().size_full().child(shown))
                .when(self.folders_open && !open, |this| {
                    this.child(self.folders_over(own.sidebar_width, cx))
                })
        } else {
            base.when(sides, |this| {
                this.child(pane(now.sidebar, look.border).child(self.sidebar.clone()))
                    .child(pane(now.list, look.border).child(middle))
            })
            .child(div().flex_1().min_w_0().h_full().child(self.note.clone()))
            .when(sides, |this| {
                this.child(self.divider(Divider::Sidebar, now.sidebar, now, cx))
                    .child(self.divider(Divider::List, now.sidebar + now.list, now, cx))
            })
        };
        base.child(self.toasts.clone())
            .children(self.error(cx))
            .children(menus::layer(window, cx))
    }
}

impl Desk {
    /// The folders over the list, in a window with no room for both.
    fn folders_over(&self, width: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = skin(cx).clone();
        deferred(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .bg(look.backdrop)
                .on_mouse_down(
                    gpui_kit::MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.folders_open = false;
                        cx.notify();
                    }),
                )
                .child(
                    pane(width.max(240.), look.edge)
                        .occlude()
                        .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .child(self.sidebar.clone()),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_smaller_window_narrows_the_list_and_then_the_folders() {
        let wide = widths(1000., 220., 320.);
        assert_eq!((wide.sidebar, wide.list, wide.narrow), (220., 320., false));
        let less = widths(850., 220., 320.);
        assert_eq!((less.sidebar, less.list), (220., 270.));
        let least = widths(770., 220., 320.);
        assert_eq!(
            (least.sidebar, least.list, least.narrow),
            (170., 240., false)
        );
        assert!(widths(769., 220., 320.).narrow);
    }
}
