// SPDX-License-Identifier: AGPL-3.0-or-later

//! The formatting buttons over the note.

use app_editor::{Editing, Editor, Formats, List, Mark};
use gpui_kit::{
    AnyElement, App, Bounds, Context, Entity, Pixels, Role, SharedString, TestSupportExt as _,
    Window, div, prelude::*,
};

use super::NoteView;
use crate::icons::Icon;
use crate::keys;
use crate::look::s;
use crate::menus::{self, row};
use crate::settings::prefs;
use crate::text::t;
use crate::ui::icon_button;

/// A button of the toolbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tool {
    Bold,
    Italic,
    Strike,
    Heading,
    Bullets,
    Numbers,
    Tasks,
    Quote,
    InlineCode,
    CodeBlock,
    Link,
    Table,
    Image,
}

/// In their order, each with the name it is hidden by in the settings, its
/// text and the name of its key.
const TOOLS: [(Tool, &str, &str, &str); 13] = [
    (Tool::Bold, "bold", "editor.bold", "bold"),
    (Tool::Italic, "italic", "editor.italic", "italic"),
    (Tool::Strike, "strike", "editor.strike", "strike"),
    (Tool::Heading, "heading", "editor.heading", ""),
    (Tool::Bullets, "list", "editor.bulletList", ""),
    (Tool::Numbers, "listOrdered", "editor.orderedList", ""),
    (Tool::Tasks, "tasks", "editor.checklist", "checklist"),
    (Tool::Quote, "quote", "editor.quote", ""),
    (Tool::InlineCode, "inlineCode", "editor.inlineCode", "code"),
    (Tool::CodeBlock, "code", "editor.code", ""),
    (Tool::Link, "link", "editor.link", "link"),
    (Tool::Table, "table", "editor.table", ""),
    (Tool::Image, "image", "editor.image", ""),
];

/// Each button by the name the settings keep for it, and the text that says
/// what it does.
pub fn tools() -> impl Iterator<Item = (&'static str, &'static str)> {
    TOOLS.iter().map(|(_, name, text, _)| (*name, *text))
}

impl Tool {
    fn icon(self) -> Icon {
        match self {
            Self::Bold => Icon::Bold,
            Self::Italic => Icon::Italic,
            Self::Strike => Icon::Strike,
            Self::Heading => Icon::Heading,
            Self::Bullets => Icon::Bullets,
            Self::Numbers => Icon::Numbers,
            Self::Tasks => Icon::Tasks,
            Self::Quote => Icon::Quote,
            Self::InlineCode => Icon::InlineCode,
            Self::CodeBlock => Icon::Code,
            Self::Link => Icon::Link,
            Self::Table => Icon::Table,
            Self::Image => Icon::Image,
        }
    }

    /// Whether the caret is in what the button makes. `None` for one that
    /// only puts something in.
    fn lit(self, formats: Formats) -> Option<bool> {
        Some(match self {
            Self::Bold => formats.bold,
            Self::Italic => formats.italic,
            Self::Strike => formats.strike,
            Self::Heading => formats.heading,
            Self::Bullets => formats.bullets,
            Self::Numbers => formats.numbers,
            Self::Tasks => formats.tasks,
            Self::Quote => formats.quote,
            Self::InlineCode => formats.code,
            Self::CodeBlock => formats.code_block,
            Self::Link => formats.link,
            Self::Table | Self::Image => return None,
        })
    }

    /// Does what the button says, with the keys back in the text.
    fn run(self, view: &Entity<NoteView>, window: &mut Window, cx: &mut App) {
        let editor = view.read(cx).editor.clone();
        let focus = gpui_kit::Focusable::focus_handle(editor.read(cx), cx);
        focus.focus(window, cx);
        let change: fn(&mut Editing) = match self {
            Self::Bold => |e| e.toggle(Mark::Bold),
            Self::Italic => |e| e.toggle(Mark::Italic),
            Self::Strike => |e| e.toggle(Mark::Strike),
            Self::InlineCode => |e| e.toggle(Mark::Code),
            Self::Heading => |e| e.toggle_heading(2),
            Self::Bullets => |e| e.toggle_list(List::Bullets),
            Self::Numbers => |e| e.toggle_list(List::Numbers),
            Self::Tasks => |e| e.toggle_list(List::Tasks),
            Self::Quote => Editing::toggle_quote,
            Self::CodeBlock => Editing::toggle_code_block,
            Self::Table => |e| {
                e.insert_table();
            },
            Self::Link => return editor.update(cx, Editor::ask_link),
            Self::Image => return view.update(cx, NoteView::pick_pictures),
        };
        editor.update(cx, |editor, cx| editor.edit(cx, change));
    }
}

/// The buttons that fit in `room`, in the design's pixels, and one that
/// opens the rest.
pub(super) fn toolbar(formats: Formats, room: f32, cx: &Context<NoteView>) -> AnyElement {
    let view = &cx.entity();
    let hidden = &prefs(cx).hidden_tools;
    let tools: Vec<_> = TOOLS
        .iter()
        .filter(|(_, name, ..)| !hidden.iter().any(|own| own == name))
        .collect();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a window has room for some buttons"
    )]
    let fit = (room / 32.).max(1.) as usize;
    let shown = if tools.len() <= fit {
        tools.len()
    } else {
        fit - 1
    };
    let buttons = tools[..shown].iter().map(|(tool, name, text, key)| {
        let (tool, own) = (*tool, view.clone());
        icon_button(
            SharedString::from(format!("tool-{name}")),
            tool.icon(),
            t(text),
        )
        .key(keys::said(key, cx))
        .when_some(tool.lit(formats), crate::ui::IconButton::lit)
        .disabled(tool == Tool::Table && formats.table)
        .keeps_focus()
        .on_press(move |_, window, cx| tool.run(&own, window, cx))
    });
    let rest: Vec<_> = tools[shown..].iter().map(|tool| **tool).collect();
    let more = (!rest.is_empty()).then(|| {
        let own = view.clone();
        icon_button("more-tools", Icon::More, t("editor.moreLabel"))
            .open(menus::open_for("more-tools", cx))
            .keeps_focus()
            .on_unfold(move |at, window, cx| rest_menu(&own, &rest, formats, at, window, cx))
    });
    div()
        .id("tools")
        .test_support()
        .role(Role::Toolbar)
        .aria_label(t("editor.toolbar"))
        .flex()
        .flex_1()
        .min_w_0()
        .h(s(32.))
        .children(buttons)
        .children(more)
        .into_any_element()
}

fn rest_menu(
    view: &Entity<NoteView>,
    tools: &[(Tool, &'static str, &'static str, &'static str)],
    formats: Formats,
    at: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let rows = tools
        .iter()
        .map(|(tool, _, text, _)| {
            let (tool, own) = (*tool, view.clone());
            let row = row(t(text), move |window, cx| tool.run(&own, window, cx));
            let row = row
                .icon(tool.icon())
                .disabled(tool == Tool::Table && formats.table);
            match tool.lit(formats) {
                Some(lit) => row.checked(lit),
                None => row,
            }
            .into()
        })
        .collect();
    menus::open_under("more-tools", at, rows, window, cx);
}
