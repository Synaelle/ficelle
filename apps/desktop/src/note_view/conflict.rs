// SPDX-License-Identifier: AGPL-3.0-or-later

//! Compares the texts of a note that was rewritten on two devices at once.

use app_core::store::Resolution;
use gpui_kit::component::WindowExt;
use gpui_kit::{
    App, Entity, FontWeight, SharedString, TestSupportExt as _, Window, div, prelude::*,
};

use crate::dialogs::dressed;
use crate::look::{s, skin};
use crate::text::{fill, t};
use crate::ui::button;
use crate::workspace::Workspace;

/// Both texts, the other device's in a note beside this one, which has its
/// title.
pub fn both(workspace: &Workspace) -> Resolution {
    let theirs = workspace.conflict.as_ref().and_then(|c| c.theirs.as_ref());
    let own = workspace.current.as_ref().map(|note| note.title.clone());
    let title = theirs
        .map(|side| side.title.clone())
        .filter(|title| !title.is_empty())
        .or(own.filter(|title| !title.is_empty()))
        .unwrap_or_else(|| t("note.untitled").to_string());
    Resolution::Both {
        copy_title: fill("conflict.copyTitle", &[("title", &title)]).to_string(),
    }
}

/// The text as it was written: the backslashes before stars or brackets
/// typed as such are Markdown's.
fn readable(body: &str) -> String {
    const ESCAPED: &str = "\\`*_{}[]()#+-.!|<>~";
    let mut out = String::with_capacity(body.len());
    let mut letters = body.chars().peekable();
    while let Some(letter) = letters.next() {
        match letters.peek() {
            Some(next) if letter == '\\' && ESCAPED.contains(*next) => {
                out.extend(letters.next());
            }
            _ => out.push(letter),
        }
    }
    out
}

/// Opens the comparison.
pub fn compare(workspace: Entity<Workspace>, window: &mut Window, cx: &mut App) {
    let open = workspace.read(cx);
    let (Some(conflict), Some(note)) = (&open.conflict, &open.current) else {
        return;
    };
    let (Some(mine), Some(theirs)) = (&conflict.mine, &conflict.theirs) else {
        return;
    };
    let texts: Vec<(&str, SharedString, SharedString)> = [
        ("conflict.mine", &mine.title, &mine.body),
        ("conflict.theirs", &theirs.title, &theirs.body),
        ("conflict.merged", &note.title, &note.body),
    ]
    .into_iter()
    .map(|(name, title, body)| {
        let title = if title.trim().is_empty() {
            t("note.untitled")
        } else {
            title.clone().into()
        };
        (name, title, readable(body).into())
    })
    .collect();
    let both = both(open);
    window.open_dialog(cx, move |dialog, window, cx| {
        let look = skin(cx).clone();
        let high = window.viewport_size().height * 0.5;
        let columns = texts.iter().map(|(name, title, body)| {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(s(8.))
                .p(s(12.))
                .rounded(s(8.))
                .border_1()
                .border_color(look.border)
                .bg(look.bg)
                .child(
                    div()
                        .text_size(s(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(look.muted)
                        .child(t(name)),
                )
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title.clone()))
                .child(
                    div()
                        .id(*name)
                        .test_support()
                        .h(high)
                        .overflow_y_scroll()
                        .font_family(look.code_font.clone())
                        .text_size(s(13.))
                        .child(body.clone()),
                )
        });
        let keep = |id: &'static str, name: &str, keep: Resolution| {
            let own = workspace.clone();
            button(id, t(name)).on_press(move |_, window, cx| {
                window.close_dialog(cx);
                own.update(cx, |workspace, cx| workspace.resolve(&keep, cx));
            })
        };
        dressed(dialog, 1100., cx)
            .title(t("conflict.title"))
            .child(
                div()
                    .pb(s(12.))
                    .text_color(look.muted)
                    .child(t("conflict.help")),
            )
            .child(div().flex().gap(s(12.)).children(columns))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(s(8.))
                    .pt(s(16.))
                    .child(keep("keep-merged", "conflict.keepMerged", Resolution::Merged).primary())
                    .child(keep("keep-mine", "conflict.keepMine", Resolution::Mine))
                    .child(keep(
                        "keep-theirs",
                        "conflict.keepTheirs",
                        Resolution::Theirs,
                    ))
                    .child(keep("keep-both", "conflict.keepBoth", both.clone())),
            )
    });
}

#[cfg(test)]
mod tests {
    use super::readable;

    #[test]
    fn a_text_reads_as_it_was_typed() {
        assert_eq!(readable("2 \\* 3 \\[x\\] \\n \\"), "2 * 3 [x] \\n \\");
    }
}
