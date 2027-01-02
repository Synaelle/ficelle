// SPDX-License-Identifier: AGPL-3.0-or-later

//! Every folder in one window: find, make, rename or move, merge, colour and
//! delete.

use app_core::id::TagId;
use app_core::model::Tag;
use gpui_kit::component::WindowExt;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::{
    App, Bounds, Context, Entity, Focusable, KeyDownEvent, Pixels, Role, ScrollHandle,
    SharedString, Subscription, TestSupportExt as _, Window, div, prelude::*,
};

use crate::dialogs::{ask_text, dressed};
use crate::icons::Icon;
use crate::look::{s, skin};
use crate::menus;
use crate::sidebar::{folder_menu, mark};
use crate::text::{count, fill, t};
use crate::ui::{boxed_field, button, high, icon_button, search_field};
use crate::workspace::{Workspace, depth, key, leaf, path_said};

struct Folders {
    workspace: Entity<Workspace>,
    find: Entity<InputState>,
    renaming: Option<(TagId, Entity<InputState>, Subscription)>,
    scroll: ScrollHandle,
}

/// Opens the window.
pub fn open(workspace: Entity<Workspace>, window: &mut Window, cx: &mut App) {
    // what failed before is not about what is done here
    workspace.update(cx, Workspace::close_error);
    let view = cx.new(|cx| {
        let find = cx.new(|cx| InputState::new(window, cx).placeholder(t("folders.find")));
        cx.observe(&find, |_, _, cx| cx.notify()).detach();
        cx.observe(&workspace, |_, _, cx| cx.notify()).detach();
        Folders {
            workspace,
            find,
            renaming: None,
            scroll: ScrollHandle::new(),
        }
    });
    window.open_dialog(cx, move |dialog, _, cx| {
        dressed(dialog, 560., cx)
            .title(t("folders.title"))
            .child(view.clone())
    });
}

impl Folders {
    fn rename(&mut self, tag: &Tag, window: &mut Window, cx: &mut Context<Self>) {
        // the whole path: another one moves the folder
        let path = tag.name.clone();
        let field = cx.new(|cx| InputState::new(window, cx).default_value(path));
        let events = cx.subscribe_in(&field, window, |this, _, event, _, cx| {
            if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.renamed(cx);
            }
        });
        field.focus_handle(cx).focus(window, cx);
        self.renaming = Some((tag.id, field, events));
        cx.notify();
    }

    fn renamed(&mut self, cx: &mut Context<Self>) {
        let Some((id, field, _)) = self.renaming.take() else {
            return;
        };
        cx.notify();
        let name = field.read(cx).value().trim().to_owned();
        self.workspace.update(cx, |workspace, cx| {
            let was = workspace.tag(id).map(|tag| tag.name.clone());
            if !name.is_empty() && was.is_some_and(|was| was != name) {
                workspace.rename_folder(id, &name, cx);
            }
        });
    }

    fn make(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let own = self.workspace.clone();
        let typed = self.find.read(cx).value();
        ask_text(t("folders.name"), typed, window, cx, move |name, _, cx| {
            if !name.trim().is_empty() {
                own.update(cx, |workspace, cx| workspace.create_folder(name, cx));
            }
        });
    }

    fn row(&self, tag: &Tag, tree: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = skin(cx).clone();
        let menu_id = SharedString::from(format!("manage-{}", tag.id));
        #[expect(clippy::cast_precision_loss, reason = "folders are a few deep")]
        let inset = if tree {
            depth(&tag.name) as f32 * 16.
        } else {
            0.
        };
        let name: SharedString = if tree {
            leaf(&tag.name).to_owned().into()
        } else {
            path_said(&tag.name).into()
        };
        let notes = usize::try_from(tag.note_count).unwrap_or(0);
        let counted = if notes == 0 {
            t("folders.noNotes")
        } else {
            count("folders.notes", notes, &[])
        };
        let renaming = self.renaming.as_ref().filter(|(id, ..)| *id == tag.id);
        let named = if let Some((_, field, _)) = renaming {
            div()
                .flex_1()
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                    if event.keystroke.key == "escape" {
                        this.renaming = None;
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .child(high(boxed_field(field, t("folders.rename"), cx), 30.))
                .into_any_element()
        } else {
            let own = tag.clone();
            div()
                .id(SharedString::from(format!("name-{}", tag.id)))
                .test_support()
                .flex_1()
                .min_w_0()
                .truncate()
                .when(notes == 0, |this| this.text_color(look.muted))
                .on_click(
                    cx.listener(move |this, event: &gpui_kit::ClickEvent, window, cx| {
                        if event.click_count() == 2 {
                            this.rename(&own, window, cx);
                        }
                    }),
                )
                .child(name)
                .into_any_element()
        };
        let own = tag.clone();
        let view = cx.entity();
        let options = icon_button(
            SharedString::from(format!("options-{}", tag.id)),
            Icon::More,
            fill("folders.options", &[("name", &path_said(&tag.name))]),
        )
        .open(menus::open_for(&menu_id, cx))
        .on_unfold(move |at: Bounds<Pixels>, window, cx| {
            let workspace = view.read(cx).workspace.clone();
            let (this, tag) = (view.clone(), own.clone());
            let items = folder_menu(&workspace, &own, cx, move |window, cx| {
                this.update(cx, |this, cx| this.rename(&tag, window, cx));
            });
            menus::open_under(menu_id.clone(), at, items, window, cx);
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(s(8.))
            .min_h(s(40.))
            .pl(s(12. + inset))
            .pr(s(4.))
            .border_b_1()
            .border_color(look.border)
            .child(named)
            .children(mark(tag, cx))
            .child(
                div()
                    .flex_none()
                    .text_size(s(12.))
                    .text_color(look.muted)
                    .child(counted),
            )
            .child(options)
    }
}

impl Render for Folders {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = skin(cx).clone();
        let words = key(self.find.read(cx).value().trim());
        let tree = words.is_empty();
        let tags = self.workspace.read(cx).tags.clone();
        let rows: Vec<_> = tags
            .iter()
            .filter(|tag| tree || key(&tag.name).contains(&words))
            .map(|tag| self.row(tag, tree, cx).into_any_element())
            .collect();
        let error = self.workspace.read(cx).error.clone();
        let nothing = rows.is_empty().then(|| {
            t(if tree {
                "folders.none"
            } else {
                "folders.noneFound"
            })
        });
        let high = window.viewport_size().height * 0.5;
        div()
            .id("folder-window")
            .test_support()
            .role(Role::Group)
            .aria_label(t("folders.title"))
            .flex()
            .flex_col()
            .gap(s(12.))
            .child(div().text_color(look.muted).child(t("folders.lead")))
            .child(
                div()
                    .flex()
                    .gap(s(8.))
                    .child(
                        search_field(
                            "clear-found",
                            &self.find,
                            t("folders.find"),
                            t("list.clearSearch"),
                            window,
                            cx,
                        )
                        .flex_1()
                        .min_w_0(),
                    )
                    .child(
                        button("make-folder", t("folders.new"))
                            .icon(Icon::Plus)
                            .primary()
                            .on_press(cx.listener(|this, _, window, cx| this.make(window, cx))),
                    ),
            )
            .children(error.map(|error| {
                div()
                    .id("folder-error")
                    .test_support()
                    .role(Role::Alert)
                    .aria_label(error.reason.clone())
                    .text_color(look.danger)
                    .child(error.said())
            }))
            .child(
                div()
                    .relative()
                    .child(
                        div()
                            .id("folder-rows")
                            .test_support()
                            .flex()
                            .flex_col()
                            .max_h(high)
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .children(rows)
                            .children(
                                nothing.map(|text| {
                                    div().py(s(16.)).text_color(look.muted).child(text)
                                }),
                            ),
                    )
                    .vertical_scrollbar(&self.scroll),
            )
    }
}
