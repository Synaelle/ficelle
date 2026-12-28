// SPDX-License-Identifier: AGPL-3.0-or-later

//! The page Language of the settings: the app's language and its clock.

use gpui_kit::{AnyView, App, Context, SharedString, Window, prelude::*};

use super::controls::{self, choice_menu, group, row};
use crate::settings::{Clock, change, prefs};
use crate::text::{fill, french_done, t};

/// The languages of the app. Each says its own name.
const LANGUAGES: [Option<&str>; 3] = [None, Some("en"), Some("fr")];
const CLOCKS: [Clock; 3] = [Clock::System, Clock::TwentyFour, Clock::Twelve];
/// The width of the menus of this page.
const WIDTH: f32 = 210.;

struct Page;

pub fn page(_: &mut Window, cx: &mut App) -> AnyView {
    cx.new(|_| Page).into()
}

/// The names of its rows, for the search.
pub fn words(_: &App) -> Vec<SharedString> {
    vec![t("settings.language"), t("settings.clock")]
}

/// Français, and how much of it is there while some is missing.
fn french() -> SharedString {
    let done = french_done();
    if done >= 100 {
        return "Français".into();
    }
    let share = fill("settings.languageDone", &[("percent", &format!("{done}%"))]);
    format!("Français, {share}").into()
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let own = prefs(cx);
        let language = own.language.as_deref();
        let language = choice_menu(
            "language",
            t("settings.language"),
            vec![t("settings.languageSystem"), "English".into(), french()],
            LANGUAGES
                .iter()
                .position(|code| *code == language)
                .unwrap_or_default(),
            WIDTH,
            cx,
            |at, _, cx| {
                change(cx, |prefs| {
                    prefs.language = LANGUAGES[at].map(str::to_owned);
                });
            },
        );
        let clock = choice_menu(
            "clock",
            t("settings.clock"),
            vec![
                t("settings.clock_system"),
                t("settings.clock_24"),
                t("settings.clock_12"),
            ],
            CLOCKS
                .iter()
                .position(|clock| *clock == own.clock)
                .unwrap_or_default(),
            WIDTH,
            cx,
            |at, _, cx| change(cx, |prefs| prefs.clock = CLOCKS[at]),
        );
        controls::page("language-page").child(
            group()
                .child(row(t("settings.language")).control(language))
                .child(row(t("settings.clock")).control(clock)),
        )
    }
}
