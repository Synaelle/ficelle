// SPDX-License-Identifier: AGPL-3.0-or-later

//! The page Editor of the settings: how notes look, what typing does, and
//! how the list goes with them.

use app_spell::Opened;
use gpui_kit::{AnyView, App, Context, Entity, SharedString, Window, div, prelude::*};

use super::controls::{
    self, Outcome, choice_menu, group, outcome, press_row, row, segments, switch,
};
use super::fonts::font_line;
use super::recording::{Recorder, key_button};
use crate::fonts::picked;
use crate::keys;
use crate::look::{Skin, s};
use crate::note_view::tools;
use crate::session::Failure;
use crate::settings::{ARROWS, CodeFont, Font, LineSpacing, Prefs, change, prefs};
use crate::spelling;
use crate::text::{count, fill, t};

const FONTS: [Font; 2] = [Font::Default, Font::Ubuntu];
const CODE_FONTS: [CodeFont; 2] = [CodeFont::Default, CodeFont::JetbrainsMono];
/// The width of the menus of the fonts.
const FONT_WIDTH: f32 = 210.;
const SPACINGS: [LineSpacing; 3] = [
    LineSpacing::Compact,
    LineSpacing::Normal,
    LineSpacing::Relaxed,
];

/// The rows that are a switch, by the text that names them.
type Flag = (&'static str, fn(&Prefs) -> bool, fn(&mut Prefs, bool));

const LINES: [Flag; 2] = [
    (
        "settings.evenSpacing",
        |own| own.even_lines,
        |own, on| own.even_lines = on,
    ),
    (
        "settings.fullWidth",
        |own| own.full_width,
        |own, on| own.full_width = on,
    ),
];
const TYPING: [Flag; 3] = [
    (
        "settings.autoLists",
        |own| own.auto_lists,
        |own, on| own.auto_lists = on,
    ),
    (
        "settings.emojiShortcodes",
        |own| own.emoji_shortcodes,
        |own, on| own.emoji_shortcodes = on,
    ),
    (
        "settings.spellcheck",
        |own| own.spellcheck,
        |own, on| own.spellcheck = on,
    ),
];
const LIST: [Flag; 4] = [
    (
        "settings.openNoteFirst",
        |own| own.open_note_first,
        |own, on| own.open_note_first = on,
    ),
    (
        "settings.scopedSearch",
        |own| own.scoped_search,
        |own, on| own.scoped_search = on,
    ),
    (
        "settings.openLastNote",
        |own| own.open_last_note,
        |own, on| own.open_last_note = on,
    ),
    (
        "settings.nameFromAttachment",
        |own| own.name_from_attachment,
        |own, on| own.name_from_attachment = on,
    ),
];

struct Page {
    recorder: Entity<Recorder>,
    /// What the spell check found to work with, `None` while it is off or
    /// not read yet.
    spelling: Option<Opened>,
    /// It is on, or was as this was looked at last.
    spells: bool,
    /// The formatting buttons show under their row.
    tools: bool,
}

pub fn page(_: &mut Window, cx: &mut App) -> AnyView {
    cx.new(|cx| {
        let recorder = cx.new(|_| Recorder::default());
        cx.observe(&recorder, |_, _, cx| cx.notify()).detach();
        // it may be turned on here
        cx.observe_global::<Skin>(Page::look_up).detach();
        let mut page = Page {
            recorder,
            spelling: None,
            spells: false,
            tools: false,
        };
        page.look_up(cx);
        page
    })
    .into()
}

/// The names of its rows, for the search.
pub fn words(_: &App) -> Vec<SharedString> {
    let flags = LINES.iter().chain(&TYPING).chain(&LIST);
    [
        "settings.font",
        "settings.codeFont",
        "settings.lineSpacing",
        "settings.arrow",
        "settings.quickNote",
        "settings.toolbarButtons",
    ]
    .into_iter()
    .chain(flags.map(|(name, ..)| *name))
    .map(t)
    .collect()
}

fn flag((name, on, set): Flag, own: &Prefs) -> controls::Row {
    row(t(name)).control(switch(name, t(name), on(own), move |on, _, cx| {
        change(cx, |prefs| set(prefs, on));
    }))
}

/// What a note looks like.
fn lines(own: &Prefs, cx: &App) -> controls::Group {
    let font = choice_menu(
        "font",
        t("settings.font"),
        vec![t("settings.fontDefault"), "Ubuntu".into()],
        usize::from(own.font == Font::Ubuntu),
        FONT_WIDTH,
        cx,
        |at, _, cx| change(cx, |prefs| prefs.font = FONTS[at]),
    );
    let code = choice_menu(
        "code-font",
        t("settings.codeFont"),
        vec!["Ubuntu Mono".into(), "JetBrains Mono".into()],
        usize::from(own.code_font == CodeFont::JetbrainsMono),
        FONT_WIDTH,
        cx,
        |at, _, cx| change(cx, |prefs| prefs.code_font = CODE_FONTS[at]),
    );
    let spacing = segments(
        "line-spacing",
        t("settings.lineSpacing"),
        vec![
            t("settings.lineSpacing_compact"),
            t("settings.lineSpacing_normal"),
            t("settings.lineSpacing_relaxed"),
        ],
        SPACINGS.iter().position(|own_| *own_ == own.line_spacing),
        |at, _, cx| change(cx, |prefs| prefs.line_spacing = SPACINGS[at]),
    );
    group()
        .child(row(t("settings.font")).control(font))
        .child(row(t("settings.codeFont")).control(code))
        .child(row(t("settings.lineSpacing")).control(spacing))
        .children(LINES.map(|own_| flag(own_, own)))
}

/// What typing turns into something else.
fn typing(own: &Prefs, spelling: Option<&Opened>) -> controls::Group {
    let missing = spelling.map_or_default(|opened| opened.missing.join(", "));
    let arrow = segments(
        "arrow",
        t("settings.arrow"),
        ARROWS
            .iter()
            .map(|arrow| match *arrow {
                "" => t("settings.arrowOff"),
                arrow => arrow.into(),
            })
            .collect(),
        ARROWS.iter().position(|arrow| *arrow == own.arrow),
        |at, _, cx| change(cx, |prefs| ARROWS[at].clone_into(&mut prefs.arrow)),
    );
    group()
        .children(TYPING.map(|own_| {
            let row = flag(own_, own);
            if own_.0 == "settings.spellcheck" && !missing.is_empty() {
                let names = [("languages", missing.as_str())];
                row.warning(fill("settings.spellMissing", &names))
            } else {
                row
            }
        }))
        .child(row(t("settings.arrow")).control(arrow.signs()))
}

impl Page {
    /// Asks the spell check for its languages, once it is on.
    fn look_up(&mut self, cx: &mut Context<Self>) {
        let on = prefs(cx).spellcheck;
        if self.spells == on {
            return;
        }
        self.spells = on;
        self.spelling = None;
        let Some(opened) = spelling::opened(cx) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let opened = opened.await;
            let _ = this.update(cx, |this, cx| {
                this.spelling = this.spells.then_some(opened);
                cx.notify();
            });
        })
        .detach();
    }

    /// Why a language that has a dictionary is not checked.
    fn spelling_failed(&self) -> Option<Outcome> {
        let error = self.spelling.as_ref()?.errors.first()?;
        Outcome::failed(&Failure::new(error.kind(), error.to_string()), "SPELL")
    }

    fn quick_note(&self, own: &Prefs, cx: &App) -> controls::Row {
        let name = t("settings.quickNote");
        let on = own.quick_note_shortcut.is_some();
        let button = own.quick_note_shortcut.as_deref().map(|key| {
            key_button(
                &self.recorder,
                keys::QUICK_NOTE,
                &name,
                &keys::shown(key),
                true,
                cx,
                |key, _, cx| keys::choose_quick_note(Some(key), cx),
            )
        });
        let switch = switch("quick-note-on", name.clone(), on, |on, _, cx| {
            let key = on.then(|| keys::QUICK_NOTE_KEY.to_owned());
            keys::choose_quick_note(key, cx);
        });
        row(name).control(
            div()
                .flex()
                .items_center()
                .gap(s(12.))
                .children(button)
                .child(switch),
        )
    }

    /// A long list, seldom changed: folded under its row.
    fn toolbar(&self, own: &Prefs, cx: &Context<Self>) -> controls::Group {
        let hidden = own.hidden_tools.len();
        let state = if hidden == 0 {
            t("settings.toolbarAll")
        } else {
            count("settings.toolbarHidden", hidden, &[])
        };
        let tools = self.tools.then(|| {
            tools().map(|(tool, name)| {
                let shown = !own.hidden_tools.iter().any(|own| own == tool);
                row(t(name)).control(switch(
                    format!("tool-{tool}"),
                    t(name),
                    shown,
                    move |on, _, cx| {
                        change(cx, |prefs| {
                            prefs.hidden_tools.retain(|own| own != tool);
                            if !on {
                                prefs.hidden_tools.push(tool.to_owned());
                            }
                        });
                    },
                ))
            })
        });
        group()
            .child(
                press_row("toolbar-buttons", t("settings.toolbarButtons"))
                    .value(state)
                    .folds(self.tools)
                    .on_press(cx.listener(|this, _, _, cx| {
                        this.tools = !this.tools;
                        cx.notify();
                    })),
            )
            .children(tools.into_iter().flatten())
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let own = prefs(cx).clone();
        let [text, code, _] = picked(&own);
        let taken = keys::quick_note_taken(cx);
        let look = div().flex().flex_col().gap(s(8.)).child(lines(&own, cx));
        controls::page("editor-page")
            .child(
                look.children(
                    [text, code]
                        .into_iter()
                        .flatten()
                        .filter_map(|pack| font_line(pack, cx)),
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(s(8.))
                    .child(typing(&own, self.spelling.as_ref()))
                    .children(outcome(
                        "spelling-failed",
                        self.spelling_failed().as_ref(),
                        cx,
                    )),
            )
            .child(
                group()
                    .children(LIST.map(|own_| flag(own_, &own)))
                    .child(self.quick_note(&own, cx))
                    .when(taken, |this| this.note(t("settings.quickNoteTaken"))),
            )
            .child(self.toolbar(&own, cx))
    }
}
