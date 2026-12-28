// SPDX-License-Identifier: AGPL-3.0-or-later

//! The button that shows a shortcut and records another. While it records,
//! the keys do nothing else in the app.

use std::rc::Rc;

use gpui_kit::base::A11yDisabledExt as _;
use gpui_kit::{
    AnyElement, App, Context, Entity, FontWeight, Role, SharedString, Subscription,
    TestSupportExt as _, Window, div, prelude::*,
};

use crate::keys;
use crate::look::{s, skin};
use crate::text::t;

type Taken = Rc<dyn Fn(String, &mut Window, &mut App)>;

/// Which shortcut is being recorded on a page, if any.
#[derive(Default)]
pub struct Recorder {
    of: Option<&'static str>,
    heard: Option<Subscription>,
}

impl Recorder {
    pub fn records(&self, name: &str) -> bool {
        self.of == Some(name)
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        self.of = None;
        self.heard = None;
        cx.notify();
    }

    fn start(
        &mut self,
        name: &'static str,
        everywhere: bool,
        taken: Taken,
        cx: &mut Context<Self>,
    ) {
        let this = cx.weak_entity();
        self.of = Some(name);
        self.heard = Some(cx.intercept_keystrokes(move |event, window, cx| {
            cx.stop_propagation();
            let key = &event.keystroke;
            let plain = !key.modifiers.modified();
            if key.key == "escape" && plain {
                let _ = this.update(cx, Self::stop);
                return;
            }
            // anything else is waited past
            if let Some(binding) = keys::recorded(key, everywhere) {
                let _ = this.update(cx, Self::stop);
                taken(binding, window, cx);
            }
        }));
        cx.notify();
    }
}

/// The button for the shortcut `name`, which is `key` now. `everywhere` is
/// one that works in every other app too.
pub fn key_button(
    recorder: &Entity<Recorder>,
    name: &'static str,
    said: &SharedString,
    key: &SharedString,
    everywhere: bool,
    cx: &App,
    taken: impl Fn(String, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let look = skin(cx).clone();
    let records = recorder.read(cx).records(name);
    let shown = if records {
        t("settings.pressKeys")
    } else {
        key.clone()
    };
    let taken: Taken = Rc::new(taken);
    let (own, left) = (recorder.clone(), recorder.clone());
    div()
        .id(name)
        .test_support()
        .role(Role::Button)
        .aria_label(format!("{said}, {shown}"))
        .tab_index(0)
        .flex()
        .items_center()
        .justify_center()
        .h(s(36.))
        .min_w(s(130.))
        .px(s(12.))
        .rounded(s(4.))
        .border_1()
        .border_color(if records {
            look.accent
        } else {
            look.control_edge
        })
        .bg(look.control)
        .font_weight(FontWeight::SEMIBOLD)
        .cursor_pointer()
        .hover(|this| this.bg(look.control_hover))
        .focus_visible(|this| this.border_color(look.accent))
        .on_click(move |_, _, cx| {
            let taken = taken.clone();
            own.update(cx, |this, cx| this.start(name, everywhere, taken, cx));
        })
        .when(records, |this| {
            this.on_mouse_down_out(move |_, _, cx| left.update(cx, Recorder::stop))
        })
        .child(shown)
        .a11y_disabled(false)
        .into_any_element()
}
