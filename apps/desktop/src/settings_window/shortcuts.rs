// SPDX-License-Identifier: AGPL-3.0-or-later

//! The page Shortcuts of the settings: the key of each action.

use gpui_kit::{AnyView, App, Context, Entity, SharedString, Window, div, prelude::*};

use super::controls::{self, group, row};
use super::recording::{Recorder, key_button};
use crate::keys;
use crate::settings::{change, prefs};
use crate::text::{fill, t};
use crate::ui::button;

struct Page {
    recorder: Entity<Recorder>,
}

pub fn page(_: &mut Window, cx: &mut App) -> AnyView {
    cx.new(|cx| {
        let recorder = cx.new(|_| Recorder::default());
        cx.observe(&recorder, |_, _, cx| cx.notify()).detach();
        Page { recorder }
    })
    .into()
}

fn name_of(action: &str) -> SharedString {
    t(&format!("shortcuts.{action}"))
}

/// The names of its rows, for the search.
pub fn words(_: &App) -> Vec<SharedString> {
    keys::actions().map(name_of).collect()
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = keys::actions().map(|action| {
            let name = name_of(action);
            let button = key_button(
                &self.recorder,
                action,
                &name,
                &keys::said(action, cx),
                false,
                cx,
                move |key, _, cx| {
                    change(cx, |prefs| {
                        prefs.shortcuts.insert(action.to_owned(), key);
                    });
                },
            );
            // only one of them does something
            let twice = keys::same_as(action, cx).map(|other| {
                let other = if other == keys::QUICK_NOTE {
                    t("settings.quickNote")
                } else {
                    name_of(other)
                };
                fill("settings.shortcutTwice", &[("name", &other)])
            });
            let row = row(name);
            match twice {
                Some(twice) => row.warning(twice),
                None => row,
            }
            .control(button)
        });
        let changed = !prefs(cx).shortcuts.is_empty();
        controls::page("shortcuts-page")
            .child(group().children(rows))
            .when(changed, |this| {
                this.child(
                    div().flex().child(
                        button("reset-shortcuts", t("settings.resetShortcuts"))
                            .on_press(|_, _, cx| change(cx, |prefs| prefs.shortcuts.clear())),
                    ),
                )
            })
    }
}
