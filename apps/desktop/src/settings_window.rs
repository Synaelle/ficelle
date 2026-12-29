// SPDX-License-Identifier: AGPL-3.0-or-later

//! The settings: a window over the main one, its sections on the left and
//! the page of one of them on the right. A narrow window shows one or the
//! other.

mod about;
mod appearance;
#[allow(dead_code, reason = "some are for pages that come next")]
pub mod controls;
mod data;
mod editor;
mod fonts;
mod language;
mod recording;
mod security;
mod shortcuts;
mod sync;
mod updates;

use gpui_kit::component::WindowExt;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::{
    AnyView, App, Context, Entity, FontWeight, Global, Pixels, Role, ScrollHandle, SharedString,
    TestSupportExt as _, WeakEntity, Window, WindowId, div, prelude::*, px,
};

use crate::dialogs::dressed;
use crate::icons::{Icon, icon};
use crate::look::{Skin, s, scaled, skin};
use crate::menus;
use crate::motion;
use crate::settings::{self, prefs};
use crate::text::t;
use crate::ui::{icon_button, ringed, search_field};

/// Its size, before the size of the interface is counted.
const WIDE: f32 = 820.;
const HIGH: f32 = 620.;
/// What it keeps clear around it.
const AROUND: f32 = 16.;
/// A window narrower than this has no room for the sections beside a page.
const NARROW: f32 = 640.;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Appearance,
    Editor,
    Language,
    Shortcuts,
    Security,
    Sync,
    Data,
    Updates,
    About,
}

impl Section {
    const ALL: [Self; 9] = [
        Self::Appearance,
        Self::Editor,
        Self::Language,
        Self::Shortcuts,
        Self::Security,
        Self::Sync,
        Self::Data,
        Self::Updates,
        Self::About,
    ];

    /// Its name in the settings file and in the texts.
    fn id(self) -> &'static str {
        match self {
            Self::Appearance => "appearance",
            Self::Editor => "editor",
            Self::Language => "language",
            Self::Shortcuts => "shortcuts",
            Self::Security => "security",
            Self::Sync => "sync",
            Self::Data => "data",
            Self::Updates => "updates",
            Self::About => "about",
        }
    }

    fn named(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|section| section.id() == id)
    }

    fn name(self) -> SharedString {
        t(&format!("settings.{}", self.id()))
    }

    fn icon(self) -> Icon {
        match self {
            Self::Appearance => Icon::Palette,
            Self::Editor => Icon::Type,
            Self::Language => Icon::Languages,
            Self::Shortcuts => Icon::Keyboard,
            Self::Security => Icon::Lock,
            Self::Sync => Icon::Synced,
            Self::Data => Icon::Database,
            Self::Updates => Icon::Export,
            Self::About => Icon::Info,
        }
    }

    /// Whether this build has it.
    fn here(self) -> bool {
        self != Self::Updates || updates::here()
    }

    fn page(self, window: &mut Window, cx: &mut App) -> AnyView {
        match self {
            Self::Appearance => appearance::page(window, cx),
            Self::Editor => editor::page(window, cx),
            Self::Language => language::page(window, cx),
            Self::Shortcuts => shortcuts::page(window, cx),
            Self::Security => security::page(window, cx),
            Self::Sync => sync::page(window, cx),
            Self::Data => data::page(window, cx),
            Self::Updates => updates::page(window, cx),
            Self::About => about::page(window, cx),
        }
    }

    /// The names of the rows on its page.
    fn words(self, cx: &App) -> Vec<SharedString> {
        match self {
            Self::Appearance => appearance::words(cx),
            Self::Editor => editor::words(cx),
            Self::Language => language::words(cx),
            Self::Shortcuts => shortcuts::words(cx),
            Self::Security => security::words(cx),
            Self::Sync => sync::words(cx),
            Self::Data => data::words(cx),
            Self::Updates => updates::words(cx),
            Self::About => about::words(cx),
        }
    }

    /// Whether a search for `words`, in lower case, finds it.
    fn matches(self, words: &str, cx: &App) -> bool {
        let key = format!("settings.{}Keywords", self.id());
        let hidden = t(&key);
        let holds = |text: &str| text.to_lowercase().contains(words);
        holds(&self.name())
            || hidden != key && holds(&hidden)
            || self.words(cx).iter().any(|word| holds(word))
    }
}

/// The settings that are open, of any window.
#[derive(Default)]
struct Open {
    shown: Vec<(WindowId, WeakEntity<SettingsWindow>)>,
}

impl Global for Open {}

fn shown(window: &Window, cx: &mut App) -> Option<Entity<SettingsWindow>> {
    let id = window.window_handle().window_id();
    let open = cx.default_global::<Open>();
    open.shown.retain(|(_, shown)| shown.upgrade().is_some());
    let own = open.shown.iter().rfind(|(own, _)| *own == id);
    let shown = own.and_then(|(_, shown)| shown.upgrade())?;
    // one on its way out is still drawn
    (!shown.read(cx).closed).then_some(shown)
}

/// Opens the settings on `section`, or where they were left. When they are
/// open they turn to it.
pub fn open(section: Option<Section>, window: &mut Window, cx: &mut App) {
    if let Some(open) = shown(window, cx) {
        if let Some(section) = section {
            open.update(cx, |this, cx| {
                this.inside = true;
                this.turn(section, window, cx);
            });
        }
        return;
    }
    menus::close(window, cx);
    let view = cx.new(|cx| SettingsWindow::new(section, window, cx));
    let id = window.window_handle().window_id();
    let own = (id, view.downgrade());
    cx.default_global::<Open>().shown.push(own);
    window.open_dialog(cx, move |dialog, window, cx| {
        let (held, closed) = (view.clone(), view.clone());
        let high = height(window, cx);
        dressed(dialog, WIDE, cx)
            .p(px(0.))
            .h(high)
            .close_button(false)
            .centered()
            // Enter in the search opens what it found
            .on_ok(|_, _, _| false)
            .on_cancel(move |_, _, cx| held.read(cx).held.is_none())
            .on_close(move |_, _, cx| closed.update(cx, |this, _| this.closed = true))
            .child(view.clone())
    });
}

/// Closes the settings of `window`, whatever is on their page.
pub fn close(window: &mut Window, cx: &mut App) {
    if let Some(open) = shown(window, cx) {
        open.update(cx, |this, _| this.closed = true);
        window.close_dialog(cx);
    }
}

/// Why the settings stay open on their page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    /// Something is being done, and what comes of it shows there.
    Works,
    /// Something shows that is lost with the page. The ways out say so.
    Shows,
}

/// Keeps the settings of `window` open on their page, or with `None` lets go
/// of them.
pub fn hold(held: Option<Held>, window: &Window, cx: &mut App) {
    if let Some(open) = shown(window, cx) {
        open.update(cx, |this, cx| {
            this.held = held;
            cx.notify();
        });
    }
}

/// Shows the end of the page of `window`, where something just opened.
pub fn to_end(window: &Window, cx: &mut App) {
    if let Some(open) = shown(window, cx) {
        open.read(cx).scroll.scroll_to_bottom();
    }
}

fn height(window: &Window, cx: &App) -> Pixels {
    let room = window.viewport_size().height - px(2. * AROUND);
    scaled(HIGH, cx).min(room)
}

struct SettingsWindow {
    section: Section,
    page: AnyView,
    /// A narrow window shows the page, not the sections.
    inside: bool,
    search: Entity<InputState>,
    scroll: ScrollHandle,
    held: Option<Held>,
    closed: bool,
}

impl SettingsWindow {
    fn new(asked: Option<Section>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let left = Section::named(&prefs(cx).settings_page).filter(|section| section.here());
        let section = asked.or(left).unwrap_or(Section::Appearance);
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(t("settings.search")));
        cx.subscribe_in(&search, window, |this, _, event, window, cx| match event {
            InputEvent::Change => this.found(false, window, cx),
            InputEvent::PressEnter { .. } => this.found(true, window, cx),
            _ => {}
        })
        .detach();
        // another language, maybe
        cx.observe_global_in::<Skin>(window, |this, window, cx| {
            this.search.update(cx, |field, cx| {
                field.set_placeholder(t("settings.search"), window, cx);
            });
        })
        .detach();
        Self {
            section,
            page: section.page(window, cx),
            inside: asked.is_some(),
            search,
            scroll: ScrollHandle::new(),
            held: None,
            closed: false,
        }
    }

    /// The sections the search leaves.
    fn listed(&self, cx: &App) -> Vec<Section> {
        let words = self.search.read(cx).value().trim().to_lowercase();
        Section::ALL
            .into_iter()
            .filter(|section| section.here())
            .filter(|section| words.is_empty() || section.matches(&words, cx))
            .collect()
    }

    /// A search shows its first match, not the page that was open before it.
    /// In a narrow window it does once Enter is pressed.
    fn found(&mut self, entered: bool, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        if self.search.read(cx).value().trim().is_empty() {
            return;
        }
        if let Some(first) = self.listed(cx).first().copied() {
            self.go(first, window, cx);
            self.inside |= entered;
        }
    }

    fn go(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        if self.held.is_some() || section == self.section {
            return;
        }
        self.turn(section, window, cx);
        settings::change(cx, |prefs| {
            section.id().clone_into(&mut prefs.settings_page);
        });
    }

    fn turn(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        if self.held.is_some() || section == self.section {
            return;
        }
        self.section = section;
        self.page = section.page(window, cx);
        self.scroll = ScrollHandle::new();
        cx.notify();
    }

    fn sections(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = skin(cx).clone();
        let narrow = is_narrow(window, cx);
        let listed = self.listed(cx);
        let none = listed.is_empty();
        let rows: Vec<_> = listed
            .into_iter()
            .map(|section| {
                let active = !narrow && section == self.section;
                let row = div()
                    .id(section.id())
                    .test_support()
                    .role(Role::Tab)
                    .aria_label(section.name())
                    .aria_selected(active)
                    .tab_index(0)
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(s(8.))
                    .h(s(if narrow { 44. } else { 32. }))
                    .px(s(8.))
                    .rounded(s(4.))
                    .border_1()
                    .border_color(gpui_kit::transparent_black())
                    .cursor_pointer();
                ringed(row, cx)
                    .map(|this| {
                        if active {
                            this.bg(look.selection)
                        } else {
                            this.hover(|this| this.bg(look.hover))
                        }
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.go(section, window, cx);
                        this.inside = true;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(s(22.))
                            .text_color(if active { look.link } else { look.text })
                            .child(icon(section.icon(), s(16.))),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(section.name()))
                    .when(narrow, |this| {
                        this.child(
                            div()
                                .text_color(look.muted)
                                .child(icon(Icon::Right, s(16.))),
                        )
                    })
            })
            .collect();
        div()
            .id("settings-sections")
            .test_support()
            .role(Role::TabList)
            .aria_label(t("settings.title"))
            .flex()
            .flex_col()
            .gap(px(2.))
            .p(s(12.))
            .when(self.held == Some(Held::Shows), |this| this.opacity(0.5))
            .child(
                search_field(
                    "clear-settings-search",
                    &self.search,
                    t("settings.search"),
                    t("list.clearSearch"),
                    window,
                    cx,
                )
                .mb(s(8.)),
            )
            .children(rows)
            .when(none, |this| {
                this.child(controls::muted(t("list.noResults"), cx).px(s(8.)).py(s(4.)))
            })
    }

    /// The name of what is shown, the way back and the way out, over the page.
    fn header(
        &self,
        name: SharedString,
        back: bool,
        inset: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(s(8.))
            .py(s(12.))
            .pl(s(if back { 12. } else { inset }))
            .pr(s(16.))
            .when(back && self.held != Some(Held::Shows), |this| {
                this.child(
                    icon_button("settings-back", Icon::Back, t("common.back")).on_press(
                        cx.listener(|this, _, _, cx| {
                            this.inside = this.held.is_some();
                            cx.notify();
                        }),
                    ),
                )
            })
            .child(
                div()
                    .id("settings-name")
                    .test_support()
                    .role(Role::Heading)
                    .aria_label(name.clone())
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .line_height(s(32.))
                    .text_size(s(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name),
            )
            .when(self.held != Some(Held::Shows), |this| {
                this.child(
                    icon_button("close-settings", Icon::Close, t("common.close")).on_press(
                        cx.listener(|this, _, window, cx| {
                            if this.held.is_none() {
                                this.closed = true;
                                window.close_dialog(cx);
                            }
                        }),
                    ),
                )
            })
    }

    fn body(&self, inset: f32, cx: &App) -> impl IntoElement + use<> {
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .id("settings-page")
                    .test_support()
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(motion::arrives(
                        div().px(s(inset)).pb(s(24.)).child(self.page.clone()),
                        self.section.name(),
                        motion::PAGE,
                        cx,
                    )),
            )
            .vertical_scrollbar(&self.scroll)
    }
}

fn is_narrow(window: &Window, cx: &App) -> bool {
    f32::from(window.viewport_size().width) / skin(cx).scale <= NARROW
}

impl Render for SettingsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = skin(cx).clone();
        // the edge of the window is around it
        let high = height(window, cx) - px(2.);
        let base = div()
            .id("settings")
            .test_support()
            .role(Role::Group)
            .aria_label(t("settings.title"))
            .h(high)
            .w_full()
            .flex()
            .text_color(look.text)
            .font_family(look.font.clone())
            .text_size(s(14.));
        if is_narrow(window, cx) {
            let column = div().size_full().flex().flex_col();
            return base.child(if self.inside {
                column
                    .child(self.header(self.section.name(), true, 16., cx))
                    .child(self.body(16., cx))
            } else {
                column
                    .child(self.header(t("settings.title"), false, 16., cx))
                    .child(
                        div()
                            .id("settings-list")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .child(self.sections(window, cx)),
                    )
            });
        }
        base.child(
            div()
                .flex_none()
                .w(s(200.))
                .h_full()
                .bg(look.bg)
                .rounded_l(s(7.))
                .border_r_1()
                .border_color(look.border)
                .child(self.sections(window, cx)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .child(self.header(self.section.name(), false, 24., cx))
                .child(self.body(24., cx)),
        )
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;

    use super::*;
    use crate::hub;

    fn ready(cx: &mut TestAppContext) {
        cx.update(|cx| {
            settings::init(None, cx);
            hub::init(None, cx);
        });
    }

    #[gpui_kit::test]
    fn every_section_and_row_has_a_name(cx: &mut TestAppContext) {
        ready(cx);
        cx.update(|cx| {
            for section in Section::ALL {
                let words = section.words(cx);
                for name in words.iter().chain([&section.name()]) {
                    assert!(!name.contains('.') && !name.is_empty(), "{name}");
                }
                let named = Section::named(section.id());
                assert_eq!(named, Some(section));
            }
        });
    }

    #[gpui_kit::test]
    fn a_search_finds_sections_by_their_rows_that_show(cx: &mut TestAppContext) {
        ready(cx);
        cx.update(|cx| {
            let found = |words: &str, cx: &App| -> Vec<_> {
                let all = Section::ALL.into_iter();
                all.filter(|section| section.matches(words, cx)).collect()
            };
            assert_eq!(found("code font", cx), [Section::Editor]);
            assert_eq!(found("strikethrough", cx), [Section::Shortcuts]);
            // a hidden word of the section
            assert!(found("oled", cx).contains(&Section::Appearance));
            // notes that are not encrypted have no time to lock after
            assert!(found("lock after", cx).is_empty());
            assert!(found("zzz", cx).is_empty());
        });
    }

    #[gpui_kit::test]
    fn two_actions_with_one_key_are_told(cx: &mut TestAppContext) {
        ready(cx);
        cx.update(|cx| {
            assert_eq!(crate::keys::same_as("newNote", cx), None);
            settings::change(cx, |prefs| {
                prefs.shortcuts.insert("newNote".into(), "Mod+F".into());
            });
            assert_eq!(crate::keys::same_as("newNote", cx), Some("findInNote"));
            assert_eq!(crate::keys::same_as("findInNote", cx), Some("newNote"));
            settings::change(cx, |prefs| {
                prefs.quick_note_shortcut = Some("Mod+Shift+P".into());
            });
            assert_eq!(
                crate::keys::same_as("pin", cx),
                Some(crate::keys::QUICK_NOTE)
            );
        });
    }
}
