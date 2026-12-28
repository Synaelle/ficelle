// SPDX-License-Identifier: AGPL-3.0-or-later

//! The caret: where it is drawn while it glides to where it is.

use std::cell::RefCell;
use std::time::Instant;

use gpui::{Bounds, Pixels, Window, fill, px};

use super::Editor;
use super::frame::Frame;
use crate::spring::Spring;

/// The caret on its way.
pub(super) struct Glide {
    spring: Spring,
    /// The top of its line, and when it was last moved.
    top: Pixels,
    at: Instant,
    /// It went right because something was typed: the letters it has not
    /// reached yet are covered.
    typed: bool,
}

/// Kept from one frame to the next, moved on while drawing.
pub(super) type Gliding = RefCell<Option<Glide>>;

impl Editor {
    /// Where the caret is drawn now: it glides along a line, and jumps
    /// anywhere else.
    pub(super) fn caret_now(&self, frame: &Frame, window: &mut Window) -> Option<Bounds<Pixels>> {
        let selection = self.editing.selection();
        let caret = frame.caret(selection.head)?;
        let mut gliding = self.gliding.borrow_mut();
        let still = !self.smooth || !selection.is_caret() || self.marked.is_some();
        let to = f32::from(caret.left());
        let near = |glide: &Glide| {
            (glide.top - caret.top()).abs() < caret.size.height / 2.
                && (px(glide.spring.at()) - caret.left()).abs() < frame.width / 3.
        };
        let Some(glide) = gliding.as_mut().filter(|glide| !still && near(glide)) else {
            *gliding = Some(Glide {
                spring: Spring::new(to),
                top: caret.top(),
                at: Instant::now(),
                typed: false,
            });
            return Some(caret);
        };
        let now = Instant::now();
        let seconds = now.duration_since(glide.at).as_secs_f32();
        if glide.spring.at_rest() {
            // the time it stood still is not a part of its way
            glide.spring.retarget(to);
            glide.typed = self.typed && to > glide.spring.at();
        } else {
            glide.spring.retarget(to);
            glide.spring.step(seconds);
        }
        glide.at = now;
        glide.top = caret.top();
        let x = px(glide.spring.at());
        if !glide.spring.at_rest() {
            window.request_animation_frame();
        }
        if glide.typed && x < caret.left() {
            let ahead = Bounds::from_corners(
                gpui::point(x, caret.top()),
                gpui::point(caret.left(), caret.bottom()),
            );
            if let Some(behind) = self.behind(frame) {
                window.paint_quad(fill(ahead, behind));
            }
        }
        Some(Bounds::new(gpui::point(x, caret.top()), caret.size))
    }

    /// The colour behind the caret, when it is a flat one.
    fn behind(&self, frame: &Frame) -> Option<gpui::Hsla> {
        use crate::row::{Kind, Level};
        let row = &frame.row(self.editing.selection().head.row)?.layout.row;
        if row
            .levels
            .iter()
            .any(|level| matches!(level, Level::Callout(_)))
        {
            return None;
        }
        Some(match row.kind {
            Kind::Code | Kind::Math | Kind::Block => self.look.block,
            Kind::Cell { line: 0, .. } => self.look.code,
            _ => self.look.page,
        })
    }
}
