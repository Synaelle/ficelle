// SPDX-License-Identifier: AGPL-3.0-or-later

//! The menus: one open at a time, at the pointer or under a button.

use std::rc::Rc;

use gpui_kit::base::TOP_PRIORITY;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::{
    Anchor, AnyView, App, Bounds, Context, DismissEvent, Entity, FocusHandle, Focusable, Global,
    Pixels, Point, SharedString, Subscription, Window, WindowId, anchored, deferred, div, point,
    prelude::*, px,
};

use crate::icons::Icon;
use crate::look::{s, scaled, skin};
use crate::motion;

type Run = Rc<dyn Fn(&mut Window, &mut App)>;

/// A row of a menu.
pub enum Item {
    Row(Row),
    /// One that opens another menu beside it.
    Sub {
        name: SharedString,
        icon: Icon,
        rows: Vec<Row>,
    },
    /// A line between groups.
    Line,
}

pub struct Row {
    name: SharedString,
    icon: Option<Icon>,
    /// One of several choices, or something that is on or off.
    checked: Option<bool>,
    disabled: bool,
    run: Run,
}

/// A row called `name` that does `run`, once the menu is closed.
pub fn row(name: impl Into<SharedString>, run: impl Fn(&mut Window, &mut App) + 'static) -> Row {
    Row {
        name: name.into(),
        icon: None,
        checked: None,
        disabled: false,
        run: Rc::new(run),
    }
}

impl Row {
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = Some(checked);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    fn item(self) -> PopupMenuItem {
        let run = self.run;
        PopupMenuItem::new(self.name)
            .disabled(self.disabled)
            .when_some(self.icon, |this, icon| this.icon(drawn(icon)))
            .when_some(self.checked, PopupMenuItem::checked)
            .on_click(move |_, window, cx| {
                // the menu gives the focus back as it closes: what a row
                // opens takes it after that
                let run = run.clone();
                window.defer(cx, move |window, cx| run(window, cx));
            })
    }
}

impl From<Row> for Item {
    fn from(row: Row) -> Self {
        Self::Row(row)
    }
}

fn drawn(icon: Icon) -> gpui_kit::component::Icon {
    gpui_kit::component::Icon::empty().data(icon.data())
}

/// What is open.
enum Shown {
    Menu(
        Entity<PopupMenu>,
        #[expect(dead_code, reason = "it hears as long as it is kept")] Subscription,
    ),
    /// A view of the app's own.
    Panel(AnyView),
}

struct Open {
    /// Another one for each menu that is opened.
    turn: usize,
    window: WindowId,
    /// What it is the menu of, to mark that meanwhile.
    of: SharedString,
    shown: Shown,
    at: Point<Pixels>,
    anchor: Anchor,
    /// What had the keys, and has them again after.
    before: Option<FocusHandle>,
}

#[derive(Default)]
struct Menus(Option<Open>);

/// The menu that was closed a moment ago, which fades.
#[derive(Default)]
struct Leaving(Option<Open>);

impl Global for Leaving {}

impl Global for Menus {}

/// Whether the menu of `what` is open.
pub fn open_for(what: &str, cx: &App) -> bool {
    let open = cx.try_global::<Menus>().and_then(|menus| menus.0.as_ref());
    open.is_some_and(|open| open.of == what)
}

/// Whether any menu is open.
pub fn any_open(cx: &App) -> bool {
    cx.try_global::<Menus>()
        .is_some_and(|menus| menus.0.is_some())
}

/// Opens the menu of `of` at the pointer.
pub fn open_at(
    of: impl Into<SharedString>,
    at: Point<Pixels>,
    items: Vec<Item>,
    window: &mut Window,
    cx: &mut App,
) {
    show(of.into(), at, Anchor::TopLeft, items, window, cx);
}

/// Opens the menu of `of` under a button, their right edges together.
pub fn open_under(
    of: impl Into<SharedString>,
    button: Bounds<Pixels>,
    items: Vec<Item>,
    window: &mut Window,
    cx: &mut App,
) {
    let at = button.bottom_right() + point(px(0.), scaled(4., cx));
    show(of.into(), at, Anchor::TopRight, items, window, cx);
}

fn show(
    of: SharedString,
    at: Point<Pixels>,
    anchor: Anchor,
    items: Vec<Item>,
    window: &mut Window,
    cx: &mut App,
) {
    let before = window.focused(cx);
    let wide = scaled(200., cx);
    let menu = PopupMenu::build(window, cx, |menu, window, cx| {
        let menu = menu.min_w(wide).max_w(scaled(320., cx));
        let menu = match before.clone() {
            Some(before) => menu.action_context(before),
            None => menu,
        };
        filled(menu, items, window, cx)
    });
    menu.focus_handle(cx).focus(window, cx);
    let id = window.window_handle().window_id();
    let closed = window.subscribe(&menu, cx, |closing, _: &DismissEvent, window, cx| {
        let menus = cx.default_global::<Menus>();
        let own = menus.0.as_ref().map(|open| &open.shown);
        if matches!(own, Some(Shown::Menu(menu, _)) if *menu == closing) {
            let closed = menus.0.take();
            leave(closed, window, cx);
        }
        window.refresh();
    });
    cx.default_global::<Menus>().0 = Some(Open {
        turn: motion::turn(),
        window: id,
        of,
        shown: Shown::Menu(menu, closed),
        at,
        anchor,
        before,
    });
    window.refresh();
}

/// Opens a view of the app's own as a menu is, with the keys on `focus`.
pub fn open_panel(
    of: impl Into<SharedString>,
    at: Point<Pixels>,
    view: AnyView,
    focus: &FocusHandle,
    window: &mut Window,
    cx: &mut App,
) {
    let before = window.focused(cx);
    let id = window.window_handle().window_id();
    cx.default_global::<Menus>().0 = Some(Open {
        turn: motion::turn(),
        window: id,
        of: of.into(),
        shown: Shown::Panel(view),
        at,
        anchor: Anchor::TopLeft,
        before,
    });
    focus.focus(window, cx);
    window.refresh();
}

/// Closes what is open, and gives the keys back to what had them.
pub fn close(window: &mut Window, cx: &mut App) {
    if let Some(open) = cx.default_global::<Menus>().0.take() {
        if let Some(before) = &open.before {
            before.focus(window, cx);
        }
        leave(Some(open), window, cx);
        window.refresh();
    }
}

/// Shows a closed menu a moment longer, as it fades.
fn leave(closed: Option<Open>, window: &Window, cx: &mut App) {
    if !skin(cx).lively {
        return;
    }
    cx.set_global(Leaving(closed));
    window
        .spawn(cx, async move |cx| {
            cx.background_executor().timer(motion::LEAVES).await;
            let _ = cx.update(|window, cx| {
                cx.set_global(Leaving(None));
                window.refresh();
            });
        })
        .detach();
}

fn filled(
    mut menu: PopupMenu,
    items: Vec<Item>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    for item in items {
        menu = match item {
            Item::Row(row) => menu.item(row.item()),
            Item::Line => menu.separator(),
            Item::Sub { name, icon, rows } if rows.is_empty() => {
                menu.item(row(name, |_, _| {}).icon(icon).disabled(true).item())
            }
            Item::Sub { name, icon, rows } => {
                let rows = Rc::new(std::cell::RefCell::new(Some(rows)));
                menu.submenu_with_icon(Some(drawn(icon)), name, window, cx, move |menu, _, _| {
                    let rows = rows.borrow_mut().take().unwrap_or_default();
                    rows.into_iter()
                        .fold(menu, |menu, row| menu.item(row.item()))
                })
            }
        };
    }
    menu
}

/// The menu open in this window, over everything, and the one before it as it
/// fades.
pub fn layer(window: &Window, cx: &App) -> Option<impl IntoElement> {
    let id = window.window_handle().window_id();
    let own = |open: &&Open| open.window == id;
    let open = cx.try_global::<Menus>();
    let open = open.and_then(|menus| menus.0.as_ref()).filter(own);
    let leaving = cx.try_global::<Leaving>();
    let leaving = leaving.and_then(|menus| menus.0.as_ref()).filter(own);
    if open.is_none() && leaving.is_none() {
        return None;
    }
    Some(
        div()
            .children(leaving.map(|open| {
                let menu = div()
                    .relative()
                    .text_size(s(14.))
                    .child(match &open.shown {
                        Shown::Menu(menu, _) => menu.clone().into_any_element(),
                        Shown::Panel(view) => view.clone().into_any_element(),
                    })
                    // nothing in it can be pressed any more
                    .child(div().absolute().inset_0().occlude());
                over_all(
                    open,
                    motion::fades(menu, ("closed", open.turn), motion::LEAVES),
                )
            }))
            .children(open.map(|open| {
                let menu = div().text_size(s(14.)).map(|this| match &open.shown {
                    Shown::Menu(menu, _) => this.child(menu.clone()),
                    Shown::Panel(view) => this.child(
                        div()
                            .occlude()
                            .on_mouse_down_out(|_, window, cx| close(window, cx))
                            .child(view.clone()),
                    ),
                });
                over_all(
                    open,
                    motion::arrives(menu, ("menu", open.turn), motion::MENU, cx),
                )
            })),
    )
}

fn over_all(open: &Open, menu: impl IntoElement) -> impl IntoElement {
    let placed = anchored()
        .position(open.at)
        .anchor(open.anchor)
        .snap_to_window_with_margin(px(4.))
        .child(menu);
    // over the settings and the other windows over the window too
    deferred(placed).with_priority(TOP_PRIORITY - 1)
}
