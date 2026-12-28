// SPDX-License-Identifier: AGPL-3.0-or-later

//! What is over and under the text of the open note and scrolls with it: what
//! the note waits for, its title, its folder and the notes that link to it.

use app_core::id::NoteId;
use app_core::model::NoteSummary;
use app_core::store::Resolution;
use gpui_kit::component::input::{Input, InputEvent, InputState, Position};
use gpui_kit::{
    AnyElement, App, Context, Entity, Focusable, FontWeight, IntoElement, Render, Role,
    TestSupportExt as _, Window, div, prelude::*, px,
};

use super::conflict;
use crate::icons::{Icon, icon};
use crate::look::{s, scaled, skin};
use crate::move_to;
use crate::text::{count, fill, t};
use crate::ui::{button, placed};
use crate::workspace::{Workspace, leaf, name_of, parent, path_said};

/// Where a caret `at` letters into `old` is in `new`: in the same words, or
/// before what changed.
fn follows(old: &str, new: &str, at: usize) -> usize {
    let (old, new): (Vec<_>, Vec<_>) = (old.chars().collect(), new.chars().collect());
    let same = |(a, b): &(&char, &char)| a == b;
    let before = old.iter().zip(&new).take_while(same).count();
    if at <= before {
        return at;
    }
    let room = old.len().min(new.len()) - before;
    let pairs = old.iter().rev().zip(new.iter().rev());
    let after = pairs.take(room).take_while(same).count();
    let left = old.len().saturating_sub(at);
    if left <= after {
        new.len() - left
    } else {
        new.len() - after
    }
}

/// Enter was pressed in the title: the text comes next.
pub struct ToText;

impl gpui_kit::EventEmitter<ToText> for Head {}

pub struct Head {
    workspace: Entity<Workspace>,
    title: Entity<InputState>,
    /// The note and the title that the field has. What an input method is
    /// composing is in the field alone, and stays there.
    given: Option<(NoteId, String)>,
}

impl Head {
    pub fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let title = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(&title, window, |this, field, event, _, cx| match event {
            InputEvent::Change => {
                let title = field.read(cx).value();
                this.workspace
                    .update(cx, |workspace, cx| workspace.edit_title(&title, cx));
                if let Some((_, given)) = &mut this.given {
                    *given = title.to_string();
                }
            }
            InputEvent::PressEnter { shift: false, .. } => cx.emit(ToText),
            _ => {}
        })
        .detach();
        cx.observe_in(&workspace, window, |this, _, window, cx| {
            this.follow(window, cx);
            cx.notify();
        })
        .detach();
        Self {
            workspace,
            title,
            given: None,
        }
    }

    /// Shows the title the note has: another note is open, or it was named
    /// elsewhere.
    pub fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(note) = &self.workspace.read(cx).current else {
            return;
        };
        let now = (note.id, note.title.clone());
        // called by its first line when it has none, as in the list
        let called = name_of("", &note.first_line);
        let changed = self.given.as_ref() != Some(&now);
        self.title.update(cx, |field, cx| {
            let old = field.value();
            if changed && old != now.1 {
                // named elsewhere while someone is in it
                let at = field.focus_handle(cx).is_focused(window).then(|| {
                    let at = field.cursor_position().character as usize;
                    follows(&old, &now.1, at)
                });
                field.set_value(now.1.clone(), window, cx);
                if let Some(at) = at.and_then(|at| u32::try_from(at).ok()) {
                    field.set_cursor_position(Position::new(0, at), window, cx);
                }
            }
            field.set_placeholder(called, window, cx);
        });
        self.given = Some(now);
    }

    pub fn focus_title(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.title.focus_handle(cx).focus(window, cx);
    }

    /// The folder line: plain words on the page, and a press moves the note.
    fn folder(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let look = skin(cx).clone();
        let note = self.workspace.read(cx).current.as_ref()?;
        let (id, folders) = (note.id, note.tags.clone());
        let mut path = div().flex().flex_wrap().min_w_0();
        if folders.is_empty() {
            path = path.child(t("sidebar.unfiled"));
        }
        for (at, folder) in folders.iter().enumerate() {
            let over = parent(folder);
            let mut before = String::from(if at > 0 { ", " } else { "" });
            if !over.is_empty() {
                before = format!("{before}{} › ", path_said(over));
            }
            path = path
                .child(before.replace(' ', "\u{a0}"))
                .child(div().text_color(look.text).child(leaf(folder).to_owned()));
        }
        let said: Vec<_> = folders.iter().map(|folder| path_said(folder)).collect();
        let said = if said.is_empty() {
            t("sidebar.unfiled").to_string()
        } else {
            said.join(", ")
        };
        let own = if folders.is_empty() {
            Icon::NoFolder
        } else {
            Icon::Folder
        };
        let (place, line) = placed(
            div()
                .id("note-folder")
                .test_support()
                .role(Role::Button)
                .aria_label(fill("note.inFolder", &[("name", &said)])),
        );
        let workspace = self.workspace.clone();
        Some(
            div()
                .flex()
                .pt(s(4.))
                .pb(s(12.))
                .child(
                    line.tab_index(0)
                        .flex()
                        .items_center()
                        .gap(s(8.))
                        .max_w_full()
                        .min_h(s(28.))
                        .rounded(s(4.))
                        .border_1()
                        .border_color(gpui_kit::transparent_black())
                        .text_size(s(13.))
                        .text_color(look.muted)
                        .cursor_pointer()
                        .hover(|this| this.text_color(look.text))
                        .focus_visible(|this| this.border_color(look.accent))
                        .on_click(move |_, window, cx| {
                            let at = place.get().bottom_left();
                            move_to::open(workspace.clone(), id, folders.clone(), at, window, cx);
                        })
                        .child(icon(own, s(14.)))
                        .child(path)
                        .child(icon(Icon::Down, s(14.))),
                )
                .into_any_element(),
        )
    }

    /// What the note waits for after a sync, or that it is in the trash.
    fn banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let look = skin(cx).clone();
        let workspace = self.workspace.read(cx);
        let note = workspace.current.as_ref()?;
        let (id, trashed) = (note.id, note.trashed_at.is_some());
        let own = self.workspace.clone();
        let restore = button("restore-note", t("conflict.restore"))
            .primary()
            .on_press(move |_, _, cx| {
                own.update(cx, |workspace, cx| workspace.restore(id, cx));
            });
        let settle = |keep: Resolution| {
            let own = self.workspace.clone();
            move |_: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut App| {
                own.update(cx, |workspace, cx| workspace.resolve(&keep, cx));
            }
        };
        let (own_icon, text, buttons) = match &workspace.conflict {
            Some(conflict) if conflict.kind == "merge" => {
                let compared = self.workspace.clone();
                let both = conflict::both(workspace);
                let buttons = vec![
                    button("compare", t("conflict.compare"))
                        .primary()
                        .on_press(move |_, window, cx| {
                            conflict::compare(compared.clone(), window, cx);
                        })
                        .into_any_element(),
                    // the merge of two rewrites can mix their words: the
                    // choice at hand keeps both whole
                    button("keep-both", t("conflict.keepBoth"))
                        .on_press(settle(both))
                        .into_any_element(),
                ];
                (Icon::Conflict, t("conflict.mergeText"), buttons)
            }
            Some(_) => {
                let mut buttons = Vec::new();
                if trashed {
                    buttons.push(restore.into_any_element());
                }
                let ok = button("settled", t("common.ok")).on_press(settle(Resolution::Merged));
                buttons.push(ok.into_any_element());
                (Icon::Conflict, t("conflict.deletedText"), buttons)
            }
            None if trashed => (
                Icon::Trash,
                t("note.trashedOpen"),
                vec![restore.into_any_element()],
            ),
            None => return None,
        };
        Some(
            div()
                .id("notice")
                .test_support()
                .role(Role::Status)
                .aria_label(text.clone())
                .flex()
                .flex_wrap()
                .items_center()
                .gap(s(12.))
                .mb(s(16.))
                .px(s(16.))
                .py(s(12.))
                .rounded(s(8.))
                .border_1()
                .border_l(px(3.))
                .border_color(look.warning)
                .child(icon(own_icon, s(18.)))
                .child(div().flex_1().min_w(s(240.)).child(text))
                .child(div().flex().flex_wrap().gap(s(8.)).children(buttons))
                .into_any_element(),
        )
    }
}

impl Render for Head {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = skin(cx).clone();
        div()
            .w_full()
            .pt(s(24.))
            .font_family(look.font.clone())
            .text_size(s(14.))
            .text_color(look.text)
            .children(self.banner(cx))
            .child(
                div()
                    .font_family(look.note.font.clone())
                    .text_size(s(30.))
                    .line_height(s(36.))
                    .font_weight(FontWeight::BOLD)
                    .child(
                        Input::new(&self.title)
                            .appearance(false)
                            .bordered(false)
                            .focus_bordered(false)
                            .aria_label(t("note.title"))
                            .h(scaled(38., cx))
                            .text_size(s(30.))
                            .line_height(s(36.))
                            .px(px(0.)),
                    ),
            )
            .children(self.folder(cx))
    }
}

/// The notes that link to the open one.
pub struct Foot {
    workspace: Entity<Workspace>,
    pub links: Vec<NoteSummary>,
}

impl Foot {
    pub fn new(workspace: Entity<Workspace>) -> Self {
        Self {
            workspace,
            links: Vec::new(),
        }
    }
}

impl Render for Foot {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = skin(cx).clone();
        let rows = self.links.iter().map(|link| {
            let id = link.id;
            let name = name_of(&link.title, &link.first_line);
            div()
                .id(gpui_kit::SharedString::from(format!("link-{id}")))
                .test_support()
                .role(Role::Link)
                .aria_label(name.clone())
                .tab_index(0)
                .py(s(4.))
                .truncate()
                .rounded(s(4.))
                .border_1()
                .border_color(gpui_kit::transparent_black())
                .text_color(look.link)
                .cursor_pointer()
                .hover(gpui_kit::Styled::underline)
                .focus_visible(|this| this.border_color(look.accent))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.workspace
                        .update(cx, |workspace, cx| workspace.open_linked(id, cx));
                }))
                .child(name)
        });
        div()
            .w_full()
            .mt(s(48.))
            .pt(s(16.))
            .border_t_1()
            .border_color(look.border)
            .font_family(look.font.clone())
            .text_size(s(14.))
            .child(
                div()
                    .pb(s(8.))
                    .text_size(s(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(look.muted)
                    .child(count("note.backlinks", self.links.len(), &[])),
            )
            .children(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_caret_stays_in_its_words_when_the_title_changes() {
        assert_eq!(follows("Beans", "Green beans", 5), 11);
        assert_eq!(follows("Été beans", "Été green beans", 3), 3);
        assert_eq!(follows("Été beans", "Été green beans", 6), 12);
        assert_eq!(follows("one two", "one", 7), 3);
        assert_eq!(follows("aa", "aaa", 2), 2);
        assert_eq!(follows("", "new", 0), 0);
    }
}
