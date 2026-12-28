// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where a font that is downloaded stands, under the setting that picked it.

use gpui_kit::{AnyElement, App, Role, TestSupportExt as _, div, prelude::*};

use super::controls::{error_code, muted};
use crate::errors::shown;
use crate::fonts::{self, Pack, Standing};
use crate::look::{s, skin};
use crate::text::{fill, t};
use crate::ui::button;

/// On its way, or why it did not come and a way to try again. Nothing once
/// it is here.
pub fn font_line(pack: Pack, cx: &App) -> Option<AnyElement> {
    let name = [("font", pack.family)];
    Some(match fonts::standing(pack, cx)? {
        Standing::Here => return None,
        Standing::Loading => {
            let said = fill("settings.fontLoading", &name);
            div()
                .id(pack.family)
                .test_support()
                .role(Role::Status)
                .aria_label(said.clone())
                .child(muted(said, cx))
                .into_any_element()
        }
        Standing::Failed(failure) => {
            let error = shown(&failure, "FONT");
            let said = format!("{} {}", fill("settings.fontFailed", &name), error.reason);
            div()
                .id(pack.family)
                .test_support()
                .role(Role::Alert)
                .aria_label(said.clone())
                .flex()
                .flex_col()
                .items_start()
                .gap(s(8.))
                .child(muted(said, cx).text_color(skin(cx).danger))
                .children(error_code(pack.family, &error, cx))
                .child(
                    button("font-again", t("settings.fontRetry"))
                        .on_press(move |_, _, cx| fonts::again(pack, cx)),
                )
                .into_any_element()
        }
    })
}
