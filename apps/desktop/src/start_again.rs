// SPDX-License-Identifier: AGPL-3.0-or-later

//! Starting again from the lock screen: the notes that do not open move to a
//! folder beside, and new ones are made. Nothing is deleted. The button waits
//! a few seconds before it can be pressed, so that the choice is read and not
//! clicked through.

use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::component::WindowExt;
use gpui_kit::{App, AppContext, Context, Task, TestSupportExt as _, Window, div, prelude::*};

use crate::dialogs::{self, buttons};
use crate::errors::{Shown, shown};
use crate::hub::{Hub, hub};
use crate::look::{s, skin};
use crate::protecting;
use crate::settings_window::controls::{Outcome, muted, outcome};
use crate::text::{fill, t};
use crate::ui::button;
use crate::unlocking::is_trial;

const WIDTH: f32 = 440.;

struct StartAgain {
    /// Seconds before the button can be pressed.
    left: u32,
    busy: bool,
    error: Option<Shown>,
    /// Where the notes are now.
    aside: Option<PathBuf>,
    _counting: Task<()>,
}

/// Asks whether to start again.
pub fn ask(window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| StartAgain {
        left: if is_trial() { 2 } else { 10 },
        busy: false,
        error: None,
        aside: None,
        _counting: cx.spawn(async move |this, cx| {
            let mut left = 1;
            while left > 0 {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let counted = this.update(cx, |this: &mut StartAgain, cx| {
                    this.left = this.left.saturating_sub(1);
                    cx.notify();
                    this.left
                });
                left = counted.unwrap_or(0);
            }
        }),
    });
    // once they are aside, there is only one way on
    let busy = |view: &StartAgain| view.busy || view.aside.is_some();
    dialogs::show(t("unlock.startAgain"), WIDTH, &view, busy, window, cx);
}

impl StartAgain {
    fn start(&mut self, cx: &mut Context<Self>) {
        let Some(notes) = hub(cx).read(cx).notes() else {
            return;
        };
        self.busy = true;
        self.error = None;
        cx.notify();
        let moved = cx
            .background_executor()
            .spawn(async move { protecting::set_aside(&notes) });
        cx.spawn(async move |this, cx| {
            let moved = moved.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match moved {
                    Ok(aside) => this.aside = Some(aside),
                    Err(failure) => this.error = Some(shown(&failure, "RESET")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Where the notes went, and new ones after it.
    fn done(aside: &std::path::Path, cx: &App) -> impl IntoElement + use<> {
        let look = skin(cx).clone();
        let path = aside.display().to_string();
        div()
            .flex()
            .flex_col()
            .gap(s(12.))
            .child(t("reset.asideDone"))
            .child(
                div()
                    .id("aside")
                    .test_support()
                    .aria_label(path.clone())
                    .font_family(look.code_font)
                    .text_size(s(13.))
                    .text_color(look.muted)
                    .child(path),
            )
            .child(buttons(vec![
                button("ok", t("common.ok"))
                    .primary()
                    .on_press(|_, window, cx| {
                        window.close_dialog(cx);
                        hub(cx).update(cx, Hub::start);
                    })
                    .into_any_element(),
            ]))
    }
}

impl Render for StartAgain {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(aside) = &self.aside {
            return Self::done(aside, cx).into_any_element();
        }
        let name = if self.left > 0 {
            fill("reset.asideWait", &[("count", &self.left.to_string())])
        } else {
            t("reset.asideConfirm")
        };
        let error = self.error.clone().map(Outcome::Failed);
        div()
            .flex()
            .flex_col()
            .gap(s(12.))
            .child(t("reset.asideBody"))
            .child(muted(t("reset.server"), cx))
            .children(outcome("dialog-error", error.as_ref(), cx))
            .child(buttons(vec![
                button("set-aside", name)
                    .disabled(self.left > 0 || self.busy)
                    .on_press(cx.listener(|this, _, _, cx| this.start(cx)))
                    .into_any_element(),
                button("cancel", t("common.cancel"))
                    .disabled(self.busy)
                    .on_press(|_, window, cx| window.close_dialog(cx))
                    .into_any_element(),
            ]))
            .into_any_element()
    }
}
