// SPDX-License-Identifier: AGPL-3.0-or-later

//! What stands around the words and scrolls with them: the app's own views
//! above the first row and under the last one, and where the note is scrolled.

use gpui::prelude::*;
use gpui::{
    AnyElement, AnyView, App, AvailableSpace, Bounds, ContentMask, Context, CursorStyle, Entity,
    Pixels, Point, Window, div, px, size,
};

use super::Editor;
use super::element::MARGIN;
use crate::edit::Editing;
use crate::row::Kind;

/// The views of the app that scroll with the note, and how high they are.
#[derive(Default)]
pub(super) struct Room {
    head: Option<AnyView>,
    foot: Option<AnyView>,
    above: Pixels,
    below: Pixels,
    /// The caret came to the first line from below: the head must be in sight
    /// too.
    pub whole_head: bool,
}

/// The head and the foot laid out for a frame, each with its height.
#[derive(Default)]
pub(super) struct Ends {
    head: Option<(AnyElement, Pixels)>,
    foot: Option<(AnyElement, Pixels)>,
}

impl Ends {
    /// Lays them out as wide as the words. Not while the editor is held: they
    /// may read it.
    pub fn lay(
        editor: &Entity<Editor>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let own = editor.read(cx);
        let (_, width) = own.column(bounds);
        let (head, foot) = (own.room.head.clone(), own.room.foot.clone());
        let mut lay = |view: Option<AnyView>, id: &'static str| {
            let mut element = div()
                .id(id)
                .w(width)
                // a press there is not one in the note
                .block_mouse_except_scroll()
                .cursor(CursorStyle::Arrow)
                .child(view?)
                .into_any_element();
            let room = size(AvailableSpace::Definite(width), AvailableSpace::MinContent);
            let height = element.layout_as_root(room, window, cx).height;
            Some((element, height))
        };
        Self {
            head: lay(head, "head"),
            foot: lay(foot, "foot"),
        }
    }

    pub fn heights(&self) -> (Pixels, Pixels) {
        let height = |end: &Option<(AnyElement, Pixels)>| {
            end.as_ref().map_or(Pixels::ZERO, |(_, height)| *height)
        };
        (height(&self.head), height(&self.foot))
    }

    /// Puts them at their places in the frame. One that is out of sight is
    /// there too: a field in it keeps its keys.
    pub fn place(
        &mut self,
        (head, foot): (Point<Pixels>, Point<Pixels>),
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for (end, at) in [(&mut self.head, head), (&mut self.foot, foot)] {
                if let Some((element, _)) = end {
                    element.prepaint_at(at, window, cx);
                }
            }
        });
    }

    pub fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for (element, _) in [&mut self.head, &mut self.foot].into_iter().flatten() {
                element.paint(window, cx);
            }
        });
    }
}

impl Editor {
    /// Puts a view above the first row, as wide as the lines. It scrolls with
    /// the note.
    pub fn set_head(&mut self, head: Option<AnyView>, cx: &mut Context<Self>) {
        if self.room.head != head {
            self.room.head = head;
            cx.notify();
        }
    }

    /// Puts a view under the last row.
    pub fn set_foot(&mut self, foot: Option<AnyView>, cx: &mut Context<Self>) {
        if self.room.foot != foot {
            self.room.foot = foot;
            cx.notify();
        }
    }

    /// Where the note is scrolled: the row at the top, and how much of it is
    /// above the edge. For [`Self::go_to_place`].
    #[must_use]
    pub fn scroll_place(&self) -> (usize, Pixels) {
        self.top
    }

    /// Scrolls the note to where it was, or to its end when it has fewer rows
    /// now.
    pub fn go_to_place(&mut self, (row, past): (usize, Pixels), cx: &mut Context<Self>) {
        let last = self.editing.document().len() - 1;
        self.top = if row > last {
            (last, Pixels::ZERO)
        } else {
            (row, past.max(Pixels::ZERO))
        };
        self.scrolled = Pixels::ZERO;
        self.reveal = false;
        self.show = None;
        cx.notify();
    }

    /// Gives the keyboard to the note, the caret at its start.
    pub fn focus_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.go(crate::edit::Step::Start, false, cx);
    }

    /// Gives the keyboard to the note, the caret on an empty line at its end.
    pub fn write_at_end(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.change(cx, Editing::write_at_end);
    }

    /// The left of the lines and their width.
    pub(super) fn column(&self, bounds: Bounds<Pixels>) -> (Pixels, Pixels) {
        let unit = self.look.size;
        let margin = unit * MARGIN;
        let room = bounds.size.width;
        let width = self.look.measure.width(room, margin).max(unit * 8.);
        let left = bounds.left() + ((room - width) / 2.).max(margin);
        (left, width)
    }

    pub(super) fn set_ends(&mut self, (above, below): (Pixels, Pixels)) {
        (self.room.above, self.room.below) = (above, below);
    }

    pub(super) fn has_head(&self) -> bool {
        self.room.head.is_some()
    }

    /// The room over the first row: the head, or the note's own margin.
    pub(super) fn over_first(&self) -> Pixels {
        if self.has_head() {
            self.room.above
        } else {
            self.look.size * (MARGIN / 2.)
        }
    }

    /// The room under the last row.
    pub(super) fn under_last(&self) -> Pixels {
        if self.room.foot.is_some() {
            self.room.below
        } else {
            px(0.)
        }
    }

    /// The last row that can be at the top: of a line of cells, the first.
    pub(super) fn last_top(&self) -> usize {
        let document = self.editing.document();
        let last = document.len() - 1;
        match document.row(last).kind {
            Kind::Cell { column, .. } => last - column,
            _ => last,
        }
    }
}
