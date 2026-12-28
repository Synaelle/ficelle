// SPDX-License-Identifier: AGPL-3.0-or-later

//! The page About of the settings: which app and version, whom to write to,
//! and what it is built on.

use std::sync::LazyLock;
use std::time::Duration;

use gpui_kit::{
    AnyView, App, ClipboardItem, Context, FontWeight, SharedString, Task, TestSupportExt as _,
    Window, div, prelude::*,
};

use super::controls::{self, group, inside, muted, press_row, row};
use crate::knot::knot;
use crate::look::{s, skin};
use crate::text::t;
use crate::ui::button;

/// Where to write to.
const CONTACT: &str = "synaelle@protonmail.com";
/// How long the button says that it did.
const COPIED_FOR: Duration = Duration::from_secs(2);

/// The list the project keeps, read as it is written.
const CREDITS: &str = include_str!("../../../../CREDITS.md");

/// Something the app is built on.
#[derive(Debug, PartialEq, Eq)]
struct Credit {
    name: SharedString,
    used_for: SharedString,
    licence: SharedString,
}

/// The groups of the list, each with its title.
static GROUPS: LazyLock<Vec<(SharedString, Vec<Credit>)>> = LazyLock::new(|| read(CREDITS));

fn read(source: &str) -> Vec<(SharedString, Vec<Credit>)> {
    let mut groups: Vec<(SharedString, Vec<Credit>)> = Vec::new();
    for line in source.lines() {
        if let Some(title) = line.strip_prefix("### ") {
            groups.push((title.to_owned().into(), Vec::new()));
        } else if let (Some(credit), Some((_, credits))) = (credit(line), groups.last_mut()) {
            credits.push(credit);
        }
    }
    groups
}

/// `- [name](address), what for. licence.`
fn credit(line: &str) -> Option<Credit> {
    let (name, rest) = line.strip_prefix("- [")?.split_once("](")?;
    let (_, rest) = rest.split_once("), ")?;
    let (used_for, licence) = rest.trim_end_matches('.').rsplit_once(". ")?;
    let owned = |text: &str| SharedString::from(text.to_owned());
    Some(Credit {
        name: owned(name),
        used_for: owned(used_for),
        licence: owned(licence),
    })
}

struct Page {
    /// The address was just copied.
    copied: Option<Task<()>>,
    credits: bool,
    details: bool,
}

pub fn page(_: &mut Window, cx: &mut App) -> AnyView {
    cx.new(|_| Page {
        copied: None,
        credits: false,
        details: false,
    })
    .into()
}

/// The names of its rows, for the search.
pub fn words(_: &App) -> Vec<SharedString> {
    ["settings.contact", "settings.credits", "settings.details"]
        .map(t)
        .to_vec()
}

impl Page {
    fn copy(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(CONTACT.to_owned()));
        self.copied = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            let _ = this.update(cx, |this, cx| {
                this.copied = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn identity(cx: &App) -> impl IntoElement + use<> {
        let version = format!("{} {}", t("settings.version"), app_brand::VERSION);
        inside()
            .flex_row()
            .items_center()
            .child(knot("about-knot", 40.))
            .child(
                div()
                    .id("version")
                    .test_support()
                    .aria_label(version.clone())
                    .min_w_0()
                    .child(
                        div()
                            .text_size(s(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(app_brand::DISPLAY_NAME),
                    )
                    .child(muted(version, cx)),
            )
    }

    fn credits(cx: &App) -> impl IntoElement + use<> {
        let muted_color = skin(cx).muted;
        let intro = div()
            .flex()
            .flex_wrap()
            .gap(s(4.))
            .text_color(muted_color)
            .child(t("settings.creditsMadeBy"))
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Synaelle"));
        let groups = GROUPS.iter().map(|(title, credits)| {
            let rows = credits.iter().map(|credit| {
                div()
                    .flex()
                    .items_center()
                    .gap(s(12.))
                    .py(s(4.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(credit.name.clone()),
                            )
                            .child(muted(credit.used_for.clone(), cx)),
                    )
                    .child(muted(credit.licence.clone(), cx).flex_none().max_w(s(190.)))
            });
            div()
                .w_full()
                .flex()
                .flex_col()
                .pt(s(8.))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(muted_color)
                        .child(title.clone()),
                )
                .children(rows)
        });
        inside()
            .id("credits-list")
            .test_support()
            .text_size(s(13.))
            .child(intro)
            .children(groups)
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let copy = if self.copied.is_some() {
            t("settings.contactCopied")
        } else {
            t("recovery.copy")
        };
        let contact = row(t("settings.contact")).help(CONTACT.into()).control(
            button("copy-contact", copy).on_press(cx.listener(|this, _, _, cx| {
                this.copy(cx);
            })),
        );
        let credits = press_row("credits", t("settings.credits"))
            .folds(self.credits)
            .on_press(cx.listener(|this, _, _, cx| {
                this.credits = !this.credits;
                cx.notify();
            }));
        let details = press_row("details", t("settings.details"))
            .folds(self.details)
            .on_press(cx.listener(|this, _, _, cx| {
                this.details = !this.details;
                cx.notify();
            }));
        let detail = |name: &str, value: SharedString| row(t(name)).control(muted(value, cx));
        controls::page("about-page")
            .child(group().child(Self::identity(cx)))
            .child(
                group()
                    .child(contact)
                    .child(credits)
                    .when(self.credits, |this| this.child(Self::credits(cx)))
                    .child(details)
                    .when(self.details, |this| {
                        let protocol = app_protocol::PROTOCOL_VERSION.to_string();
                        this.child(detail("settings.buildDate", app_brand::BUILD_DATE.into()))
                            .child(detail("settings.protocol", protocol.into()))
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_credit_of_the_list_is_read() {
        let lines = CREDITS.lines().filter(|line| line.starts_with("- ["));
        let read: usize = GROUPS.iter().map(|(_, credits)| credits.len()).sum();
        assert_eq!(read, lines.count());
        assert!(GROUPS.len() > 3);
        let first = credit("- [a b](https://c.d), what, for. MIT or Apache-2.0.").unwrap();
        assert_eq!(first.used_for, "what, for");
        assert_eq!(first.licence, "MIT or Apache-2.0");
    }
}
