// SPDX-License-Identifier: AGPL-3.0-or-later

//! The app's colours and fonts, from the theme every interface shares.

use std::borrow::Cow;

use app_editor::{Callouts, CodeColors, Look, ROOM};
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{App, Hsla, Rgba, px, rgb};
use serde::Deserialize;

const THEME: &str = include_str!("../../../packages/ui/themes/darkroom.json");

/// Every font the window draws with, so that it looks the same with none of
/// them installed.
const FONTS: [&[u8]; 12] = [
    ROOM,
    include_bytes!("../fonts/AtkinsonHyperlegibleNext-Regular.ttf"),
    include_bytes!("../fonts/AtkinsonHyperlegibleNext-Italic.ttf"),
    include_bytes!("../fonts/AtkinsonHyperlegibleNext-Bold.ttf"),
    include_bytes!("../fonts/AtkinsonHyperlegibleNext-BoldItalic.ttf"),
    include_bytes!("../fonts/HankenGrotesk-Regular.ttf"),
    include_bytes!("../fonts/HankenGrotesk-SemiBold.ttf"),
    include_bytes!("../fonts/UbuntuMono-Regular.ttf"),
    include_bytes!("../fonts/UbuntuMono-Italic.ttf"),
    include_bytes!("../fonts/UbuntuMono-Bold.ttf"),
    include_bytes!("../fonts/UbuntuMono-BoldItalic.ttf"),
    // Hanken Grotesk's basic letters under the name Adwaita Sans, one of the
    // few GPUI falls back on: it ends the app on a system with none of them, a
    // bare Arch for one
    include_bytes!("../fonts/Fallback.ttf"),
];

/// The app's size of text at Medium, to the design's own.
const MEDIUM: f32 = 1.1;

#[derive(Deserialize)]
struct Shared {
    fonts: Fonts,
    colors: Colors,
}

#[derive(Deserialize)]
struct Fonts {
    ui: String,
    editor: String,
    mono: String,
}

#[derive(Deserialize)]
struct Colors {
    dark: Palette,
    light: Palette,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Palette {
    bg: String,
    surface: String,
    surface2: String,
    border: String,
    border_strong: String,
    text: String,
    text_muted: String,
    accent: String,
    accent_text: String,
    accent_on: String,
    danger: String,
    success: String,
    warning: String,
    info: String,
    important: String,
}

/// What the window around the note is drawn with.
#[derive(Clone)]
pub struct Skin {
    /// The note's own look.
    pub note: Look,
    /// The interface's font.
    pub font: String,
    /// Behind the note.
    pub surface: Hsla,
    /// Behind what is over the note.
    pub raised: Hsla,
    /// The edges.
    pub border: Hsla,
    /// What went wrong.
    pub danger: Hsla,
}

/// Loads the fonts. Before anything else: the ready-made controls look for
/// one as they start, and GPUI ends the app on a system with none it knows.
pub fn add_fonts(cx: &App) {
    let fonts = FONTS.iter().map(|font| Cow::Borrowed(*font)).collect();
    if let Err(err) = cx.text_system().add_fonts(fonts) {
        eprintln!("the app's fonts did not load: {err:#}");
    }
}

/// Gives the app's fonts to the ready-made controls.
pub fn dress_controls(light: bool, cx: &mut App) {
    let mode = if light {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    };
    Theme::change(mode, None, cx);
    let fonts = theme().fonts;
    let kit = Theme::global_mut(cx);
    kit.font_family = fonts.ui.into();
    kit.mono_font_family = fonts.mono.into();
}

/// `#RRGGBB`, as the theme writes colours.
fn color(hex: &str) -> Hsla {
    rgb(u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or_default()).into()
}

/// `part` of `a` and the rest of `b`.
fn mixed(a: Hsla, b: Hsla, part: f32) -> Hsla {
    let (a, b) = (Rgba::from(a), Rgba::from(b));
    let mix = |a: f32, b: f32| a * part + b * (1. - part);
    Rgba {
        r: mix(a.r, b.r),
        g: mix(a.g, b.g),
        b: mix(a.b, b.b),
        a: 1.,
    }
    .into()
}

fn theme() -> Shared {
    serde_json::from_str(THEME).expect("the theme is checked by its own tests")
}

/// The theme in dark or light.
pub fn skin(light: bool) -> Skin {
    let theme = theme();
    let palette = if light {
        theme.colors.light
    } else {
        theme.colors.dark
    };
    let accent = color(&palette.accent);
    let text = color(&palette.text);
    let muted = color(&palette.text_muted);
    let link = color(&palette.accent_text);
    let (danger, success) = (color(&palette.danger), color(&palette.success));
    let warning = color(&palette.warning);
    Skin {
        note: Look {
            font: theme.fonts.editor.into(),
            code_font: theme.fonts.mono.into(),
            ui_font: theme.fonts.ui.clone().into(),
            size: px(16. * MEDIUM),
            leading: 1.5,
            measure: px(720. * MEDIUM),
            placeholder: "Start writing…".into(),
            text,
            muted,
            accent,
            on_accent: color(&palette.accent_on),
            link,
            selection: accent.opacity(if light { 0.15 } else { 0.22 }),
            code: color(&palette.surface2),
            block: color(&palette.bg),
            border: color(&palette.border),
            line: color(&palette.border_strong),
            page: color(&palette.surface),
            found: warning.opacity(0.3),
            callouts: Callouts {
                note: color(&palette.info),
                tip: success,
                important: color(&palette.important),
                warning,
                danger,
            },
            code_colors: CodeColors {
                keyword: link,
                text: success,
                number: warning,
                comment: muted,
                title: mixed(link, text, 0.55),
                deletion: danger,
            },
        },
        font: theme.fonts.ui,
        surface: color(&palette.surface),
        raised: color(&palette.surface2),
        border: color(&palette.border_strong),
        danger,
    }
}
