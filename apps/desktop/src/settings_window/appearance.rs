// SPDX-License-Identifier: AGPL-3.0-or-later

//! The page Appearance of the settings: colours, sizes and motion.

use gpui_kit::{AnyView, App, Context, SharedString, Window, div, prelude::*};

use super::controls::{self, group, row, segments, switch};
use super::fonts::font_line;
use crate::fonts::picked;
use crate::look::s;
use crate::settings::{Mode, UiSize, change, prefs};
use crate::text::t;

const MODES: [Mode; 2] = [Mode::Dark, Mode::Light];
const SIZES: [UiSize; 3] = [UiSize::Small, UiSize::Medium, UiSize::Huge];

struct Page;

pub fn page(_: &mut Window, cx: &mut App) -> AnyView {
    cx.new(|_| Page).into()
}

/// The names of its rows, for the search.
pub fn words(cx: &App) -> Vec<SharedString> {
    let own = prefs(cx);
    let mut words = vec![
        "settings.theme",
        "settings.uiSize",
        "settings.dyslexicFont",
        "settings.animations",
    ];
    if own.mode == Mode::Dark {
        words.push("settings.pureBlack");
    }
    if own.animations {
        words.push("settings.smoothTyping");
    }
    words.into_iter().map(t).collect()
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let own = prefs(cx).clone();
        let theme = segments(
            "theme",
            t("settings.theme"),
            vec![t("settings.theme_dark"), t("settings.theme_light")],
            MODES.iter().position(|mode| *mode == own.mode),
            |at, _, cx| change(cx, |prefs| prefs.mode = MODES[at]),
        );
        let black = switch(
            "pure-black",
            t("settings.pureBlack"),
            own.pure_black,
            |on, _, cx| change(cx, |prefs| prefs.pure_black = on),
        );
        let size = segments(
            "ui-size",
            t("settings.uiSize"),
            vec![
                t("settings.uiSize_small"),
                t("settings.uiSize_medium"),
                t("settings.uiSize_huge"),
            ],
            SIZES.iter().position(|size| *size == own.ui_size),
            |at, _, cx| change(cx, |prefs| prefs.ui_size = SIZES[at]),
        );
        let dyslexic = switch(
            "dyslexic-font",
            t("settings.dyslexicFont"),
            own.dyslexic_font,
            |on, _, cx| change(cx, |prefs| prefs.dyslexic_font = on),
        );
        let [_, _, font] = picked(&own);
        let animations = switch(
            "animations",
            t("settings.animations"),
            own.animations,
            |on, _, cx| change(cx, |prefs| prefs.animations = on),
        );
        let typing = switch(
            "smooth-typing",
            t("settings.smoothTyping"),
            own.smooth_typing,
            |on, _, cx| change(cx, |prefs| prefs.smooth_typing = on),
        );
        controls::page("appearance-page")
            .child(
                group()
                    .title(t("settings.group.colours"))
                    .child(row(t("settings.theme")).control(theme))
                    .when(own.mode == Mode::Dark, |this| {
                        this.child(row(t("settings.pureBlack")).control(black))
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(s(8.))
                    .child(
                        group()
                            .title(t("settings.group.text"))
                            .child(row(t("settings.uiSize")).control(size))
                            .child(row(t("settings.dyslexicFont")).control(dyslexic)),
                    )
                    .children(font.and_then(|font| font_line(font, cx))),
            )
            .child(
                group()
                    .title(t("settings.group.motion"))
                    .child(row(t("settings.animations")).control(animations))
                    .when(own.animations, |this| {
                        this.child(row(t("settings.smoothTyping")).control(typing))
                    }),
            )
    }
}
