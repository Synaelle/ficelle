// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the main window opens on: the notes, the lock screen, or why the
//! notes cannot be opened.

use gpui_kit::component::WindowExt;
use gpui_kit::{
    Context, Entity, FontWeight, Render, Role, TestSupportExt as _, Window, div, prelude::*,
};

use crate::desk::Desk;
use crate::encrypting::{Done, Encrypting};
use crate::errors::shown;
use crate::hub::{Hub, HubEvent, Stage, hub, watched};
use crate::icons::{Icon, icon};
use crate::lock_screen::LockScreen;
use crate::look::{s, skin};
use crate::menus;
use crate::session::Failure;
use crate::settings_window::controls::error_code;
use crate::text::{fill, t};
use crate::ui::button;
use crate::updates::{Updates, updates};
use crate::when;
use crate::workspace::Place;

enum Shown {
    Desk(Entity<Desk>),
    Problem(Failure),
    Locked(Entity<LockScreen>),
    /// Notes from an old version get a password first.
    Setup(Entity<Encrypting>),
}

/// What stops the app before any key is asked for. Each says what to do.
const PROBLEMS: [&str; 5] = [
    "openElsewhere",
    "readOnly",
    "vaultDamaged",
    "vaultMissing",
    "notesMissing",
];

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
                updates(cx).update(cx, Updates::back);
                crate::sync::state::came_back(cx);
            }
        })
        .detach();
        // the desk has more to ask, and takes its place
        window.on_window_should_close(cx, |_, cx| !crate::hub::hub(cx).read(cx).held());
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
            // nothing of the notes stays over the lock screen
            menus::close(window, cx);
            window.close_all_dialogs(cx);
        }
        self.shown = match (stage, notes) {
            (Stage::Open, Some(notes)) => {
                let place = self.place.take();
                Shown::Desk(cx.new(|cx| Desk::new(notes, place, window, cx)))
            }
            (Stage::Problem(failure), _) if PROBLEMS.contains(&failure.kind) => {
                Shown::Problem(failure)
            }
            (Stage::Problem(failure), None) => Shown::Problem(failure),
            (Stage::Problem(failure), _) => {
                Shown::Locked(cx.new(|cx| LockScreen::new(Some(failure), window, cx)))
            }
            (Stage::NeedsPassword, _) => {
                let setup = cx.new(|cx| Encrypting::first_password(window, cx));
                let own = hub.clone();
                cx.subscribe(&setup, move |_, _, _: &Done, cx| {
                    own.update(cx, Hub::opened);
                })
                .detach();
                Shown::Setup(setup)
            }
            _ => Shown::Locked(cx.new(|cx| LockScreen::new(None, window, cx))),
        };
        cx.notify();
    }

    fn problem(failure: &Failure, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = skin(cx).clone();
        let app = [("app", app_brand::DISPLAY_NAME)];
        let error = shown(failure, "START");
        // the damages that have a way out say it, and name the folder
        let said = match failure.kind {
            "openElsewhere" => fill("unlock.elsewhereHelp", &app),
            "readOnly" => fill("unlock.readOnlyHelp", &app),
            "vaultDamaged" => t("unlock.damagedHelp"),
            "vaultMissing" => t("unlock.vaultMissingHelp"),
            "notesMissing" => t("unlock.notesMissingHelp"),
            _ => error.reason.clone(),
        };
        let elsewhere = failure.kind == "openElsewhere";
        let title = if elsewhere {
            fill("unlock.elsewhereTitle", &app)
        } else {
            t("unlock.failedTitle")
        };
        let name = format!("{title}. {said}");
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
                    .aria_label(name)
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
                    .child(
                        div()
                            .text_size(s(20.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(said)
                    .children(folder.map(|folder| {
                        div()
                            .font_family(look.code_font.clone())
                            .text_size(s(13.))
                            .text_color(look.muted)
                            .child(folder)
                    }))
                    .children(
                        (!elsewhere)
                            .then(|| error_code("problem-code", &error, cx))
                            .flatten(),
                    )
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
            Shown::Locked(screen) => screen.clone().into_any_element(),
            Shown::Setup(setup) => setup.clone().into_any_element(),
        };
        div()
            .id("front")
            .size_full()
            // whoever is here keeps the notes open
            .child(watched())
            .child(shown)
    }
}
