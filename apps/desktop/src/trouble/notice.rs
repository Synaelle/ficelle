// SPDX-License-Identifier: AGPL-3.0-or-later

//! The card that offers a report of an error, and the report.

use std::time::Duration;

use app_core::model::{NoteScope, NoteSort};
use gpui_kit::component::WindowExt;
use gpui_kit::{
    AnyElement, App, ClipboardItem, Context, Role, SharedString, Task, TestSupportExt as _, Window,
    div, prelude::*,
};

use super::{Caught, Offered};
use crate::dialogs::dressed;
use crate::hub::hub;
use crate::icons::{Icon, icon};
use crate::look::{s, skin};
use crate::text::{fill, t};
use crate::ui::{button, icon_button};

/// Where the report goes.
pub const CONTACT: &str = "synaelle@protonmail.com";

/// How long the button says that the report is copied.
const COPIED_FOR: Duration = Duration::from_secs(2);

/// The titles of every note, which a report leaves out. Of locked notes
/// nothing is known, and nothing of them is in the report either.
fn titles(cx: &App) -> Vec<String> {
    let Some(notes) = hub(cx).read(cx).notes() else {
        return Vec::new();
    };
    let listed = notes.quietly(|s| {
        let mut all = s.store.list_notes(NoteScope::All, NoteSort::UpdatedDesc)?;
        all.extend(
            s.store
                .list_notes(NoteScope::Trash, NoteSort::UpdatedDesc)?,
        );
        Ok(all)
    });
    let listed = listed.unwrap_or_default().into_iter();
    listed.map(|note| note.title).collect()
}

/// The card, for the corner of the messages.
pub fn notice(cx: &App) -> Option<AnyElement> {
    let look = skin(cx).clone();
    let caught = cx.try_global::<Offered>()?.caught.clone()?;
    let said = caught.shown().said();
    let card =
        div()
            .id("trouble")
            .test_support()
            .role(Role::Alert)
            .aria_label(said.clone())
            .occlude()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(s(8.))
            .py(s(8.))
            .pl(s(12.))
            .pr(s(8.))
            .rounded(s(8.))
            .border_1()
            .border_color(look.edge)
            .bg(look.raised)
            .shadow_md()
            .child(div().flex_1().min_w(s(160.)).child(said))
            .child(button("report", t("errorReport.report")).small().on_press(
                move |_, window, cx| {
                    let titles = titles(cx);
                    dismiss(cx);
                    open(&caught, &titles, window, cx);
                },
            ))
            .child(
                icon_button("close-trouble", Icon::Close, t("common.close"))
                    .small(24., 14.)
                    .on_press(|_, _, cx| dismiss(cx)),
            );
    Some(card.into_any_element())
}

fn dismiss(cx: &mut App) {
    cx.default_global::<Offered>().caught = None;
    cx.refresh_windows();
}

struct Report {
    code: String,
    text: SharedString,
    open: bool,
    copied: bool,
    fading: Task<()>,
}

fn open(caught: &Caught, titles: &[String], window: &mut Window, cx: &mut App) {
    let report = cx.new(|_| Report {
        code: caught.code.clone(),
        text: caught.report(titles).into(),
        open: false,
        copied: false,
        fading: Task::ready(()),
    });
    window.open_dialog(cx, move |dialog, _, cx| {
        dressed(dialog, 480., cx)
            .title(t("errorReport.title"))
            .child(report.clone())
    });
}

impl Report {
    fn copy(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(self.text.to_string()));
        self.copied = true;
        self.fading = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            let _ = this.update(cx, |this, cx| {
                this.copied = false;
                cx.notify();
            });
        });
        cx.notify();
    }

    /// A mail with the code as its subject. Without a mail app the address
    /// stays on the screen.
    fn mail(&self) -> String {
        let name = app_brand::DISPLAY_NAME.replace(' ', "%20");
        format!("mailto:{CONTACT}?subject={name}%20{}", self.code)
    }
}

impl Render for Report {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = skin(cx).clone();
        let named = [("appName", app_brand::DISPLAY_NAME), ("address", CONTACT)];
        let mail = self.mail();
        let copied = if self.copied {
            "settings.contactCopied"
        } else {
            "errorReport.copy"
        };
        div()
            .id("error-report")
            .test_support()
            .role(Role::Group)
            .aria_label(t("errorReport.title"))
            .flex()
            .flex_col()
            .gap(s(12.))
            .child(fill("errorReport.intro", &named))
            .child(
                div()
                    .id("report-holds")
                    .test_support()
                    .role(Role::Button)
                    .aria_label(t("errorReport.holds"))
                    .aria_expanded(self.open)
                    .tab_index(0)
                    .flex()
                    .items_center()
                    .gap(s(4.))
                    .rounded(s(4.))
                    .border_1()
                    .border_color(gpui_kit::transparent_black())
                    .text_size(s(13.))
                    .text_color(look.link)
                    .cursor_pointer()
                    .focus_visible(|this| this.border_color(look.accent))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open = !this.open;
                        cx.notify();
                    }))
                    .child(icon(Icon::Right, s(14.)).turned("report-arrow", self.open))
                    .child(t("errorReport.holds")),
            )
            .when(self.open, |this| {
                this.child(
                    div()
                        .id("report-text")
                        .test_support()
                        .aria_label(self.text.clone())
                        .max_h(s(240.))
                        .overflow_y_scroll()
                        .p(s(8.))
                        .rounded(s(4.))
                        .bg(look.raised)
                        .font_family(look.code_font.clone())
                        .text_size(s(12.))
                        .children(self.text.lines().map(|line| {
                            // an empty one keeps its height
                            div().min_h(s(18.)).child(line.to_owned())
                        })),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(s(8.))
                    .child(
                        button("copy-report", t(copied))
                            .primary()
                            .on_press(cx.listener(|this, _, _, cx| this.copy(cx))),
                    )
                    .child(
                        button("mail-report", t("errorReport.mail"))
                            .on_press(move |_, _, cx| cx.open_url(&mail)),
                    ),
            )
    }
}
