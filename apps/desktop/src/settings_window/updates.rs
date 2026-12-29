// SPDX-License-Identifier: AGPL-3.0-or-later

//! The page Updates of the settings: how versions come, and a look right now.
//! When a package manager brings them, one line says so and the rows stay,
//! greyed.

use gpui_kit::{
    AnyElement, AnyView, App, Context, Entity, Role, SharedString, TestSupportExt as _, Window,
    div, prelude::*,
};

use super::controls::{self, group, muted, press_row, row, switch};
use crate::look::{s, skin};
use crate::settings::{change, prefs};
use crate::text::t;
use crate::ui::button;
use crate::updates::{Channel, Updates, can_notify, has_channels, updates};

struct Page {
    updates: Entity<Updates>,
}

/// Whether this build has the page: a numbered release or a nightly.
pub fn here() -> bool {
    crate::updates::here()
}

pub fn page(_: &mut Window, cx: &mut App) -> AnyView {
    cx.new(|cx| {
        let updates = updates(cx);
        cx.observe(&updates, |_, _, cx| cx.notify()).detach();
        Page { updates }
    })
    .into()
}

/// The names of its rows, for the search.
pub fn words(_: &App) -> Vec<SharedString> {
    let mut words = vec![t("appUpdate.checks"), t("appUpdate.check")];
    words.extend(can_notify().then(|| t("appUpdate.notify")));
    words.extend(has_channels().then(|| t("appUpdate.nightlyVersions")));
    words
}

impl Page {
    /// The version that was found, or a look for one.
    fn found(&self, elsewhere: bool, cx: &mut Context<Self>) -> AnyElement {
        let own = self.updates.read(cx);
        if let Some(found) = own.says_found() {
            let (says, can) = own.button();
            let name = found.clone();
            let far = own.says_far();
            let go = button("settings-update", says)
                .primary()
                .disabled(!can)
                .on_press(cx.listener(|this, _, _, cx| {
                    this.updates.update(cx, Updates::press);
                }));
            let row = row(name).control(go);
            return match far {
                Some(far) => row.help(far),
                None => row,
            }
            .into_any_element();
        }
        let checking = own.is_checking();
        let help = own.says_none(cx).filter(|_| !elsewhere);
        let row = press_row(
            "check-updates",
            t(if checking {
                "appUpdate.checking"
            } else {
                "appUpdate.check"
            }),
        )
        .disabled(checking || elsewhere)
        .on_press(cx.listener(|this, _, _, cx| {
            this.updates.update(cx, |own, cx| own.check(cx).detach());
        }));
        match help {
            Some(help) => row.help(help),
            None => row,
        }
        .into_any_element()
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let own = self.updates.read(cx);
        let elsewhere = own.elsewhere();
        let error = own.says_error();
        let prefs = prefs(cx);
        let looks = prefs.update_checks && !elsewhere;
        let tells = prefs.update_notifications && !elsewhere;
        let nightly = prefs.channel == Channel::Nightly && !elsewhere;
        let checks = switch(
            "update-checks",
            t("appUpdate.checks"),
            looks,
            |on, _, cx| {
                change(cx, |prefs| prefs.update_checks = on);
            },
        )
        .disabled(elsewhere);
        let checks = row(t("appUpdate.checks")).control(checks);
        // off, a security fix is not told either
        let checks = if looks || elsewhere {
            checks
        } else {
            checks.help(t("appUpdate.checksOff"))
        };
        let notify = can_notify().then(|| {
            let name = t("appUpdate.notify");
            let flip = switch("update-notify", name.clone(), tells, |on, _, cx| {
                change(cx, |prefs| prefs.update_notifications = on);
            });
            row(name).control(flip.disabled(elsewhere))
        });
        let channel = has_channels().then(|| {
            let name = t("appUpdate.nightlyVersions");
            let flip = switch("update-nightly", name.clone(), nightly, |on, _, cx| {
                let next = if on {
                    Channel::Nightly
                } else {
                    Channel::Stable
                };
                updates(cx).update(cx, |own, cx| own.choose(next, cx));
            });
            row(name).control(flip.disabled(elsewhere))
        });
        let found = self.found(elsewhere, cx);
        let danger = skin(cx).danger;
        controls::page("updates-page")
            .children(elsewhere.then(|| muted(t("appUpdate.fromPackage"), cx)))
            .child(
                group()
                    .child(checks)
                    .children(notify)
                    .children(channel)
                    .child(found)
                    .children(error.map(|error| {
                        div()
                            .id("settings-update-error")
                            .test_support()
                            .role(Role::Alert)
                            .aria_label(error.clone())
                            .px(s(12.))
                            .pb(s(12.))
                            .text_color(danger)
                            .child(error)
                    })),
            )
    }
}
