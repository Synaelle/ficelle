// SPDX-License-Identifier: AGPL-3.0-or-later

//! The bar over a picture that is selected: where it stands in the text.

use gpui::prelude::*;
use gpui::{
    AnyElement, App, BorderStyle, Bounds, Context, Corners, Edges, Pixels, Point, Role,
    SharedString, TransformationMatrix, Window, accesskit, div, point, px, quad, size,
};

use super::Editor;
use crate::rich::Wrap;
use crate::view::frame::Frame;
use crate::view::overlay::Texts;

/// A button: what it does, its name, and its icon with the name that is kept
/// under.
struct Button {
    wrap: Wrap,
    name: fn(&Texts) -> &SharedString,
    path: &'static str,
    icon: &'static [u8],
}

macro_rules! icon {
    ($name:literal) => {
        include_bytes!(concat!(
            "../../../../../apps/client/src/lib/icons/lucide/",
            $name,
            ".svg"
        ))
    };
}

const BUTTONS: [Button; 5] = [
    Button {
        wrap: Wrap::Inline,
        name: |texts| &texts.in_text,
        path: "editor/text-wrap.svg",
        icon: icon!("text-wrap"),
    },
    Button {
        wrap: Wrap::Left,
        name: |texts| &texts.wrap_left,
        path: "editor/align-left.svg",
        icon: icon!("align-left"),
    },
    Button {
        wrap: Wrap::Right,
        name: |texts| &texts.wrap_right,
        path: "editor/align-right.svg",
        icon: icon!("align-right"),
    },
    Button {
        wrap: Wrap::Center,
        name: |texts| &texts.centered,
        path: "editor/align-center.svg",
        icon: icon!("align-center"),
    },
    Button {
        wrap: Wrap::Full,
        name: |texts| &texts.full_width,
        path: "editor/stretch-horizontal.svg",
        icon: icon!("stretch-horizontal"),
    },
];

/// The bar where it is on screen.
pub(super) struct LayoutBar {
    pub bounds: Bounds<Pixels>,
    /// The layout the picture has.
    now: Wrap,
    buttons: [Bounds<Pixels>; BUTTONS.len()],
}

impl LayoutBar {
    pub fn button_at(&self, position: Point<Pixels>) -> Option<Wrap> {
        let at = self
            .buttons
            .iter()
            .position(|own| own.contains(&position))?;
        Some(BUTTONS[at].wrap)
    }
}

impl Editor {
    /// The bar of the picture selected alone: over it, or where there is no
    /// room inside its top. `None` while the picture is held.
    pub(super) fn layout_bar(&self, frame: &Frame) -> Option<LayoutBar> {
        let drawn = self.picked(frame).filter(|_| self.held.is_none())?;
        if !frame.seen(drawn.at.row).intersects(&drawn.bounds) {
            return None;
        }
        // the design's own pixels
        let dot = self.look.size / 16.;
        let own = size(dot * 174., dot * 38.);
        let right = frame.left + frame.width - own.width;
        let left = drawn.bounds.left().min(right).max(frame.left);
        let edge = frame.bounds.top();
        let over = drawn.bounds.top() - dot * 44.;
        let top = if over >= edge {
            over
        } else if drawn.bounds.size.height < dot * 110. {
            // inside a small one it would cover its handles
            drawn.bounds.bottom() + dot * 6.
        } else {
            drawn.bounds.top().max(edge) + dot * 8.
        };
        let origin = point(left, top);
        let mut at = origin + point(dot * 3., dot * 3.);
        let buttons = [(); BUTTONS.len()].map(|()| {
            let button = Bounds::new(at, size(dot * 32., dot * 32.));
            at.x += dot * 34.;
            button
        });
        Some(LayoutBar {
            bounds: Bounds::new(origin, own),
            now: drawn.image.wrap,
            buttons,
        })
    }

    pub(super) fn draw_bar(&self, bar: &LayoutBar, window: &mut Window, cx: &App) {
        let look = &self.look;
        window.paint_quad(quad(
            bar.bounds,
            Corners::all(look.size / 2.),
            look.code,
            Edges::all(px(1.)),
            look.line,
            BorderStyle::Solid,
        ));
        for (button, bounds) in BUTTONS.iter().zip(&bar.buttons) {
            let color = if button.wrap == bar.now {
                look.link
            } else if self.under == super::Under::Bar(Some(button.wrap)) {
                look.text
            } else {
                look.muted
            };
            // one that cannot be drawn still has its name and does its work
            let _ = window.paint_svg(
                Bounds::centered_at(bounds.center(), size(look.size, look.size)),
                button.path.into(),
                Some(button.icon),
                TransformationMatrix::unit(),
                color,
                cx,
            );
        }
    }

    /// The buttons for who does not see them: nothing is drawn, they are
    /// where the ones of the last frame are.
    pub(in crate::view) fn named_buttons(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let frame = self.frame.as_ref()?;
        let bar = self.layout_bar(frame)?;
        let place = |own: Bounds<Pixels>, inside: Point<Pixels>| {
            let at = own.origin - inside;
            div()
                .absolute()
                .left(at.x)
                .top(at.y)
                .w(own.size.width)
                .h(own.size.height)
        };
        let buttons = BUTTONS.iter().zip(bar.buttons).map(|(button, bounds)| {
            let wrap = button.wrap;
            let editor = cx.entity();
            place(bounds, bar.bounds.origin)
                .id(button.path)
                .role(Role::Button)
                .aria_label((button.name)(&self.texts).clone())
                .aria_toggled((wrap == bar.now).into())
                .on_a11y_action(accesskit::Action::Click, move |_, _, cx| {
                    editor.update(cx, |editor, cx| editor.set_wrap(wrap, cx));
                })
        });
        let toolbar = place(bar.bounds, frame.bounds.origin)
            .id("image-layout")
            .role(Role::Toolbar)
            .aria_label(self.texts.image.clone())
            .children(buttons);
        Some(toolbar.into_any_element())
    }
}
