// SPDX-License-Identifier: AGPL-3.0-or-later

//! The page Data and backups of the settings.

use gpui_kit::{AnyView, App, Context, SharedString, Window, prelude::*};

use super::controls;

struct Page;

pub fn page(_: &mut Window, cx: &mut App) -> AnyView {
    cx.new(|_| Page).into()
}

/// The names of its rows, for the search.
pub fn words(_: &App) -> Vec<SharedString> {
    Vec::new()
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        controls::page("data-page")
    }
}
