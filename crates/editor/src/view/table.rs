// SPDX-License-Identifier: AGPL-3.0-or-later

//! How wide the columns of a table are, and how high its lines.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{Pixels, TextRun, Window, font, px};

use super::Editor;
use super::element::images;
use super::layout::{Beside, Fit, inset, inset_right, lay};
use super::pictures::{Sizes, stand};
use crate::row::{Kind, Row};

/// A table laid out. Places are from its top left.
pub(super) struct TableLayout {
    /// The left of each column and its width.
    pub columns: Vec<(Pixels, Pixels)>,
    /// The top of each line and its height.
    pub lines: Vec<(Pixels, Pixels)>,
    /// How far it is set in.
    pub inset: Pixels,
    pub width: Pixels,
}

/// The room a column wants: no less than its longest word, and as much as its
/// longest line.
#[derive(Debug, Clone, Copy)]
struct Wanted {
    least: Pixels,
    most: Pixels,
    /// How high it is with all the room it wants.
    height: Pixels,
}

/// A cell as it was measured, which a key in another one does not change.
struct Cell {
    row: Arc<Row>,
    sizes: Sizes,
    wanted: Wanted,
    /// The width it was laid out in and the height it came to.
    laid: (Pixels, Pixels),
}

impl Cell {
    /// Whether `row` would measure the same.
    fn is(&self, row: &Arc<Row>, sizes: &Sizes) -> bool {
        let header = |row: &Row| matches!(row.kind, Kind::Cell { line: 0, .. });
        self.sizes == *sizes
            && (Arc::ptr_eq(&self.row, row)
                || header(&self.row) == header(row) && self.row.rich == row.rich)
    }
}

/// A table kept with what it was laid out from.
struct Kept {
    /// The row of its first cell.
    first: usize,
    layout: Rc<TableLayout>,
    cells: Vec<Cell>,
}

/// The tables laid out for the note at a version and a width, and those of
/// the version before, for what did not change in them.
#[derive(Default)]
pub(super) struct Tables {
    of: (usize, Pixels),
    now: Vec<Kept>,
    before: Vec<Kept>,
}

impl Tables {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// The table whose first cell is in row `first`, when it is laid out.
    pub fn laid(&self, first: usize) -> Option<&Rc<TableLayout>> {
        let kept = self.now.iter().find(|kept| kept.first == first)?;
        Some(&kept.layout)
    }

    /// Something in one of them has another size.
    pub fn look_again(&mut self) {
        if !self.now.is_empty() {
            self.before = std::mem::take(&mut self.now);
        }
    }

    /// The same for the one whose first cell is in row `first`.
    pub fn lay_again(&mut self, first: usize) {
        if let Some(index) = self.now.iter().position(|kept| kept.first == first) {
            self.before.push(self.now.swap_remove(index));
        }
    }

    /// What is left of the table that is now in row `first`, its first cell
    /// `cell`.
    fn take(&mut self, first: usize, cell: &Arc<Row>) -> Option<Kept> {
        let own = |kept: &Kept| {
            kept.cells
                .first()
                .is_some_and(|c| Arc::ptr_eq(&c.row, cell))
        };
        let index = self
            .before
            .iter()
            .position(own)
            .or_else(|| self.before.iter().position(|kept| kept.first == first))?;
        Some(self.before.swap_remove(index))
    }
}

impl Editor {
    /// The table whose first cell is in row `first`.
    pub(super) fn table(
        &mut self,
        first: usize,
        width: Pixels,
        window: &mut Window,
    ) -> Rc<TableLayout> {
        let of = (self.editing.version(), width);
        if self.tables.of != of {
            self.tables.of = of;
            self.tables.look_again();
        }
        if let Some(table) = self.tables.laid(first) {
            return table.clone();
        }
        let kept = self.lay_table(first, width, window);
        let table = kept.layout.clone();
        self.tables.now.push(kept);
        table
    }

    fn lay_table(&mut self, first: usize, width: Pixels, window: &mut Window) -> Kept {
        let unit = self.look.size;
        let row = self.editing.document().row(first).clone();
        let old = self.tables.take(first, &row);
        let old = old.map_or_else(Vec::new, |kept| kept.cells);
        let count = row.grid.as_ref().map_or(1, |grid| grid.columns.len());
        let lines = row.grid.as_ref().map_or(1, |grid| grid.lines);
        let set_in = unit * row.levels.iter().map(inset).sum::<f32>();
        let right = unit * row.levels.iter().map(inset_right).sum::<f32>();
        let room = (width - set_in - right).max(unit * 4.);
        let mut wanted: Vec<_> = (0..count)
            .map(|_| Wanted {
                least: unit * 1.6,
                most: unit * 1.6,
                height: px(0.),
            })
            .collect();
        let mut old = old.into_iter();
        let mut cells: Vec<_> = (0..count * lines)
            .map(|index| {
                let row = self.editing.document().row(first + index).clone();
                let sizes = self.sizes(&row);
                match old.next().filter(|cell| cell.is(&row, &sizes)) {
                    Some(cell) => Cell { row, ..cell },
                    None => Cell {
                        wanted: self.wanted(&row, window),
                        laid: (px(0.), px(0.)),
                        row,
                        sizes,
                    },
                }
            })
            .collect();
        for (index, cell) in cells.iter().enumerate() {
            let column = &mut wanted[index % count];
            column.least = column.least.max(cell.wanted.least);
            column.most = column.most.max(cell.wanted.most);
        }
        let mut left = px(0.);
        let columns: Vec<_> = share(&wanted, room)
            .into_iter()
            .map(|width| {
                let at = left;
                left += width;
                (at, width)
            })
            .collect();
        let mut top = px(0.);
        let lines = (0..lines)
            .map(|line| {
                let mut height = px(0.);
                for (column, (_, width)) in columns.iter().enumerate() {
                    let index = line * count + column;
                    let wanted = cells[index].wanted;
                    if wanted.most <= *width {
                        // none of its lines wraps, whatever the width
                        cells[index].laid = (*width, wanted.height);
                    } else if cells[index].laid.0 != *width {
                        let cell = self.layout(first + index, *width, window);
                        cells[index].laid = (*width, cell.height);
                    }
                    height = height.max(cells[index].laid.1);
                }
                let at = top;
                top += height;
                (at, height)
            })
            .collect();
        let layout = TableLayout {
            columns,
            lines,
            inset: set_in,
            width: left,
        };
        Kept {
            first,
            layout: Rc::new(layout),
            cells,
        }
    }

    fn wanted(&self, row: &Arc<Row>, window: &mut Window) -> Wanted {
        const WIDE: Pixels = px(100_000.);
        let fit = Fit {
            width: WIDE,
            beside: Beside::default(),
            sizes: self.sizes(row),
            gutter: px(0.),
        };
        let side = self.look.size;
        let whole = lay(row, &fit, &self.look, None, window);
        let text = row.rich.said();
        let longest = text
            .split_whitespace()
            .max_by_key(|word| word.chars().count())
            .unwrap_or_default();
        let run = TextRun {
            len: longest.len(),
            font: font(self.look.font.clone()).bold(),
            color: self.look.text,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let word = window.text_system().shape_line(
            longest.to_owned().into(),
            self.look.size,
            &[run],
            None,
        );
        // a word may be cut before the table is wider than the note
        let least = word.width().min(self.look.size * 14.);
        // nor does a picture get smaller than it is asked to be before that
        let sizes = self.sizes(row);
        let least = images(row)
            .enumerate()
            .map(|(index, (_, image))| {
                stand(image, sizes.get(index), self.look.size * 14., &self.look)
                    .size
                    .width
            })
            .fold(least, Pixels::max);
        // a hair more, so that it does not wrap for a rounding
        Wanted {
            least: least + side + px(1.),
            most: whole.wide + side + px(1.),
            height: whole.height,
        }
    }
}

/// Shares `room` between the columns: all of it, and more only when their
/// longest words need it.
fn share(wanted: &[Wanted], room: Pixels) -> Vec<Pixels> {
    let sum = |of: fn(&Wanted) -> Pixels| wanted.iter().map(of).fold(px(0.), |a, b| a + b);
    let most = sum(|column| column.most);
    let least = sum(|column| column.least.min(column.most));
    wanted
        .iter()
        .map(|column| {
            let own = column.least.min(column.most);
            if most <= room {
                column.most + (room - most) * (column.most / most)
            } else if least >= room {
                own
            } else {
                own + (room - least) * ((column.most - own) / (most - least))
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_share_the_room() {
        let columns = |sizes: &[(f32, f32)], room: f32| -> Vec<f32> {
            let wanted: Vec<_> = sizes
                .iter()
                .map(|(least, most)| Wanted {
                    least: px(*least),
                    most: px(*most),
                    height: px(0.),
                })
                .collect();
            share(&wanted, px(room))
                .into_iter()
                .map(f32::from)
                .collect()
        };
        assert_eq!(columns(&[(10., 20.), (10., 60.)], 160.), [40., 120.]);
        assert_eq!(columns(&[(10., 20.), (10., 90.)], 65.), [15., 50.]);
        assert_eq!(columns(&[(50., 60.), (50., 90.)], 65.), [50., 50.]);
    }
}
