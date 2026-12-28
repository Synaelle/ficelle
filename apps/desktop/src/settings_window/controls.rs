// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the pages of the settings are made of: groups of rows, and the
//! controls at the end of a row.

use std::rc::Rc;
use std::time::Duration;

use gpui_kit::base::{A11yDisabledExt as _, Radio, RadioGroup};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::{
    Animation, AnimationExt, AnyElement, App, ClickEvent, ClipboardItem, Context, Div, ElementId,
    Entity, FontWeight, Hsla, KeyDownEvent, MouseButton, Role, SharedString, Subscription,
    TestSupportExt as _, Toggled, Window, div, ease_out_quint, prelude::*, px,
};

use crate::errors::{Shown, shown};
use crate::icons::{Icon, icon};
use crate::look::{s, skin};
use crate::menus;
use crate::session::Failure;
use crate::text::{fill, t};
use crate::ui::{Seen, boxed_field, icon_button, placed};

type Press = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
type Flip = Rc<dyn Fn(bool, &mut Window, &mut App)>;
type Changed = Rc<dyn Fn(u32, &mut App)>;
type Pick = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// The groups of a page, one under the other.
pub fn page(id: &'static str) -> Seen {
    div()
        .id(id)
        .test_support()
        .flex()
        .flex_col()
        .gap(s(24.))
        .w_full()
}

// --- groups and rows

/// Rows in a panel, with a title above and a note below.
#[derive(IntoElement, Default)]
pub struct Group {
    title: Option<SharedString>,
    note: Option<SharedString>,
    rows: Vec<AnyElement>,
}

pub fn group() -> Group {
    Group::default()
}

impl Group {
    pub fn title(mut self, title: SharedString) -> Self {
        self.title = Some(title);
        self
    }

    pub fn note(mut self, note: SharedString) -> Self {
        self.note = Some(note);
        self
    }
}

impl ParentElement for Group {
    fn extend(&mut self, rows: impl IntoIterator<Item = AnyElement>) {
        self.rows.extend(rows);
    }
}

/// A line between two rows, which starts where their names do.
fn hairline(cx: &App) -> Div {
    div().h(px(1.)).ml(s(12.)).bg(skin(cx).border)
}

impl RenderOnce for Group {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let look = skin(cx).clone();
        let rows = self.rows.into_iter().enumerate().map(|(at, row)| {
            div()
                .when(at > 0, |this| this.child(hairline(cx)))
                .child(row)
        });
        div()
            .flex()
            .flex_col()
            .gap(s(8.))
            .w_full()
            .max_w(s(640.))
            .children(self.title.map(|title| {
                div()
                    .text_size(s(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title)
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .rounded(s(8.))
                    .border_1()
                    .border_color(look.border)
                    .bg(look.raised)
                    .children(rows),
            )
            .children(self.note.map(|note| muted(note, cx)))
    }
}

/// A line that says more, smaller than the names.
pub fn muted(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_size(s(13.))
        .line_height(s(19.))
        .text_color(skin(cx).muted)
        .child(text.into())
}

/// What opens inside a group, under its row.
pub fn inside() -> Div {
    div()
        .flex()
        .flex_col()
        .items_start()
        .gap(s(12.))
        .px(s(12.))
        .py(s(12.))
}

/// A setting: its name on the left and its control on the right, or under it
/// when there is no room beside it.
#[derive(IntoElement)]
pub struct Row {
    name: SharedString,
    help: Option<SharedString>,
    warns: bool,
    control: Option<AnyElement>,
}

pub fn row(name: impl Into<SharedString>) -> Row {
    Row {
        name: name.into(),
        help: None,
        warns: false,
        control: None,
    }
}

impl Row {
    /// A muted line under the name.
    pub fn help(mut self, help: SharedString) -> Self {
        self.help = Some(help);
        self
    }

    /// The same for something to mend.
    pub fn warning(mut self, warning: SharedString) -> Self {
        self.help = Some(warning);
        self.warns = true;
        self
    }

    pub fn control(mut self, control: impl IntoElement) -> Self {
        self.control = Some(control.into_any_element());
        self
    }
}

fn named(name: SharedString, help: Option<Div>) -> Div {
    div().min_w_0().flex().flex_col().child(name).children(help)
}

impl RenderOnce for Row {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let warning = skin(cx).warning;
        let help = self
            .help
            .map(|help| muted(help, cx).when(self.warns, |this| this.text_color(warning)));
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(s(12.))
            .gap_y(s(4.))
            .min_h(s(48.))
            .px(s(12.))
            .py(s(6.))
            .child(named(self.name, help).flex_grow(1.).flex_basis(s(154.)))
            .children(
                self.control
                    .map(|control| div().flex_none().max_w_full().child(control)),
            )
    }
}

/// A row that is a button as a whole.
#[derive(IntoElement)]
pub struct PressRow {
    id: ElementId,
    name: SharedString,
    help: Option<SharedString>,
    value: Option<SharedString>,
    /// The colour of its state, when it says something.
    tint: Option<Hsla>,
    /// It shows more rows under it, and whether they show.
    open: Option<bool>,
    disabled: bool,
    press: Option<Press>,
}

/// One that opens something else.
pub fn press_row(id: impl Into<ElementId>, name: impl Into<SharedString>) -> PressRow {
    PressRow {
        id: id.into(),
        name: name.into(),
        help: None,
        value: None,
        tint: None,
        open: None,
        disabled: false,
        press: None,
    }
}

impl PressRow {
    /// A muted line under the name.
    pub fn help(mut self, help: SharedString) -> Self {
        self.help = Some(help);
        self
    }

    /// Its state in words, on the right.
    pub fn value(mut self, value: SharedString) -> Self {
        self.value = Some(value);
        self
    }

    pub fn value_color(mut self, tint: Hsla) -> Self {
        self.tint = Some(tint);
        self
    }

    /// The rows after it are its own, shown or not.
    pub fn folds(mut self, open: bool) -> Self {
        self.open = Some(open);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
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

impl RenderOnce for PressRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let look = skin(cx).clone();
        let arrow = match self.open {
            Some(true) => Icon::Up,
            Some(false) => Icon::Down,
            None => Icon::Right,
        };
        let said = match &self.value {
            Some(value) => format!("{}, {value}", self.name).into(),
            None => self.name.clone(),
        };
        let button = div()
            .id(self.id)
            .test_support()
            .role(Role::Button)
            .aria_label(said)
            .when_some(
                self.open,
                gpui_kit::StatefulInteractiveElement::aria_expanded,
            )
            .flex()
            .items_center()
            .gap(s(12.))
            .min_h(s(48.))
            .px(s(12.))
            .py(s(6.))
            .rounded(s(7.))
            .border_1()
            .border_color(gpui_kit::transparent_black())
            .child(named(self.name, self.help.map(|help| muted(help, cx))).flex_1())
            .children(self.value.map(|value| {
                muted(value, cx)
                    .flex_none()
                    .when_some(self.tint, gpui_kit::Styled::text_color)
            }))
            .child(
                div()
                    .flex_none()
                    .text_color(look.muted)
                    .child(icon(arrow, s(16.))),
            );
        if self.disabled {
            return button.opacity(0.5).a11y_disabled(true);
        }
        let button = button
            .tab_index(0)
            .cursor_pointer()
            .hover(|this| this.bg(look.hover))
            .focus_visible(|this| this.border_color(look.accent));
        match self.press {
            Some(press) => button.on_click(move |event, window, cx| press(event, window, cx)),
            None => button,
        }
        .a11y_disabled(false)
    }
}

// --- controls. Each ends in `a11y_disabled`, which also has its page scroll
// to it when Tab reaches it

/// On or off, named for a screen reader by what its row says.
#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    name: SharedString,
    on: bool,
    disabled: bool,
    flip: Flip,
}

pub fn switch(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    on: bool,
    flip: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> Switch {
    Switch {
        id: id.into(),
        name: name.into(),
        on,
        disabled: false,
        flip: Rc::new(flip),
    }
}

impl Switch {
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

/// How a switch was drawn last: its knob slides once it is flipped, not as
/// the page opens.
struct Flipped {
    on: bool,
    moved: bool,
}

impl RenderOnce for Switch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        const SLIDE: f32 = 14.;
        let look = skin(cx).clone();
        let on = self.on;
        let before = window.use_keyed_state(
            ElementId::from(format!("{}-flipped", self.id)),
            cx,
            |_, _| Flipped { on, moved: false },
        );
        let moved = before.update(cx, |before, _| {
            before.moved |= before.on != on;
            before.on = on;
            before.moved
        });
        let (track, thumb) = if on {
            (look.accent, look.knob)
        } else {
            (look.edge, if look.light { look.surface } else { look.text })
        };
        let knob = div()
            .absolute()
            .top_0()
            .size(s(16.))
            .rounded(s(2.))
            .bg(thumb);
        let to = if on { SLIDE } else { 0. };
        let knob = if moved && look.lively {
            let from = SLIDE - to;
            knob.with_animation(
                if on { "on" } else { "off" },
                Animation::new(Duration::from_millis(140)).with_easing(ease_out_quint()),
                move |this, part| this.left(s(from + (to - from) * part)),
            )
            .into_any_element()
        } else {
            knob.left(s(to)).into_any_element()
        };
        let base = div()
            .id(self.id)
            .test_support()
            .role(Role::Switch)
            .aria_label(self.name)
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .flex_none()
            .p(px(1.))
            .rounded(s(6.))
            .border_1()
            .border_color(gpui_kit::transparent_black())
            .child(
                div()
                    .w(s(34.))
                    .h(s(20.))
                    .p(s(2.))
                    .rounded(s(4.))
                    .bg(track)
                    .child(div().relative().size_full().child(knob)),
            );
        if self.disabled {
            return base.opacity(0.5).a11y_disabled(true);
        }
        let flip = self.flip;
        base.tab_index(0)
            .cursor_pointer()
            .focus_visible(|this| this.border_color(look.accent))
            .on_click(move |_, window, cx| flip(!on, window, cx))
            .a11y_disabled(false)
    }
}

/// A few choices side by side, one picked. The arrows move between them.
#[derive(IntoElement)]
pub struct Segments {
    id: &'static str,
    name: SharedString,
    choices: Vec<SharedString>,
    picked: Option<usize>,
    /// One that is in use, whichever is picked, and the word for that.
    marked: Option<(usize, SharedString)>,
    /// The font and the size of the choices, when they are signs.
    signs: bool,
    pick: Pick,
}

pub fn segments(
    id: &'static str,
    name: impl Into<SharedString>,
    choices: Vec<SharedString>,
    picked: Option<usize>,
    pick: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Segments {
    Segments {
        id,
        name: name.into(),
        choices,
        picked,
        marked: None,
        signs: false,
        pick: Rc::new(pick),
    }
}

impl Segments {
    /// Says that a choice is in use, with `word` after its name.
    pub fn marked(mut self, at: Option<usize>, word: SharedString) -> Self {
        self.marked = at.map(|at| (at, word));
        self
    }

    /// The choices but the first are signs, drawn as in a note.
    pub fn signs(mut self) -> Self {
        self.signs = true;
        self
    }
}

impl RenderOnce for Segments {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let look = skin(cx).clone();
        let total = self.choices.len();
        let choices = self.choices.into_iter().enumerate().map(|(at, name)| {
            let picked = self.picked == Some(at);
            let pick = self.pick.clone();
            let sign = self.signs && at > 0;
            let mark = self.marked.as_ref().filter(|(own, _)| *own == at);
            let mark = mark.map(|(_, word)| word.clone());
            let said = match &mark {
                Some(word) => format!("{name}, {word}").into(),
                None => name.clone(),
            };
            Radio::new((self.id, at))
                .checked(picked)
                .set_position(at + 1, total)
                .accessibility_label(said)
                .on_change(move |_, _, window, cx| pick(at, window, cx))
                .flex()
                .items_center()
                .justify_center()
                .h(s(36.))
                .min_w(s(if self.signs { 48. } else { 0. }))
                .px(s(12.))
                .rounded(s(4.))
                .border_1()
                .border_color(if picked {
                    look.accent
                } else {
                    look.control_edge
                })
                .bg(look.control)
                .font_weight(FontWeight::SEMIBOLD)
                .when(sign, |this| {
                    this.font_family(look.note.font.clone())
                        .font_weight(FontWeight::NORMAL)
                        .text_size(s(20.))
                })
                .cursor_pointer()
                .when(!picked, |this| {
                    this.hover(|this| this.bg(look.control_hover))
                })
                .focus_visible(|this| this.border_color(look.text))
                .child(name)
                .children(mark.map(|word| {
                    div()
                        .flex()
                        .items_center()
                        .gap(s(4.))
                        .pl(s(8.))
                        .text_size(s(12.))
                        .font_weight(FontWeight::NORMAL)
                        .text_color(look.note.callouts.tip)
                        .child(div().size(s(6.)).rounded(s(3.)).bg(look.note.callouts.tip))
                        .child(word)
                }))
        });
        div()
            .id(self.id)
            .role(Role::Group)
            .aria_label(self.name)
            .child(
                RadioGroup::new((self.id, total))
                    .axis(gpui_kit::Axis::Horizontal)
                    .flex()
                    .flex_wrap()
                    .gap(s(4.))
                    .children(choices),
            )
    }
}

/// A list of choices, a row for each with a check on the picked one. Goes in
/// a group as one row.
pub fn choice_rows(
    id: &'static str,
    choices: Vec<(SharedString, Option<SharedString>)>,
    picked: Option<usize>,
    cx: &App,
    pick: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let look = skin(cx).clone();
    let pick: Pick = Rc::new(pick);
    let total = choices.len();
    let rows = choices.into_iter().enumerate().map(|(at, (name, help))| {
        let picked = picked == Some(at);
        let pick = pick.clone();
        let row = Radio::new((id, at))
            .checked(picked)
            .set_position(at + 1, total)
            .accessibility_label(name.clone())
            .flex()
            .items_center()
            .gap(s(12.))
            .min_h(s(48.))
            .px(s(12.))
            .py(s(6.))
            .rounded(s(7.))
            .border_1()
            .border_color(gpui_kit::transparent_black())
            .cursor_pointer()
            .hover(|this| this.bg(look.hover))
            .focus_visible(|this| this.border_color(look.accent))
            .on_change(move |_, _, window, cx| pick(at, window, cx))
            .child(named(name, help.map(|help| muted(help, cx))).flex_1())
            .children(picked.then(|| {
                div()
                    .flex_none()
                    .text_color(look.link)
                    .child(icon(Icon::Check, s(16.)))
            }));
        div()
            .when(at > 0, |this| this.child(hairline(cx)))
            .child(row)
    });
    RadioGroup::new(id)
        .flex()
        .flex_col()
        .children(rows)
        .into_any_element()
}

/// One of several choices, picked from a menu under it.
pub fn choice_menu(
    id: &'static str,
    name: impl Into<SharedString>,
    choices: Vec<SharedString>,
    picked: usize,
    width: f32,
    cx: &App,
    pick: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let look = skin(cx).clone();
    let name = name.into();
    let pick: Pick = Rc::new(pick);
    let said = choices.get(picked).cloned().unwrap_or_default();
    let (place, button) = placed(
        div()
            .id(id)
            .test_support()
            .role(Role::ComboBox)
            .aria_label(format!("{name}, {said}"))
            .aria_expanded(menus::open_for(id, cx)),
    );
    button
        .tab_index(0)
        .flex()
        .items_center()
        .gap(s(8.))
        .w(s(width))
        .h(s(36.))
        .px(s(12.))
        .rounded(s(4.))
        .border_1()
        .border_color(look.control_edge)
        .bg(look.control)
        .cursor_pointer()
        .hover(|this| this.bg(look.control_hover))
        .focus_visible(|this| this.border_color(look.accent))
        .on_click(move |_, window, cx| {
            let rows = choices.iter().enumerate().map(|(at, choice)| {
                let pick = pick.clone();
                menus::row(choice.clone(), move |window, cx| pick(at, window, cx))
                    .checked(at == picked)
                    .into()
            });
            menus::open_under(id, place.get(), rows.collect(), window, cx);
        })
        .child(div().flex_1().min_w_0().truncate().child(said))
        .child(
            div()
                .flex_none()
                .text_color(look.muted)
                .child(icon(Icon::Down, s(16.))),
        )
        .a11y_disabled(false)
        .into_any_element()
}

/// A box to tick, with its words beside it.
pub fn tick(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    on: bool,
    cx: &App,
    flip: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let look = skin(cx).clone();
    let name = name.into();
    div()
        .id(id)
        .test_support()
        .role(Role::CheckBox)
        .aria_label(name.clone())
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .tab_index(0)
        .flex()
        .items_center()
        .gap(s(8.))
        .cursor_pointer()
        .group("tick")
        .rounded(s(4.))
        .border_1()
        .border_color(gpui_kit::transparent_black())
        .focus_visible(|this| this.border_color(look.accent))
        .on_click(move |_, window, cx| flip(!on, window, cx))
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .size(s(18.))
                .rounded(s(3.))
                .border_1()
                .border_color(if on { look.accent } else { look.edge })
                .when(on, |this| {
                    this.bg(look.accent)
                        .text_color(look.on_accent)
                        .child(icon(Icon::Check, s(14.)))
                }),
        )
        .child(name)
        .a11y_disabled(false)
        .into_any_element()
}

// --- fields

/// A name above its field.
pub fn field(name: impl Into<SharedString>, field: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(s(4.))
        .w(s(320.))
        .max_w_full()
        .child(name.into())
        .child(field)
}

/// The state of a field that hides what is typed.
pub fn hidden(window: &mut Window, cx: &mut App) -> Entity<InputState> {
    cx.new(|cx| InputState::new(window, cx).masked(true))
}

/// A field that hides what is typed. With `eye`, a button shows it.
pub fn password(
    id: &'static str,
    own: &Entity<InputState>,
    name: SharedString,
    eye: bool,
    cx: &App,
) -> Input {
    let input = boxed_field(own, name, cx);
    if !eye {
        return input;
    }
    let hides = own.read(cx).presentation().is_masked();
    let (drawn, said) = if hides {
        (Icon::Eye, t("common.showPassword"))
    } else {
        (Icon::EyeOff, t("common.hidePassword"))
    };
    let own = own.clone();
    input.suffix(
        icon_button(id, drawn, said)
            .small(28., 16.)
            .keeps_focus()
            .on_press(move |_, window, cx| {
                own.update(cx, |field, cx| field.toggle_masked(window, cx));
            }),
    )
}

/// A whole number between two others. Anything else typed is not taken, and
/// the last one that was comes back as the field is left.
pub struct Number {
    name: SharedString,
    field: Entity<InputState>,
    value: u32,
    least: u32,
    most: u32,
    changed: Changed,
    _events: Subscription,
}

pub fn number(
    name: impl Into<SharedString>,
    value: u32,
    least: u32,
    most: u32,
    window: &mut Window,
    cx: &mut App,
    changed: impl Fn(u32, &mut App) + 'static,
) -> Entity<Number> {
    let name = name.into();
    cx.new(|cx| {
        let field = cx.new(|cx| InputState::new(window, cx).default_value(value.to_string()));
        let events =
            cx.subscribe_in(
                &field,
                window,
                |this: &mut Number, _, event, window, cx| match event {
                    InputEvent::Change => this.typed(cx),
                    InputEvent::Blur | InputEvent::PressEnter { .. } => {
                        this.set(this.value, window, cx);
                    }
                    InputEvent::Focus => {}
                },
            );
        Number {
            name,
            field,
            value,
            least,
            most,
            changed: Rc::new(changed),
            _events: events,
        }
    })
}

impl Number {
    fn typed(&mut self, cx: &mut Context<Self>) {
        let typed = self.field.read(cx).value().trim().parse();
        if let Ok(value) = typed
            && value != self.value
            && (self.least..=self.most).contains(&value)
        {
            self.value = value;
            (self.changed)(value, cx);
        }
    }

    /// Shows another number, one that came from elsewhere.
    pub fn set(&mut self, value: u32, window: &mut Window, cx: &mut Context<Self>) {
        self.value = value;
        let said = value.to_string();
        self.field.update(cx, |field, cx| {
            if *field.value() != said {
                field.set_value(said, window, cx);
            }
        });
    }

    fn step(&mut self, up: bool, window: &mut Window, cx: &mut Context<Self>) {
        let to = if up {
            self.value.saturating_add(1)
        } else {
            self.value.saturating_sub(1)
        };
        let to = to.clamp(self.least, self.most);
        if to != self.value {
            self.set(to, window, cx);
            (self.changed)(to, cx);
        }
    }
}

impl Render for Number {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(s(72.))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let up = match event.keystroke.key.as_str() {
                    "up" => true,
                    "down" => false,
                    _ => return,
                };
                this.step(up, window, cx);
                cx.stop_propagation();
            }))
            .child(boxed_field(&self.field, self.name.clone(), cx))
    }
}

// --- what came of it

/// What the last thing done on a page came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Done(SharedString),
    Failed(Shown),
}

impl Outcome {
    pub fn done(text: impl Into<SharedString>) -> Self {
        Self::Done(text.into())
    }

    /// What failed in `area`, `None` for what the person gave up.
    pub fn failed(failure: &Failure, area: &str) -> Option<Self> {
        (failure.kind != "cancelled").then(|| Self::Failed(shown(failure, area)))
    }
}

/// The line for the last outcome, under the groups of a page.
pub fn outcome(id: &'static str, outcome: Option<&Outcome>, cx: &App) -> Option<AnyElement> {
    let look = skin(cx);
    Some(match outcome? {
        Outcome::Done(text) => div()
            .id(id)
            .test_support()
            .role(Role::Status)
            .aria_label(text.clone())
            .child(text.clone())
            .into_any_element(),
        Outcome::Failed(error) => div()
            .id(id)
            .test_support()
            .role(Role::Alert)
            .aria_label(error.said())
            .text_color(look.danger)
            .child(error.reason.clone())
            .children(error_code(id, error, cx))
            .into_any_element(),
    })
}

/// The code of an error, to be sent back: a press copies it.
pub fn error_code(id: &'static str, error: &Shown, cx: &App) -> Option<impl IntoElement + use<>> {
    let code = error.code.clone()?;
    let said = fill("common.errorCode", &[("code", &code)]);
    Some(
        div()
            .id((id, 1_usize))
            .test_support()
            .aria_label(said.clone())
            .text_size(s(12.))
            .text_color(skin(cx).muted)
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(code.to_string()));
            })
            .child(said),
    )
}
