// SPDX-License-Identifier: AGPL-3.0-or-later

//! What was drawn last, to tell what is under the pointer.

use std::rc::Rc;

use gpui::{Bounds, Pixels, Point, point, px, size};

use super::layout::RowLayout;
use super::table::TableLayout;
use crate::document::Place;
use crate::rich::Image;
use crate::row::Kind;

/// The bar that shows how far down the note is.
pub(super) struct Bar {
    /// All the way it can go.
    pub track: Bounds<Pixels>,
    pub thumb: Bounds<Pixels>,
}

impl Bar {
    /// Whether `position` is on the bar's side of the window.
    pub fn at(&self, position: Point<Pixels>) -> bool {
        position.x >= self.track.left() - self.track.size.width && self.track.bottom() > position.y
    }

    /// How far down the note the bar is with its top at `y`, from 0 to 1.
    pub fn part(&self, y: Pixels) -> f32 {
        let free = self.track.size.height - self.thumb.size.height;
        ((y - self.track.top()) / free.max(px(1.))).clamp(0., 1.)
    }
}

/// A row and where it is on screen.
pub(super) struct Drawn {
    pub index: usize,
    /// All of its place, a cell's in its table.
    pub bounds: Bounds<Pixels>,
    /// The top left of its words.
    pub words: Point<Pixels>,
    pub layout: Rc<RowLayout>,
}

/// A table and where it is on screen.
pub(super) struct DrawnTable {
    /// The row of its first cell.
    pub first: usize,
    pub origin: Point<Pixels>,
    pub layout: Rc<TableLayout>,
    /// The lines of it that are in sight.
    pub lines: std::ops::Range<usize>,
    /// Where it is seen, when it is wider than the note.
    pub seen: Bounds<Pixels>,
}

/// A picture and where it is on screen.
pub(super) struct DrawnPicture {
    pub at: Place,
    pub image: Image,
    pub bounds: Bounds<Pixels>,
    /// The widest it can be.
    pub room: Pixels,
}

/// What was drawn, in the window's own places.
pub(super) struct Frame {
    /// The version of the note it shows.
    pub version: usize,
    pub bounds: Bounds<Pixels>,
    pub left: Pixels,
    /// The room rows are laid out in.
    pub width: Pixels,
    pub unit: Pixels,
    pub rows: Vec<Drawn>,
    pub tables: Vec<DrawnTable>,
    pub pictures: Vec<DrawnPicture>,
    pub bar: Option<Bar>,
    /// The top left of the head and of the foot, out of sight or not.
    pub ends: (Point<Pixels>, Point<Pixels>),
    /// The top and the bottom of the room between them.
    pub words: (Pixels, Pixels),
}

impl Frame {
    /// Whether `position` is on the note, not on its head nor its foot.
    pub fn over_note(&self, position: Point<Pixels>) -> bool {
        self.bounds.contains(&position) && position.y >= self.words.0 && position.y < self.words.1
    }

    /// Whether `position` is on its rows or under them, not beside them.
    pub fn over_column(&self, position: Point<Pixels>) -> bool {
        let across = self.left..self.left + self.width;
        self.over_note(position) && across.contains(&position.x)
    }

    /// The row at `position`, a cell by how far right it is.
    pub fn at(&self, position: Point<Pixels>) -> Option<&Drawn> {
        let past = self
            .rows
            .partition_point(|drawn| drawn.bounds.top() <= position.y);
        let mut index = past.saturating_sub(1);
        while index > 0 {
            let (own, before) = (self.rows.get(index)?, &self.rows[index - 1]);
            let line = |drawn: &Drawn| match drawn.layout.row.kind {
                Kind::Cell { line, column } => Some((line, column)),
                _ => None,
            };
            let beside = match (line(own), line(before)) {
                (Some((line, column)), Some((above, _))) => {
                    line == above && column > 0 && own.bounds.left() > position.x
                }
                _ => false,
            };
            if !beside {
                break;
            }
            index -= 1;
        }
        self.rows.get(index)
    }

    pub fn row(&self, index: usize) -> Option<&Drawn> {
        self.rows.iter().find(|drawn| drawn.index == index)
    }

    /// The place closest to `position`.
    pub fn place(&self, position: Point<Pixels>) -> Place {
        self.at(position)
            .map_or_else(Place::default, |drawn| Place {
                row: drawn.index,
                at: drawn.layout.closest(position - drawn.words),
            })
    }

    /// The character under `position`, and whether it is over words at all.
    pub fn exact(&self, position: Point<Pixels>) -> Option<(Place, bool)> {
        let drawn = self.at(position)?;
        let inside = position - drawn.words;
        let half = point(self.unit / 4., px(0.));
        let place = Place {
            row: drawn.index,
            at: drawn.layout.closest(inside - half),
        };
        Some((place, drawn.layout.over(inside)))
    }

    /// Whether `position` is under the last row.
    pub fn under(&self, position: Point<Pixels>) -> bool {
        self.rows
            .last()
            .is_some_and(|drawn| position.y > drawn.bounds.bottom())
    }

    /// The row whose checkbox is at `position`.
    pub fn checkbox(&self, position: Point<Pixels>) -> Option<usize> {
        let drawn = self.at(position)?;
        let item = drawn.layout.row.item()?;
        let own = item.first && item.task.is_some() && !drawn.layout.row.kind.cell();
        // the finger's room of a checkbox is all of its place
        let to = drawn.words.x;
        let from = to - self.unit * super::layout::inset(&crate::row::Level::Item(item.clone()));
        let line = position.y < drawn.words.y + drawn.layout.line_height;
        (own && line && position.x >= from && position.x < to).then_some(drawn.index)
    }

    /// Where the name of the language of the block of code in `drawn` is.
    pub fn language(&self, drawn: &Drawn) -> Bounds<Pixels> {
        let wide = self.unit * 8.;
        let corner = drawn.bounds.top_right();
        Bounds::new(
            corner - point(wide + self.unit * 0.375, self.unit * -0.375),
            size(wide, self.unit * 1.375),
        )
    }

    /// The block of code whose language is at `position`.
    pub fn language_at(&self, position: Point<Pixels>) -> Option<&Drawn> {
        self.at(position).filter(|drawn| {
            drawn.layout.row.kind == Kind::Code && self.language(drawn).contains(&position)
        })
    }

    /// The picture at `position`, the one on top.
    pub fn picture(&self, position: Point<Pixels>) -> Option<&DrawnPicture> {
        self.pictures
            .iter()
            .rev()
            .find(|drawn| drawn.bounds.contains(&position))
    }

    /// Where what is in `row` is seen: a table wider than the note is cut off
    /// at its sides.
    pub fn seen(&self, row: usize) -> Bounds<Pixels> {
        let cell = self.row(row).filter(|drawn| drawn.layout.row.kind.cell());
        cell.and_then(|_| self.tables.iter().rev().find(|table| table.first <= row))
            .map_or(self.bounds, |table| table.seen)
    }

    /// Where the caret at `place` is.
    pub fn caret(&self, place: Place) -> Option<Bounds<Pixels>> {
        let drawn = self.row(place.row)?;
        let (at, line) = drawn.layout.caret(place.at);
        let tall = drawn.layout.size * 1.25;
        let width = (self.unit / 16.).max(px(1.));
        Some(Bounds::new(
            drawn.words + at + point(px(0.), (line - tall) / 2.),
            size(width, tall),
        ))
    }
}
