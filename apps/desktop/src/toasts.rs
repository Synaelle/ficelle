// SPDX-License-Identifier: AGPL-3.0-or-later

//! Short messages in the corner that go away by themselves. An error stays
//! longer, time to copy its code.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::ElementExt;
use gpui_kit::{
    Bounds, ClipboardItem, Context, Entity, FontWeight, Pixels, Role, SharedString, Task,
    TestSupportExt as _, Window, deferred, div, prelude::*,
};

use crate::icons::Icon;
use crate::look::{s, scaled, skin};
use crate::motion;
use crate::text::{fill, t};
use crate::trouble;
use crate::ui::{button, icon_button};
use crate::updates::Card;
use crate::workspace::{Toast, Workspace, WorkspaceEvent};

const SHOWN_FOR: Duration = Duration::from_secs(5);
const ERROR_SHOWN_FOR: Duration = Duration::from_secs(10);
/// The room between two messages.
const GAP: f32 = 8.;
/// One thing cannot cover the window with its messages.
const OF_EACH: usize = 3;

struct Shown {
    id: usize,
    toast: Toast,
    /// It fades, and is gone when that is over.
    leaving: bool,
    /// Where it is, once it is drawn.
    place: Rc<Cell<Bounds<Pixels>>>,
    /// It goes down from this far up, where one under it was. The number
    /// tells each time apart.
    falls: Option<(usize, Pixels)>,
    going: Task<()>,
}

pub struct Toasts {
    /// `None` in a window with no notes of its own.
    workspace: Option<Entity<Workspace>>,
    /// A newer version, over the messages.
    update: Option<Entity<Card>>,
    shown: Vec<Shown>,
    next: usize,
}

impl Toasts {
    pub fn new(workspace: Entity<Workspace>, cx: &mut Context<Self>) -> Self {
        cx.subscribe(&workspace, |this, _, event, cx| {
            if let WorkspaceEvent::Toast(toast) = event {
                this.push(toast.clone(), cx);
            }
        })
        .detach();
        Self {
            workspace: Some(workspace),
            update: Some(cx.new(Card::new)),
            ..Self::alone()
        }
    }

    /// For a window that has none of the notes.
    pub fn alone() -> Self {
        Self {
            workspace: None,
            update: None,
            shown: Vec::new(),
            next: 0,
        }
    }

    pub fn push(&mut self, toast: Toast, cx: &mut Context<Self>) {
        // the same said again takes the place of the first
        self.shown.retain(|own| own.toast != toast);
        let own = self.shown.iter().filter(|own| own.toast.from == toast.from);
        if own.count() >= OF_EACH
            && let Some(at) = self
                .shown
                .iter()
                .position(|own| own.toast.from == toast.from)
        {
            self.shown.remove(at);
        }
        let id = self.next;
        self.next += 1;
        let time = if toast.code.is_some() {
            ERROR_SHOWN_FOR
        } else {
            SHOWN_FOR
        };
        let going = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(time).await;
            let _ = this.update(cx, |this, cx| this.close(id, cx));
        });
        self.shown.push(Shown {
            id,
            toast,
            leaving: false,
            place: Rc::default(),
            falls: None,
            going,
        });
        cx.notify();
    }

    fn close(&mut self, id: usize, cx: &mut Context<Self>) {
        cx.notify();
        let Some(own) = self.shown.iter_mut().find(|own| own.id == id) else {
            return;
        };
        if own.leaving || !skin(cx).lively {
            return self.remove(id, cx);
        }
        own.leaving = true;
        own.going = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(motion::LEAVES).await;
            let _ = this.update(cx, |this, cx| this.remove(id, cx));
        });
    }

    /// Those over it close the gap.
    fn remove(&mut self, id: usize, cx: &mut Context<Self>) {
        let Some(at) = self.shown.iter().position(|own| own.id == id) else {
            return;
        };
        let gone = self.shown.remove(at).place.get().size.height + scaled(GAP, cx);
        if skin(cx).lively {
            for over in &mut self.shown[..at] {
                over.falls = Some((motion::turn(), -gone));
            }
        }
        cx.notify();
    }
}

impl Render for Toasts {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = skin(cx).clone();
        let rows = self.shown.iter().map(|own| {
            let (id, toast) = (own.id, &own.toast);
            let said: SharedString = format!("{} {}", toast.from, toast.text).into();
            let place = own.place.clone();
            let card = div()
                .id(("toast", id))
                .test_support()
                .role(Role::Status)
                .aria_label(said)
                .occlude()
                .flex()
                .items_center()
                .gap(s(8.))
                .py(s(8.))
                .pl(s(12.))
                .pr(s(8.))
                .rounded(s(8.))
                .border_1()
                .border_color(look.edge)
                .bg(look.raised)
                .shadow_md()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .truncate()
                                .child(toast.from.clone()),
                        )
                        .child(toast.text.clone())
                        .children(toast.code.clone().map(|code| {
                            let said = fill("common.errorCode", &[("code", &code)]);
                            // the code is to be sent back: a press copies it
                            div()
                                .id(("toast-code", id))
                                .test_support()
                                .text_size(s(12.))
                                .text_color(look.muted)
                                .cursor_pointer()
                                .on_click(move |_, _, cx| {
                                    let code = code.to_string();
                                    cx.write_to_clipboard(ClipboardItem::new_string(code));
                                })
                                .child(said)
                        })),
                )
                .children(toast.undo.map(|undo| {
                    button(("undo", id), t("note.undoTrash"))
                        .small()
                        .on_press(cx.listener(move |this, _, _, cx| {
                            this.close(id, cx);
                            if let Some(workspace) = this.workspace.clone() {
                                workspace.update(cx, |own, cx| own.undo_trash(undo, cx));
                            }
                        }))
                }))
                .child(
                    icon_button(("close-toast", id), Icon::Close, t("common.close"))
                        .small(24., 14.)
                        .on_press(cx.listener(move |this, _, _, cx| this.close(id, cx))),
                )
                .on_prepaint(move |bounds, _, _| place.set(bounds));
            let card = div().child(card);
            if own.leaving {
                motion::fades(card, ("toast-goes", id), motion::LEAVES).into_any_element()
            } else if let Some((turn, from)) = own.falls {
                motion::closes_gap(card, ("toast-falls", turn), from).into_any_element()
            } else {
                motion::arrives(card, ("toast-comes", id), motion::MESSAGE, cx).into_any_element()
            }
        });
        // in a corner and under the dialogs: a message covers no choice
        deferred(
            div()
                .absolute()
                .right(s(16.))
                .bottom(s(16.))
                .w(s(340.))
                .flex()
                .flex_col()
                .gap(s(GAP))
                .text_size(s(14.))
                .children(self.update.clone())
                .children(trouble::notice(cx))
                .children(rows),
        )
        .with_priority(1)
    }
}
