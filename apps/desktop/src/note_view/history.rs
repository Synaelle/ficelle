// SPDX-License-Identifier: AGPL-3.0-or-later

//! The earlier versions of the open note, in a sheet over its right.

use app_core::model::{NoteVersion, VersionReason};
use gpui_kit::{
    AnyElement, Context, FontWeight, KeyDownEvent, Role, TestSupportExt as _, Window, div,
    prelude::*,
};

use super::NoteView;
use crate::dialogs::ask;
use crate::icons::Icon;
use crate::look::{s, skin};
use crate::settings::prefs;
use crate::text::{fill, t};
use crate::ui::{button, icon_button};
use crate::when::stamp;

/// The start of a version's text, to tell them apart: the marks and the line
/// of the title are left out.
fn opening(version: &NoteVersion) -> String {
    const LONGEST: usize = 120;
    let mut lines: Vec<_> = version.body.lines().map(str::trim).collect();
    let titled = |line: &&str| line.trim_start_matches('#').trim() == version.title.trim();
    if lines.first().is_some_and(titled) {
        lines.remove(0);
    }
    let bare: String = lines
        .join(" ")
        .chars()
        .map(|letter| {
            if "#>*_`~[]()|-".contains(letter) {
                ' '
            } else {
                letter
            }
        })
        .collect();
    let words: Vec<_> = bare.split_whitespace().collect();
    let text = words.join(" ");
    match text.char_indices().nth(LONGEST) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text,
    }
}

fn reason(version: &NoteVersion) -> Option<&'static str> {
    match version.reason {
        VersionReason::Edit => None,
        VersionReason::BeforeRestore => Some("note.version_beforeRestore"),
        VersionReason::MineBeforeMerge => Some("note.version_mineBeforeMerge"),
        VersionReason::TheirsBeforeMerge => Some("note.version_theirsBeforeMerge"),
        VersionReason::FromBackup => Some("note.version_fromBackup"),
    }
}

impl NoteView {
    pub(super) fn show_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let versions = self
            .workspace
            .update(cx, super::super::workspace::Workspace::versions);
        self.versions = Some(versions);
        self.sheet.focus(window, cx);
        cx.notify();
    }

    fn close_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.versions = None;
        self.focus_text(window, cx);
        cx.notify();
    }

    fn restore(&self, version: &NoteVersion, window: &mut Window, cx: &mut Context<Self>) {
        let (id, own) = (version.id, self.workspace.clone());
        let when = stamp(version.created_at, prefs(cx).clock);
        ask(
            fill("note.restoreConfirm", &[("when", &when)]),
            t("note.restore"),
            false,
            window,
            cx,
            move |_, cx| own.update(cx, |workspace, cx| workspace.restore_version(id, cx)),
        );
    }

    pub(super) fn history(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let look = skin(cx).clone();
        let versions = self.versions.as_ref()?;
        let rows = versions.iter().enumerate().map(|(at, version)| {
            let title = if version.title.is_empty() {
                t("note.untitled")
            } else {
                version.title.clone().into()
            };
            let small = || div().text_size(s(12.)).text_color(look.muted);
            let text = opening(version);
            let own = version.clone();
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_between()
                .gap(s(8.))
                .py(s(8.))
                .border_b_1()
                .border_color(look.border)
                .child(
                    div()
                        .min_w_0()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(stamp(version.created_at, prefs(cx).clock)),
                        )
                        .child(div().text_color(look.muted).child(title))
                        .children(reason(version).map(|reason| small().child(t(reason))))
                        .when(!text.is_empty(), |this| this.child(small().child(text))),
                )
                .child(
                    button(("restore-version", at), t("note.restore"))
                        .icon(Icon::Restore)
                        .on_press(cx.listener(move |this, _, window, cx| {
                            this.restore(&own, window, cx);
                        })),
                )
        });
        let none = versions.is_empty();
        Some(
            div()
                .id("history")
                .test_support()
                .role(Role::Dialog)
                .aria_label(t("note.history"))
                .track_focus(&self.sheet)
                .occlude()
                .absolute()
                .top_0()
                .bottom_0()
                .right_0()
                .w(s(360.))
                .max_w_full()
                .flex()
                .flex_col()
                .bg(look.bg)
                .border_l_1()
                .border_color(look.border)
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        this.close_history(window, cx);
                        cx.stop_propagation();
                    }
                }))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .h(s(48.))
                        .px(s(12.))
                        .border_b_1()
                        .border_color(look.border)
                        .child(
                            div()
                                .flex_1()
                                .text_size(s(16.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(t("note.history")),
                        )
                        .child(
                            icon_button("close-history", Icon::Close, t("common.close")).on_press(
                                cx.listener(|this, _, window, cx| this.close_history(window, cx)),
                            ),
                        ),
                )
                .child(
                    div()
                        .id("versions")
                        .test_support()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .px(s(12.))
                        .py(s(8.))
                        .children(rows)
                        .when(none, |this| {
                            this.child(div().text_color(look.muted).child(t("note.noVersions")))
                        }),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use app_core::id::{NoteId, VersionId};

    use super::*;

    #[test]
    fn a_version_opens_with_its_words() {
        let version = |title: &str, body: &str| NoteVersion {
            id: VersionId::new(),
            note_id: NoteId::new(),
            title: title.into(),
            body: body.into(),
            created_at: 0,
            reason: VersionReason::Edit,
        };
        let text = "# Seeds\n\n- **beans** and\n- [peas](x)";
        assert_eq!(opening(&version("Seeds", text)), "beans and peas x");
        assert_eq!(opening(&version("", &"é".repeat(130))).chars().count(), 121);
    }
}
