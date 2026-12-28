// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the main window opens on: the notes, or why they cannot be opened.

use gpui_kit::{
    Context, Entity, FontWeight, Render, Role, TestSupportExt as _, Window, div, prelude::*,
};

use crate::desk::Desk;
use crate::errors::shown;
use crate::hub::{Hub, HubEvent, Stage, hub};
use crate::icons::{Icon, icon};
use crate::look::{s, skin, worded};
use crate::session::Failure;
use crate::text::{fill, t};
use crate::ui::button;
use crate::when;
use crate::workspace::Place;

enum Shown {
    Desk(Entity<Desk>),
    Problem(Failure),
}

pub struct Front {
    shown: Shown,
    /// Where the window was when the notes were locked.
    place: Option<Place>,
}

impl Front {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let hub = hub(cx);
        cx.subscribe_in(&hub, window, |this, _, event, window, cx| {
            if *event == HubEvent::Stage {
                this.follow(window, cx);
            }
        })
        .detach();
        cx.observe_window_activation(window, |_, window, cx| {
            if window.is_window_active() {
                // the time may have run out while the computer slept
                let _ = crate::hub::hub(cx).update(cx, Hub::lock_when_due);
                // and the clock of the system may be another
                when::ask_system(cx);
            }
        })
        .detach();
        let mut front = Self {
            shown: Shown::Problem(Failure::new("locked", "")),
            place: None,
        };
        front.follow(window, cx);
        front
    }

    /// Shows the notes, or why they do not show.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hub = hub(cx);
        let (stage, notes) = (hub.read(cx).stage().clone(), hub.read(cx).notes());
        if let Shown::Desk(desk) = &self.shown {
            if stage == Stage::Open {
                return;
            }
            self.place = Some(desk.read(cx).place(cx));
        }
        self.shown = match (stage, notes) {
            (Stage::Open, Some(notes)) => {
                let place = self.place.take();
                Shown::Desk(cx.new(|cx| Desk::new(notes, place, window, cx)))
            }
            (Stage::Problem(failure), _) => Shown::Problem(failure),
            _ => Shown::Problem(Failure::new("locked", "the notes are locked")),
        };
        cx.notify();
    }

    fn problem(failure: &Failure, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = skin(cx).clone();
        let app = [("app", app_brand::DISPLAY_NAME)];
        // the damages that have a way out say it, and name the folder
        let said = match failure.kind {
            "openElsewhere" => fill("unlock.elsewhereHelp", &app),
            "readOnly" => fill("unlock.readOnlyHelp", &app),
            "vaultDamaged" => t("unlock.damagedHelp"),
            "vaultMissing" => t("unlock.vaultMissingHelp"),
            "notesMissing" => t("unlock.notesMissingHelp"),
            _ => shown(failure, "OPEN").said(),
        };
        let named = ["readOnly", "vaultDamaged", "vaultMissing", "notesMissing"];
        let folder = named
            .contains(&failure.kind)
            .then(|| failure.detail.clone());
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .bg(look.bg)
            .text_color(look.text)
            .font_family(look.font.clone())
            .text_size(s(14.))
            .child(
                div()
                    .id("problem")
                    .test_support()
                    .role(Role::Alert)
                    .aria_label(said.clone())
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(s(16.))
                    .max_w(s(480.))
                    .px(s(24.))
                    .child(
                        div()
                            .text_color(look.warning)
                            .child(icon(Icon::Warning, s(24.))),
                    )
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(said))
                    .children(folder.map(|folder| {
                        div()
                            .font_family(look.code_font.clone())
                            .text_size(s(13.))
                            .text_color(look.muted)
                            .child(folder)
                    }))
                    .child(
                        button("again", t("unlock.retry"))
                            .primary()
                            .on_press(|_, _, cx| hub(cx).update(cx, Hub::start)),
                    ),
            )
    }
}

impl Render for Front {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = match &self.shown {
            Shown::Desk(desk) => desk.clone().into_any_element(),
            Shown::Problem(failure) => Self::problem(&failure.clone(), cx).into_any_element(),
        };
        worded(div(), cx)
            .id("front")
            .size_full()
            // whoever is here keeps the notes open
            .capture_any_mouse_down(|_, _, cx| hub(cx).update(cx, |hub, _| hub.touched()))
            .capture_key_down(|_, _, cx| hub(cx).update(cx, |hub, _| hub.touched()))
            .on_scroll(|_, _, cx| hub(cx).update(cx, |hub, _| hub.touched()))
            .child(shown)
    }
}
