// SPDX-License-Identifier: AGPL-3.0-or-later

//! The app's colours and fonts, from the theme every interface shares.

use std::borrow::Cow;

use app_editor::Look;
use gpui_kit::component::Theme;
use gpui_kit::{App, Hsla, px, rgb};
use serde::Deserialize;

const THEME: &str = include_str!("../../../packages/ui/themes/darkroom.json");

/// Every font the window draws with, so that it looks the same with none of
/// them installed.
const FONTS: [&[u8]; 11] = [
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
}

/// What the window around the note is drawn with.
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
pub fn dress_controls(cx: &mut App) {
    let fonts = theme().fonts;
    let kit = Theme::global_mut(cx);
    kit.font_family = fonts.ui.into();
    kit.mono_font_family = fonts.mono.into();
}

/// `#RRGGBB`, as the theme writes colours.
fn color(hex: &str) -> Hsla {
    rgb(u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or_default()).into()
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
    Skin {
        note: Look {
            font: theme.fonts.editor.into(),
            code_font: theme.fonts.mono.into(),
            size: px(16. * MEDIUM),
            leading: 1.5,
            measure: px(720. * MEDIUM),
            placeholder: "Start writing…".into(),
            text: color(&palette.text),
            muted: color(&palette.text_muted),
            accent,
            on_accent: color(&palette.accent_on),
            link: color(&palette.accent_text),
            selection: accent.opacity(if light { 0.15 } else { 0.22 }),
            code: color(&palette.surface2),
            block: color(&palette.bg),
            border: color(&palette.border),
            line: color(&palette.border_strong),
        },
        font: theme.fonts.ui,
        surface: color(&palette.surface),
        raised: color(&palette.surface2),
        border: color(&palette.border_strong),
        danger: color(&palette.danger),
    }
}
