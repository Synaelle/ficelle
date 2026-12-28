// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where a note goes: no folder, the folders as a tree with its own ticked,
//! or a new one. Typing finds a folder at any depth.

use std::collections::HashSet;

use app_core::id::NoteId;
use app_core::model::Tag;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::{
    App, Context, Entity, Focusable, KeyDownEvent, Pixels, Point, Role, ScrollHandle, SharedString,
    TestSupportExt as _, Window, div, prelude::*, px,
};

use crate::dialogs::ask_text;
use crate::icons::{Icon, icon};
use crate::look::{s, skin};
use crate::menus;
use crate::text::t;
use crate::ui::search_field;
use crate::workspace::{Workspace, depth, key, leaf, parent, path_said};

struct MoveTo {
    workspace: Entity<Workspace>,
    note: NoteId,
    /// The folders it is in: one, or several for a note from before.
    folders: Vec<String>,
    find: Entity<InputState>,
    /// The row the keys are on. `None` is the field.
    at: Option<usize>,
    scroll: ScrollHandle,
}

/// A place in the list.
#[derive(Clone)]
enum Place {
    None,
    Folder(Tag),
    New,
}

/// Letters without their accents, so that "e" finds "é".
fn plain(text: &str) -> String {
    let bare = |letter: char| match letter {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'ç' => 'c',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ñ' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        'ý' | 'ÿ' => 'y',
        letter => letter,
    };
    text.to_lowercase().chars().map(bare).collect()
}

/// Opens the folders for a note at a point of the window.
pub fn open(
    workspace: Entity<Workspace>,
    note: NoteId,
    folders: Vec<String>,
    at: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let view = cx.new(|cx| {
        let find = cx.new(|cx| InputState::new(window, cx).placeholder(t("folders.find")));
        cx.subscribe_in(
            &find,
            window,
            |this: &mut MoveTo, _, event, window, cx| match event {
                InputEvent::Change => {
                    this.at = None;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    // the first one found
                    if !this.words(cx).is_empty()
                        && let Some(place @ Place::Folder(_)) = this.places(cx).into_iter().next()
                    {
                        this.pick(place, window, cx);
                    }
                }
                _ => {}
            },
        )
        .detach();
        MoveTo {
            workspace,
            note,
            folders,
            find,
            at: None,
            scroll: ScrollHandle::new(),
        }
    });
    let focus = view.read(cx).find.focus_handle(cx);
    menus::open_panel("move-to", at, view.into(), &focus, window, cx);
}

impl MoveTo {
    fn words(&self, cx: &App) -> String {
        plain(self.find.read(cx).value().trim())
    }

    fn places(&self, cx: &App) -> Vec<Place> {
        let words = self.words(cx);
        let tags = self.workspace.read(cx).tags.clone();
        let mut places = Vec::new();
        if words.is_empty() {
            places.push(Place::None);
        }
        places.extend(
            tags.iter()
                .filter(|tag| words.is_empty() || plain(&tag.name).contains(&words))
                .cloned()
                .map(Place::Folder),
        );
        places.push(Place::New);
        places
    }

    fn pick(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        let (workspace, note) = (self.workspace.clone(), self.note);
        let typed = self.find.read(cx).value().trim().to_owned();
        menus::close(window, cx);
        match place {
            Place::None => {
                workspace.update(cx, |workspace, cx| workspace.move_note(note, None, cx));
            }
            Place::Folder(tag) => workspace.update(cx, |workspace, cx| {
                workspace.move_note(note, Some(&tag.name), cx);
            }),
            Place::New => window.defer(cx, move |window, cx| {
                let name = t("folders.name");
                ask_text(
                    name,
                    typed.clone().into(),
                    window,
                    cx,
                    move |name, _, cx| {
                        let name = name.trim();
                        if !name.is_empty() {
                            workspace.update(cx, |workspace, cx| {
                                workspace.move_note(note, Some(name), cx);
                            });
                        }
                    },
                );
            }),
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let places = self.places(cx);
        let last = places.len() - 1;
        self.at = match (event.keystroke.key.as_str(), self.at) {
            ("escape", _) => {
                menus::close(window, cx);
                return cx.stop_propagation();
            }
            ("down", at) => Some(at.map_or(0, |at| (at + 1) % (last + 1))),
            // from the field, up goes to the last one
            ("up", None) => Some(last),
            ("up", Some(at)) => at.checked_sub(1),
            ("enter", Some(at)) => {
                cx.stop_propagation();
                return self.pick(places[at.min(last)].clone(), window, cx);
            }
            _ => return,
        };
        if let Some(at) = self.at.filter(|at| *at < last) {
            self.scroll.scroll_to_item(at);
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn row(
        &self,
        at: usize,
        place: &Place,
        searching: bool,
        holding: &HashSet<String>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let look = skin(cx).clone();
        let (own, name, inset, over, on) = match place {
            Place::None => (
                Icon::NoFolder,
                t("sidebar.unfiled"),
                0,
                String::new(),
                self.folders.is_empty(),
            ),
            Place::New => (Icon::Plus, t("folders.new"), 0, String::new(), false),
            Place::Folder(tag) => {
                let path = &tag.name;
                let own = if !searching && holding.contains(&key(path)) {
                    Icon::FolderOpen
                } else {
                    Icon::Folder
                };
                let on = self.folders.iter().any(|folder| key(folder) == key(path));
                let name: SharedString = leaf(path).to_owned().into();
                if searching {
                    (own, name, 0, path_said(parent(path)), on)
                } else {
                    (own, name, depth(path), String::new(), on)
                }
            }
        };
        let place = place.clone();
        #[expect(clippy::cast_precision_loss, reason = "folders are a few deep")]
        let inset = s(8. + inset as f32 * 16.);
        div()
            .id(("place", at))
            .test_support()
            .role(Role::MenuItemRadio)
            .aria_label(name.clone())
            .aria_selected(on)
            .flex()
            .flex_none()
            .items_center()
            .gap(s(8.))
            .h(s(32.))
            .pl(inset)
            .pr(s(8.))
            .rounded(s(4.))
            .cursor_pointer()
            .hover(|this| this.bg(look.hover))
            .when(self.at == Some(at), |this| this.bg(look.selection))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.pick(place.clone(), window, cx);
            }))
            .child(
                div()
                    .flex_none()
                    .text_color(if on { look.link } else { look.text })
                    .child(icon(own, s(16.))),
            )
            .child(div().min_w_0().truncate().child(name))
            .when(!over.is_empty(), |this| {
                this.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(s(12.))
                        .text_color(look.muted)
                        .child(over),
                )
            })
            .child(div().flex_1())
            .when(on, |this| {
                this.child(div().text_color(look.link).child(icon(Icon::Check, s(14.))))
            })
    }
}

impl Render for MoveTo {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = skin(cx).clone();
        let searching = !self.words(cx).is_empty();
        let places = self.places(cx);
        let holding = self.workspace.read(cx).holding();
        let none = searching && places.len() == 1;
        let last = places.len() - 1;
        let rows: Vec<_> = places[..last]
            .iter()
            .enumerate()
            .map(|(at, place)| {
                self.row(at, place, searching, &holding, cx)
                    .into_any_element()
            })
            .collect();
        let new = self.row(last, &places[last], searching, &holding, cx);
        div()
            .id("move-to")
            .test_support()
            .role(Role::Dialog)
            .aria_label(t("note.moveTo"))
            .w(s(264.))
            .max_h(s(440.))
            .flex()
            .flex_col()
            .p(s(8.))
            .rounded(s(8.))
            .border_1()
            .border_color(look.edge)
            .bg(look.surface)
            .text_color(look.text)
            .shadow_lg()
            .capture_key_down(cx.listener(Self::key))
            .child(search_field(
                "clear-folders",
                &self.find,
                t("folders.find"),
                t("list.clearSearch"),
                window,
                cx,
            ))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .mt(s(4.))
                    .child(
                        div()
                            .id("places")
                            .test_support()
                            .flex()
                            .flex_col()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .children(rows)
                            .when(none, |this| {
                                this.child(
                                    div()
                                        .p(s(8.))
                                        .text_color(look.muted)
                                        .child(t("folders.noneFound")),
                                )
                            }),
                    )
                    .vertical_scrollbar(&self.scroll),
            )
            .child(div().flex_none().h(px(1.)).my(s(4.)).bg(look.border))
            .child(new)
    }
}

#[cfg(test)]
mod tests {
    use super::plain;

    #[test]
    fn an_accent_is_no_obstacle() {
        assert_eq!(plain("Été à Nîmes"), "ete a nimes");
    }
}
