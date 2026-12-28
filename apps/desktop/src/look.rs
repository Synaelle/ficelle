// SPDX-License-Identifier: AGPL-3.0-or-later

//! The app's colours and fonts, from the theme every interface shares.

use std::borrow::Cow;

use std::rc::Rc;

use app_editor::{Callouts, CodeColors, Look, Measure, ROOM};
use gpui_kit::base::{ReduceMotionPreference, set_reduce_motion_preference};
use gpui_kit::component::{Theme, ThemeConfig};
use gpui_kit::{App, Global, Hsla, Pixels, Rems, Rgba, SharedString, px, rems, rgb};
use serde::Deserialize;
use serde_json::json;

use crate::hub::{Hub, hub};
use crate::settings::{Mode, Prefs, prefs};
use crate::text::{speak, t};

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

/// The size of a note's words, before the size of the interface is counted.
const WORDS: f32 = 16.;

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
    accent_pressed: String,
    accent_on: String,
    danger: String,
    success: String,
    warning: String,
    info: String,
    important: String,
    selection: String,
}

/// What everything is drawn with.
#[derive(Clone)]
pub struct Skin {
    /// The note's own look.
    pub note: Look,
    /// The interface's font.
    pub font: SharedString,
    /// The font of code.
    pub code_font: SharedString,
    /// Behind the folders and the list.
    pub bg: Hsla,
    /// Behind the note, and what is over the window.
    pub surface: Hsla,
    /// Behind what is over the note, and what is under the pointer.
    pub raised: Hsla,
    /// The edges between the panes.
    pub border: Hsla,
    /// The edges of what can be pressed or typed in.
    pub edge: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub accent: Hsla,
    /// The accent as text.
    pub link: Hsla,
    pub accent_pressed: Hsla,
    pub on_accent: Hsla,
    /// A row under the pointer.
    pub hover: Hsla,
    /// The row chosen.
    pub selection: Hsla,
    /// What went wrong.
    pub danger: Hsla,
    pub warning: Hsla,
    /// Behind a window over the window.
    pub backdrop: Hsla,
    /// Things move as they open.
    pub lively: bool,
    /// The size of the interface.
    pub scale: f32,
}

impl Global for Skin {}

/// The skin as it is now.
pub fn skin(cx: &App) -> &Skin {
    cx.global::<Skin>()
}

/// A length in the design's own pixels, which grows with the size of the
/// interface.
pub fn s(length: f32) -> Rems {
    rems(length / 16.)
}

/// The same for what is measured in the window's pixels.
pub fn scaled(length: f32, cx: &App) -> Pixels {
    px(length * skin(cx).scale)
}

/// Loads the fonts. Before anything else: the ready-made controls look for
/// one as they start, and GPUI ends the app on a system with none it knows.
pub fn add_fonts(cx: &App) {
    let fonts = FONTS.iter().map(|font| Cow::Borrowed(*font)).collect();
    if let Err(err) = cx.text_system().add_fonts(fonts) {
        eprintln!("the app's fonts did not load: {err:#}");
    }
}

/// Dresses everything as the settings say, now and after each change of
/// them.
pub fn apply(cx: &mut App) {
    let prefs = prefs(cx).clone();
    // off in the app or in the system, the ready-made controls keep still too
    let motion = if prefs.animations {
        ReduceMotionPreference::System
    } else {
        ReduceMotionPreference::Reduce
    };
    set_reduce_motion_preference(motion, cx);
    let still = cx.reduce_motion();
    let theme = theme();
    let palette = match prefs.mode {
        Mode::Light => &theme.colors.light,
        Mode::Dark => &theme.colors.dark,
    };
    let config = config(palette, &theme.fonts, &prefs);
    Theme::update(cx, |kit| kit.apply_config(&Rc::new(config)));
    cx.set_global(dressed(palette, &theme.fonts, &prefs, still));
    cx.refresh_windows();
}

/// The settings changed from `before`: everything that shows them follows.
/// The views of a note do by themselves, as they watch the skin.
pub fn follow(before: &Prefs, cx: &mut App) {
    let now = prefs(cx).clone();
    if now.language != before.language {
        speak(now.language.as_deref());
    }
    if now.shortcuts != before.shortcuts {
        crate::keys::change(&before.shortcuts, cx);
    }
    if now.auto_lock_minutes != before.auto_lock_minutes {
        hub(cx).update(cx, Hub::lock_later);
    }
    apply(cx);
}

/// The colours of the ready-made controls.
fn config(palette: &Palette, fonts: &Fonts, prefs: &Prefs) -> ThemeConfig {
    let light = prefs.mode == Mode::Light;
    let Palette {
        bg,
        surface,
        surface2,
        border,
        border_strong,
        text,
        text_muted,
        accent,
        accent_text,
        accent_pressed,
        accent_on,
        danger,
        success,
        warning,
        info,
        ..
    } = palette;
    let see_through = |color: &str, part: u8| format!("{color}{part:02X}");
    let hover = see_through(text, 15);
    let chosen = see_through(accent, if light { 38 } else { 56 });
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a corner of a few pixels"
    )]
    let corner = |size: f32| (size * prefs.ui_size.scale()).round() as usize;
    let colors = json!({
        "background": surface,
        "foreground": text,
        "border": border,
        "input.border": border_strong,
        "ring": accent,
        "caret": text,
        "selection.background": chosen,
        "accent.background": hover,
        "accent.foreground": text,
        "muted.background": surface2,
        "muted.foreground": text_muted,
        "popover.background": surface,
        "popover.foreground": text,
        "primary.background": accent,
        "primary.foreground": accent_on,
        "primary.hover.background": accent_pressed,
        "primary.active.background": accent_pressed,
        "secondary.background": surface,
        "secondary.foreground": text,
        "secondary.hover.background": surface2,
        "secondary.active.background": surface2,
        "link": accent_text,
        "danger.background": danger,
        "danger.foreground": bg,
        "success.background": success,
        "warning.background": warning,
        "info.background": info,
        "list.background": bg,
        "list.hover.background": hover,
        "list.active.background": chosen,
        "drag.border": accent,
        "drop_target.background": see_through(accent, 38),
        "scrollbar.background": "#00000000",
        "scrollbar.thumb.background": border_strong,
        "scrollbar.thumb.hover.background": text_muted,
        "overlay": "#00000080",
    });
    let config = json!({
        "name": "darkroom",
        "mode": if light { "light" } else { "dark" },
        "font.size": WORDS * prefs.ui_size.scale(),
        "font.family": fonts.ui,
        "mono_font.family": fonts.mono,
        "radius": corner(4.),
        "radius.lg": corner(8.),
        "colors": colors,
    });
    serde_json::from_value(config).expect("a test reads both modes")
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

fn dressed(palette: &Palette, fonts: &Fonts, prefs: &Prefs, still: bool) -> Skin {
    let light = prefs.mode == Mode::Light;
    let bg = if prefs.pure_black && !light {
        color("#000000")
    } else {
        color(&palette.bg)
    };
    // pure black means the note too
    let page = if prefs.pure_black && !light {
        bg
    } else {
        color(&palette.surface)
    };
    let accent = color(&palette.accent);
    let text = color(&palette.text);
    let muted = color(&palette.text_muted);
    let link = color(&palette.accent_text);
    let (danger, success) = (color(&palette.danger), color(&palette.success));
    let warning = color(&palette.warning);
    let scale = prefs.ui_size.scale();
    let measure = if prefs.full_width {
        Measure {
            least: px(f32::MAX),
            most: px(f32::MAX),
            part: 1.,
        }
    } else {
        // some 90 letters on a laptop: longer, the eye loses the next line.
        // A wide window lends them more, not a page of empty margins
        Measure {
            least: px(656. * scale),
            most: px(1100. * scale),
            part: 0.75,
        }
    };
    let note = Look {
        font: fonts.editor.clone().into(),
        code_font: fonts.mono.clone().into(),
        ui_font: fonts.ui.clone().into(),
        size: px(WORDS * scale),
        leading: prefs.line_spacing.leading(),
        measure,
        placeholder: t("note.bodyPlaceholder"),
        text,
        muted,
        accent,
        on_accent: color(&palette.accent_on),
        link,
        selection: accent.opacity(if light { 0.15 } else { 0.22 }),
        code: color(&palette.surface2),
        block: bg,
        border: color(&palette.border),
        line: color(&palette.border_strong),
        page,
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
    };
    Skin {
        note,
        font: fonts.ui.clone().into(),
        code_font: fonts.mono.clone().into(),
        bg,
        surface: page,
        raised: color(&palette.surface2),
        border: color(&palette.border),
        edge: color(&palette.border_strong),
        text,
        muted,
        accent,
        link,
        accent_pressed: color(&palette.accent_pressed),
        on_accent: color(&palette.accent_on),
        hover: text.opacity(0.06),
        selection: color(&palette.selection),
        danger,
        warning,
        backdrop: gpui_kit::black().opacity(0.5),
        lively: prefs.animations && !still,
        scale,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_modes_dress_the_controls() {
        let theme = theme();
        for (mode, palette) in [
            (Mode::Dark, &theme.colors.dark),
            (Mode::Light, &theme.colors.light),
        ] {
            let prefs = Prefs {
                mode,
                ..Prefs::default()
            };
            let config = config(palette, &theme.fonts, &prefs);
            assert_eq!(config.mode.is_dark(), mode == Mode::Dark);
            assert_eq!(config.colors.primary.as_deref(), Some(&*palette.accent));
            assert_eq!(config.font_size, Some(17.6));
        }
    }
}
