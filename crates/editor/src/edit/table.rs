// SPDX-License-Identifier: AGPL-3.0-or-later

//! Tables: from cell to cell, lines and columns added and taken away.

use std::ops::Range;
use std::sync::Arc;

use super::{Act, Editing, Selection};
use crate::document::{Document, Place};
use crate::rich::Rich;
use crate::row::{Align, Grid, Kind, Level};
use crate::write::{Draft, between};

/// Where a line or a column is added to a table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// A line above.
    Above,
    /// A line below.
    Below,
    /// A column on the left.
    Left,
    /// A column on the right.
    Right,
}

/// The cells selected together: the table's rows in the note, the lines and
/// the columns of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cells {
    /// Its first row in the note, up to the one after its last.
    pub table: Range<usize>,
    /// The lines selected.
    pub lines: Range<usize>,
    /// The columns selected.
    pub columns: Range<usize>,
    /// How many columns there are.
    pub wide: usize,
}

impl Cells {
    /// Their rows in the note.
    pub fn rows(&self) -> impl DoubleEndedIterator<Item = usize> + '_ {
        self.lines.clone().flat_map(move |line| {
            self.columns
                .clone()
                .map(move |column| self.table.start + line * self.wide + column)
        })
    }

    /// Whether the cell in `row` is one of them.
    #[must_use]
    pub fn contains(&self, row: usize) -> bool {
        row.checked_sub(self.table.start).is_some_and(|at| {
            self.lines.contains(&(at / self.wide)) && self.columns.contains(&(at % self.wide))
        })
    }

    fn all(&self) -> bool {
        self.columns.len() == self.wide && self.lines.len() * self.wide == self.table.len()
    }
}

/// A table taken apart: how its columns stand and its lines of cells.
struct Parts {
    columns: Vec<Align>,
    lines: Vec<Vec<Draft>>,
}

/// Cells taken out of a table as one of their own.
pub(super) fn write(drafts: Vec<Draft>, cells: &Cells, document: &Document) -> String {
    let columns = document
        .row(cells.table.start)
        .grid
        .as_ref()
        .map_or_default(|grid| grid.columns[cells.columns.clone()].to_vec());
    let wide = columns.len();
    let grid = Arc::new(Grid {
        columns,
        lines: cells.lines.len(),
        ragged: false,
    });
    let mut out = String::new();
    let mut above: Option<Draft> = None;
    for (index, mut draft) in drafts.into_iter().enumerate() {
        draft.kind = Kind::Cell {
            line: index / wide,
            column: index % wide,
        };
        draft.grid = Some(grid.clone());
        draft.levels.clear();
        if let Some(above) = &above {
            out.push_str(&between(above, Some(&draft)));
        }
        out.push_str(&draft.write());
        above = Some(draft);
    }
    out
}

impl Editing {
    /// The place in its table of the cell in `row`.
    fn cell(&self, row: usize) -> Option<(usize, usize, Range<usize>, usize)> {
        let here = self.document.row(row);
        let (Kind::Cell { line, column }, Some(grid)) = (here.kind, &here.grid) else {
            return None;
        };
        let table = self.document.table(row)?;
        Some((line, column, table, grid.columns.len()))
    }

    /// The cells between the caret's and the one where the selection began,
    /// when both are in one table. A single one only with `one`.
    #[must_use]
    pub fn cells(&self, one: bool) -> Option<Cells> {
        let Selection { anchor, head } = self.selection;
        if anchor.row == head.row && !one {
            return None;
        }
        let (line, column, table, wide) = self.cell(head.row)?;
        if !table.contains(&anchor.row) {
            return None;
        }
        let (from, across, ..) = self.cell(anchor.row)?;
        Some(Cells {
            table,
            lines: line.min(from)..line.max(from) + 1,
            columns: column.min(across)..column.max(across) + 1,
            wide,
        })
    }

    /// Empties the cells selected, or takes the table away when all are.
    /// False when what is selected is not cells.
    pub(super) fn erase_cells(&mut self) -> bool {
        let Some(cells) = self.cells(false) else {
            return false;
        };
        if cells.all() {
            let draft = Draft::nothing(self.outside(cells.table.start));
            self.document.redraft(cells.table.clone(), &[draft]);
            self.selection = Selection::caret(Place {
                row: cells.table.start,
                at: 0,
            });
            return true;
        }
        self.empty(cells.rows().rev());
        let first = cells.rows().next().unwrap_or(cells.table.start);
        self.selection = Selection::caret(Place { row: first, at: 0 });
        true
    }

    /// What the table around `row` is in.
    fn outside(&self, row: usize) -> Vec<Level> {
        self.document.draft(row).levels
    }

    /// Takes the words out of cells, the last one first.
    pub(super) fn empty(&mut self, rows: impl Iterator<Item = usize>) {
        for row in rows {
            self.empty_part(row, 0..self.document.row(row).rich.len());
        }
    }

    fn empty_part(&mut self, row: usize, range: Range<usize>) -> Place {
        if range.is_empty() {
            let at = range.start;
            return Place { row, at };
        }
        self.document.rewrite(row, range, &Rich::default())
    }

    /// Takes out what is selected when a table is a part of it: tables whole
    /// in it go, of the others only the words. False when there is none.
    pub(super) fn erase_with_tables(&mut self) -> bool {
        let Range { start, mut end } = self.selection.range();
        if !(start.row..=end.row).any(|row| self.document.row(row).kind.cell()) {
            return false;
        }
        // of the tables only the first and the last can be there in part
        let mut parted = false;
        let mut row = end.row;
        while row > start.row || row == start.row && self.document.row(row).kind.cell() {
            let Some(table) = self.document.table(row) else {
                row -= 1;
                continue;
            };
            let from = (table.start, 0) >= (start.row, start.at);
            let len = self.document.row(table.end - 1).rich.len();
            if from && (end.row, end.at) >= (table.end - 1, len) {
                let count = self.document.len();
                let edge = table.start == start.row || table.end > end.row;
                let blank = Draft::nothing(self.outside(table.start));
                let drafts = if edge { vec![blank] } else { Vec::new() };
                if table.end > end.row {
                    end = Place {
                        row: table.end - 1,
                        at: 0,
                    };
                }
                self.document.redraft(table.clone(), &drafts);
                // the rows are counted again right after
                self.document.grown.clear();
                end.row = (end.row + self.document.len())
                    .saturating_sub(count)
                    .max(start.row);
            } else {
                parted = true;
            }
            if table.start <= start.row {
                break;
            }
            row = table.start - 1;
        }
        self.selection = Selection {
            anchor: start,
            head: self.nearest(end),
        };
        if !parted {
            self.take_out();
            return true;
        }
        let mut row = self.selection.head.row;
        let mut caret = start;
        loop {
            let from = if let Some(table) = self.document.table(row) {
                let first = table.start.max(start.row);
                // of the cells at both ends only what is selected
                for row in (first..=row).rev() {
                    let len = self.document.row(row).rich.len();
                    let from = if row == start.row { start.at } else { 0 };
                    let to = if row == end.row { end.at } else { len };
                    caret = self.empty_part(row, from..to);
                }
                first
            } else {
                let first = (start.row..row)
                    .rev()
                    .find(|row| self.document.row(*row).kind.cell())
                    .map_or(start.row, |cell| cell + 1);
                let from = if first == start.row { start.at } else { 0 };
                let to = if row == end.row {
                    end.at
                } else {
                    self.document.row(row).rich.len()
                };
                self.selection = Selection {
                    anchor: Place {
                        row: first,
                        at: from,
                    },
                    head: Place { row, at: to },
                };
                self.take_out();
                caret = self.selection.head;
                first
            };
            if from == start.row {
                break;
            }
            row = from - 1;
        }
        self.selection = Selection::caret(self.nearest(caret));
        true
    }

    /// Tab and Shift Tab: on to the next cell, its words selected, or a line
    /// more after the last one. False when the caret is in no table.
    pub fn next_cell(&mut self, back: bool) -> bool {
        let row = self.selection.head.row;
        let Some((.., table, _)) = self.cell(row) else {
            return false;
        };
        if back {
            if row > table.start {
                self.select_row(Place {
                    row: row - 1,
                    at: 0,
                });
            }
        } else if row + 1 < table.end {
            self.select_row(Place {
                row: row + 1,
                at: 0,
            });
        } else {
            self.add(Side::Below);
            let first = Place {
                row: table.end,
                at: 0,
            };
            self.select(first, first);
        }
        true
    }

    /// Enter in a cell goes to the one below, on a new line after the last.
    pub(super) fn cell_below(&mut self) -> bool {
        let row = self.selection.head.row;
        let Some((_, _, table, wide)) = self.cell(row) else {
            return false;
        };
        if row + wide >= table.end {
            self.add(Side::Below);
        }
        let below = Place {
            row: row + wide,
            at: usize::MAX,
        };
        self.select(below, below);
        true
    }

    fn parts_of(&self, table: &Range<usize>, wide: usize) -> Parts {
        let rows: Vec<_> = table.clone().map(|row| self.document.draft(row)).collect();
        let grid = self.document.row(table.start).grid.as_ref();
        Parts {
            columns: grid.map_or_default(|grid| grid.columns.clone()),
            lines: rows.chunks(wide).map(<[_]>::to_vec).collect(),
        }
    }

    /// The rows of a table in `levels`.
    fn drafts_of(parts: Parts, levels: &[Level]) -> Vec<Draft> {
        let grid = Arc::new(Grid {
            columns: parts.columns,
            lines: parts.lines.len(),
            ragged: false,
        });
        let mut drafts = Vec::new();
        let mut levels = levels.to_vec();
        for (line, cells) in parts.lines.into_iter().enumerate() {
            for (column, cell) in cells.into_iter().enumerate() {
                drafts.push(Draft {
                    kind: Kind::Cell { line, column },
                    levels: levels.clone(),
                    grid: Some(grid.clone()),
                    ..cell
                });
                super::lists::later(&mut levels);
            }
        }
        drafts
    }

    /// Changes the table at the caret. `change` gives the line and the column
    /// the caret goes to.
    fn remake(
        &mut self,
        change: impl FnOnce(&mut Parts, &Cells) -> Option<(usize, usize)>,
    ) -> bool {
        let Some(cells) = self.cells(true) else {
            return false;
        };
        let mut parts = self.parts_of(&cells.table, cells.wide);
        let Some((line, column)) = change(&mut parts, &cells) else {
            return false;
        };
        let levels = self.outside(cells.table.start);
        let at = self.selection.head.at;
        let wide = parts.columns.len();
        self.act(Act::Other, |this| {
            let drafts = Self::drafts_of(parts, &levels);
            this.document.redraft(cells.table.clone(), &drafts);
            this.selection = Selection::caret(this.nearest(Place {
                row: cells.table.start + line * wide + column,
                at,
            }));
        });
        true
    }

    /// Adds a line or a column beside the cells selected, or the caret's.
    /// Above the header, the new line is the header and the old one a line.
    pub fn add(&mut self, side: Side) -> bool {
        let head = self.selection.head.row;
        let Some((line, column, ..)) = self.cell(head) else {
            return false;
        };
        self.remake(|parts, cells| {
            let wide = parts.columns.len();
            match side {
                Side::Above | Side::Below => {
                    let at = if side == Side::Above {
                        cells.lines.start
                    } else {
                        cells.lines.end
                    };
                    parts
                        .lines
                        .insert(at, vec![Draft::nothing(Vec::new()); wide]);
                    Some((line + usize::from(side == Side::Above), column))
                }
                Side::Left | Side::Right => {
                    let at = if side == Side::Left {
                        cells.columns.start
                    } else {
                        cells.columns.end
                    };
                    parts.columns.insert(at, Align::None);
                    for cells in &mut parts.lines {
                        cells.insert(at, Draft::nothing(Vec::new()));
                    }
                    Some((line, column + usize::from(side == Side::Left)))
                }
            }
        })
    }

    /// Takes away the lines of the cells selected. The line under a header
    /// that goes is the header. All of them, and the table goes.
    pub fn delete_lines(&mut self) -> bool {
        if self
            .cells(true)
            .is_some_and(|cells| cells.lines.len() * cells.wide == cells.table.len())
        {
            return self.delete_table();
        }
        self.remake(|parts, cells| {
            parts.lines.drain(cells.lines.clone());
            let line = cells.lines.start.min(parts.lines.len() - 1);
            Some((line, cells.columns.start))
        })
    }

    /// Takes away the columns of the cells selected. All of them, and the
    /// table goes.
    pub fn delete_columns(&mut self) -> bool {
        if self
            .cells(true)
            .is_some_and(|cells| cells.columns.len() == cells.wide)
        {
            return self.delete_table();
        }
        self.remake(|parts, cells| {
            parts.columns.drain(cells.columns.clone());
            for line in &mut parts.lines {
                line.drain(cells.columns.clone());
            }
            let column = cells.columns.start.min(parts.columns.len() - 1);
            Some((cells.lines.start, column))
        })
    }

    /// Takes the table at the caret away.
    pub fn delete_table(&mut self) -> bool {
        let Some(table) = self.document.table(self.selection.head.row) else {
            return false;
        };
        self.act(Act::Other, |this| {
            let draft = Draft::nothing(this.outside(table.start));
            this.document.redraft(table.clone(), &[draft]);
            this.selection = Selection::caret(Place {
                row: table.start,
                at: 0,
            });
        });
        true
    }

    /// Says how the columns of the cells selected stand.
    pub fn align(&mut self, align: Align) -> bool {
        let head = self.selection.head.row;
        let Some((line, column, ..)) = self.cell(head) else {
            return false;
        };
        self.remake(|parts, cells| {
            parts.columns[cells.columns.clone()].fill(align);
            Some((line, column))
        })
    }

    /// Puts a table of three lines and three columns at the caret: in place of
    /// an empty line, above or under the words of its row, or between them.
    pub fn insert_table(&mut self) {
        let Place { row, at } = self.selection.head;
        let here = self.document.row(row).clone();
        let titled = matches!(here.kind, Kind::Title | Kind::Summary);
        if !here.kind.text() && !titled && here.kind != Kind::Divider {
            return;
        }
        let parts = Parts {
            columns: vec![Align::None; 3],
            lines: vec![vec![Draft::nothing(Vec::new()); 3]; 3],
        };
        // the first line of an item stays its first
        let first = matches!(here.levels.last(), Some(Level::Item(item)) if item.first);
        let len = here.rich.len();
        let own = self.document.draft(row);
        let mut later = own.levels.clone();
        super::lists::later(&mut later);
        let (mut above, mut under) = (Vec::new(), Vec::new());
        if titled || !here.kind.text() || at == len && len > 0 || at == 0 && first {
            above.push(own.clone());
        } else if at == 0 && len > 0 {
            under.push(own.clone());
        } else if len > 0 {
            let mut left = own.clone();
            left.say(&here.rich.slice(0..at));
            above.push(left);
            let mut right = Draft::nothing(later.clone());
            right.say(&here.rich.slice(at..len));
            under.push(right);
        }
        let levels = if above.is_empty() { own.levels } else { later };
        let caret = Place {
            row: row + above.len(),
            at: 0,
        };
        let mut drafts = above;
        drafts.extend(Self::drafts_of(parts, &levels));
        drafts.append(&mut under);
        self.act(Act::Other, |this| {
            this.document.redraft(row..row + 1, &drafts);
            this.selection = Selection::caret(caret);
        });
    }
}
