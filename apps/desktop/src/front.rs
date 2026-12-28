// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the main window opens on: the notes, or why they cannot be opened.

use std::path::PathBuf;

use gpui_kit::{
    Context, Entity, FontWeight, Render, Role, TestSupportExt as _, Window, div, prelude::*,
};

use crate::desk::Desk;
use crate::errors::shown;
use crate::icons::{Icon, icon};
use crate::look::{s, skin};
use crate::session::{self, Failure};
use crate::text::{fill, t};
use crate::ui::button;

enum Shown {
    Desk(Entity<Desk>),
    Problem(Failure),
}

pub struct Front {
    data: Option<PathBuf>,
    shown: Shown,
}

impl Front {
    pub fn new(data: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let shown = Self::open(data.as_ref(), window, cx);
        Self { data, shown }
    }

    fn open(data: Option<&PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Shown {
        let opened = data
            .ok_or_else(|| Failure::new("file", "the system names no folder for the app"))
            .and_then(|data| session::open(data));
        match opened {
            Ok(notes) => Shown::Desk(cx.new(|cx| Desk::new(notes, window, cx))),
            Err(failure) => {
                eprintln!("the notes did not open: {}", failure.detail);
                Shown::Problem(failure)
            }
        }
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
                            .on_press(cx.listener(|this, _, window, cx| {
                                let data = this.data.clone();
                                this.shown = Self::open(data.as_ref(), window, cx);
                                cx.notify();
                            })),
                    ),
            )
    }
}

impl Render for Front {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match &self.shown {
            Shown::Desk(desk) => desk.clone().into_any_element(),
            Shown::Problem(failure) => Self::problem(&failure.clone(), cx).into_any_element(),
        }
    }
}
