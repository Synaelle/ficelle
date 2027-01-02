// SPDX-License-Identifier: AGPL-3.0-or-later

//! The buttons and fields that the whole app shares.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::base::{A11yDisabledExt as _, ObservedElement};
use gpui_kit::component::ElementExt;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::{
    App, Bounds, ClickEvent, Div, ElementId, Entity, FocusHandle, Focusable, FontWeight,
    IntoElement, MouseButton, Pixels, RenderOnce, Role, SharedString, Stateful,
    TestSupportExt as _, Toggled, Window, div, prelude::*, px,
};

use crate::icons::{Icon, icon};
use crate::look::{s, skin};
use crate::motion;

/// An element with a name of its own, which a test build can find.
pub type Seen = ObservedElement<Stateful<Div>>;

type Press = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
type Unfold = Rc<dyn Fn(Bounds<Pixels>, &mut Window, &mut App)>;

/// An element that tells where it is, once it is drawn.
pub fn placed(element: Seen) -> (Rc<Cell<Bounds<Pixels>>>, Seen) {
    let place = Rc::new(Cell::new(Bounds::default()));
    let own = place.clone();
    let element = element.on_prepaint(move |bounds, _, _| own.set(bounds));
    (place, element)
}

/// What can be pressed says so with an edge when the keys are on it.
pub fn ringed(element: Seen, cx: &App) -> Seen {
    let accent = skin(cx).accent;
    element.focus_visible(|this| this.border_color(accent))
}

/// A square button with only an icon. Its name is said by a screen reader
/// and under the pointer.
#[derive(IntoElement)]
pub struct IconButton {
    id: ElementId,
    icon: Icon,
    name: SharedString,
    /// The key that does the same, said with the name.
    key: Option<SharedString>,
    side: f32,
    size: f32,
    lit: Option<bool>,
    open: Option<bool>,
    accent: bool,
    disabled: bool,
    keeps_focus: bool,
    folds: bool,
    plain: bool,
    press: Option<Press>,
    unfold: Option<Unfold>,
}

pub fn icon_button(
    id: impl Into<ElementId>,
    icon: Icon,
    name: impl Into<SharedString>,
) -> IconButton {
    IconButton {
        id: id.into(),
        icon,
        name: name.into(),
        key: None,
        side: 32.,
        size: 18.,
        lit: None,
        open: None,
        accent: false,
        disabled: false,
        keeps_focus: false,
        folds: false,
        plain: false,
        press: None,
        unfold: None,
    }
}

impl IconButton {
    /// For a row of text: `side` is the button's, `drawn` the icon's.
    pub fn small(mut self, side: f32, drawn: f32) -> Self {
        (self.side, self.size) = (side, drawn);
        self
    }

    pub fn key(mut self, key: SharedString) -> Self {
        self.key = Some(key).filter(|key| !key.is_empty());
        self
    }

    /// One that is on or off.
    pub fn lit(mut self, on: bool) -> Self {
        self.lit = Some(on);
        self
    }

    /// One that opens something, and whether it is open.
    pub fn open(mut self, open: bool) -> Self {
        self.open = Some(open);
        self
    }

    pub fn accent(mut self) -> Self {
        self.accent = true;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Its arrow, which points right, turns down as it opens.
    pub fn folds(mut self) -> Self {
        self.folds = true;
        self
    }

    /// With no look of its own while it is open.
    pub fn plain(mut self) -> Self {
        self.plain = true;
        self
    }

    /// Opens something under the button.
    pub fn on_unfold(
        mut self,
        unfold: impl Fn(Bounds<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.unfold = Some(Rc::new(unfold));
        self
    }

    /// A press leaves the caret in the text.
    pub fn keeps_focus(mut self) -> Self {
        self.keeps_focus = true;
        self
    }

    pub fn on_press(
        mut self,
        press: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.press = Some(Rc::new(press));
        self
    }
}

impl RenderOnce for IconButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id.clone();
        let look = skin(cx);
        let (raised, text, lively) = (look.raised, look.text, look.lively);
        let color = if self.lit == Some(true) || self.accent {
            look.link
        } else {
            look.muted
        };
        let said = match &self.key {
            Some(key) => format!("{} ({key})", self.name).into(),
            None => self.name.clone(),
        };
        let keeps_focus = self.keeps_focus;
        let button = div()
            .id(self.id)
            .test_support()
            .role(Role::Button)
            .aria_label(self.name)
            .when_some(self.lit, |this, on| {
                this.aria_toggled(if on { Toggled::True } else { Toggled::False })
            })
            .when_some(
                self.open,
                gpui_kit::StatefulInteractiveElement::aria_expanded,
            )
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(s(self.side))
            .rounded(s(4.))
            .border_1()
            .border_color(gpui_kit::transparent_black())
            .text_color(color)
            .child({
                let own = icon(self.icon, s(self.size));
                if self.folds {
                    own.turned("arrow", self.open == Some(true))
                } else {
                    own
                }
            })
            .tooltip(move |window, cx| Tooltip::new(said.clone()).build(window, cx));
        if self.disabled {
            return button.opacity(0.5).a11y_disabled(true);
        }
        let lit = self.lit == Some(true) || self.accent;
        let open = self.open == Some(true);
        let (place, button) = placed(button);
        let button = ringed(button, cx)
            .tab_index(0)
            .cursor_pointer()
            .when(open && !self.plain, |this| this.bg(raised).text_color(text))
            .map(|this| {
                if lively {
                    let (touch, watched) = motion::touch(&id, window, cx);
                    let open = open && !self.plain;
                    let this = watched(this).opacity(1. - 0.3 * touch.held);
                    let to = if lit { color } else { text };
                    return this.when(!open, |this| {
                        this.bg(raised.opacity(raised.a * touch.over))
                            .text_color(motion::between(color, to, touch.over))
                    });
                }
                this.hover(|this| {
                    let this = this.bg(raised);
                    if lit { this } else { this.text_color(text) }
                })
                .active(|this| this.opacity(0.7))
            })
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                if keeps_focus {
                    window.prevent_default();
                }
                cx.stop_propagation();
            });
        // a list scrolls to one that Tab reaches
        match (self.press, self.unfold) {
            (Some(press), _) => button.on_click(move |event, window, cx| press(event, window, cx)),
            (_, Some(unfold)) => {
                button.on_click(move |_, window, cx| unfold(place.get(), window, cx))
            }
            _ => button,
        }
        .a11y_disabled(false)
    }
}

/// A button with words.
#[derive(IntoElement)]
pub struct TextButton {
    id: ElementId,
    name: SharedString,
    icon: Option<Icon>,
    after: Option<SharedString>,
    primary: bool,
    small: bool,
    large: bool,
    /// Its icon alone shows, its name is said.
    square: bool,
    disabled: bool,
    focus: Option<FocusHandle>,
    tab: isize,
    press: Option<Press>,
}

pub fn button(id: impl Into<ElementId>, name: impl Into<SharedString>) -> TextButton {
    TextButton {
        id: id.into(),
        name: name.into(),
        icon: None,
        after: None,
        primary: false,
        small: false,
        large: false,
        square: false,
        disabled: false,
        focus: None,
        tab: 0,
        press: None,
    }
}

impl TextButton {
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Said after the name, muted: its key.
    pub fn after(mut self, after: SharedString) -> Self {
        self.after = Some(after);
        self
    }

    pub fn primary(mut self) -> Self {
        self.primary = true;
        self
    }

    /// For a row of text.
    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// For the one thing a screen is for.
    pub fn large(mut self) -> Self {
        self.large = true;
        self
    }

    /// As high as a large one, with its icon alone.
    pub fn square(mut self) -> Self {
        self.large = true;
        self.square = true;
        self
    }

    /// Has the keys when `focus` does.
    pub fn focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }

    /// Where Tab finds it among the others: a window opens on its first.
    pub fn tab(mut self, index: isize) -> Self {
        self.tab = index;
        self
    }

    pub fn on_press(
        mut self,
        press: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.press = Some(Rc::new(press));
        self
    }
}

impl RenderOnce for TextButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id.clone();
        let look = skin(cx).clone();
        let primary = self.primary;
        let (bg, edge, text) = if primary {
            (look.accent, look.accent, look.on_accent)
        } else {
            (look.control, look.control_edge, look.text)
        };
        // no edge to make clearer on pure black
        let edge_hover = if edge.a > 0. { look.muted } else { edge };
        let ring = if primary { look.text } else { look.accent };
        let size = match (self.small, self.large) {
            (true, _) => 12.,
            (_, true) => 20.,
            _ => 16.,
        };
        let button = div()
            .id(self.id)
            .test_support()
            .role(Role::Button)
            .aria_label(self.name.clone())
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .gap(s(8.))
            .map(|this| {
                if self.small {
                    this.h(s(24.)).px(s(8.)).text_size(s(12.))
                } else if self.square {
                    this.size(s(48.))
                } else if self.large {
                    this.h(s(48.)).px(s(16.)).text_size(s(16.))
                } else {
                    this.h(s(36.)).px(s(12.)).text_size(s(14.))
                }
            })
            .rounded(s(4.))
            .border_1()
            .border_color(edge)
            .bg(bg)
            .text_color(text)
            .font_weight(FontWeight::SEMIBOLD)
            .whitespace_nowrap()
            .children(self.icon.map(|own| icon(own, s(size))))
            .children((!self.square).then_some(self.name))
            .children(self.after.map(|after| {
                div()
                    .text_size(s(12.))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(if primary { look.on_accent } else { look.muted })
                    .child(after)
            }));
        if self.disabled {
            return button.opacity(0.5).a11y_disabled(true);
        }
        let button = button
            .map(|this| match &self.focus {
                Some(focus) => this.track_focus(&focus.clone().tab_index(self.tab).tab_stop(true)),
                None => this.tab_index(self.tab),
            })
            .cursor_pointer()
            .map(|this| {
                let (bg_over, line_over) = if primary {
                    (look.accent_pressed, edge)
                } else {
                    (look.control_hover, edge_hover)
                };
                if look.lively {
                    let (touch, watched) = motion::touch(&id, window, cx);
                    return watched(this)
                        .bg(motion::between(bg, bg_over, touch.over))
                        .border_color(motion::between(edge, line_over, touch.over))
                        .opacity(1. - 0.2 * touch.held);
                }
                this.hover(|this| this.bg(bg_over).border_color(line_over))
                    .active(|this| this.opacity(0.8))
            })
            .focus_visible(|this| this.border_color(ring))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        match self.press {
            Some(press) => button.on_click(move |event, window, cx| press(event, window, cx)),
            None => button,
        }
        .a11y_disabled(false)
    }
}

/// A field with an icon before it, and a button that clears it.
pub fn search_field(
    id: &'static str,
    field: &Entity<InputState>,
    name: SharedString,
    clear: SharedString,
    window: &Window,
    cx: &App,
) -> Div {
    let look = skin(cx);
    let focused = field.read(cx).focus_handle(cx).is_focused(window);
    let typed = !field.read(cx).value().is_empty();
    let own = field.clone();
    div()
        .flex()
        .items_center()
        .gap(s(8.))
        .h(s(36.))
        .px(s(8.))
        .rounded(s(4.))
        .border_1()
        .border_color(if focused {
            look.accent
        } else {
            look.control_edge
        })
        .bg(look.control)
        .text_color(look.muted)
        .child(icon(Icon::Search, s(16.)))
        .child(plain_field(field, name).flex_1())
        .when(typed, |this| {
            this.child(
                icon_button(id, Icon::Close, clear)
                    .small(24., 14.)
                    .on_press(move |_, window, cx| {
                        own.update(cx, |field, cx| {
                            field.set_value("", window, cx);
                            field.focus(window, cx);
                        });
                    }),
            )
        })
}

/// A field with no box of its own.
pub fn plain_field(field: &Entity<InputState>, name: SharedString) -> Input {
    Input::new(field)
        .appearance(false)
        .bordered(false)
        .focus_bordered(false)
        .aria_label(name)
        .px(px(0.))
}

/// A field in a box.
pub fn boxed_field(field: &Entity<InputState>, name: SharedString, cx: &App) -> Input {
    let fill = skin(cx).control;
    high(Input::new(field).aria_label(name), 36.).bg(fill)
}

/// A field of one line, `height` high. Its own `h` is for several lines and
/// does nothing to it.
pub fn high(field: Input, height: f32) -> Input {
    gpui_kit::Styled::h(field, s(height))
}
