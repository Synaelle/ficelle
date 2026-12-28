// SPDX-License-Identifier: AGPL-3.0-or-later

//! A table as it is read, its merged cells made single ones.

use super::blocks::{Block, Cell, Row, gathered};

/// How many columns and rows a cell takes, and whether it names one.
#[derive(Clone, Copy)]
pub(super) struct Merged {
    pub wide: usize,
    pub tall: usize,
    pub head: bool,
}

/// A table that is open.
#[derive(Default)]
pub(super) struct Table {
    /// Its title, and words that are in no cell.
    pub before: Vec<Block>,
    pub rows: Vec<Row>,
    /// For each column, the row where a cell from above has ended.
    pub ends: Vec<usize>,
    /// Only there to place things on the page.
    pub layout: bool,
}

impl Table {
    /// Adds a row, with an empty cell for each place a merged one takes.
    pub fn add(&mut self, row: Row, spans: &[Merged], spare: &mut usize) {
        let index = self.rows.len();
        let mut cells = Vec::with_capacity(row.cells.len());
        let mut empty = |cells: &mut Vec<Cell>| {
            let some = *spare > 0;
            if some {
                *spare -= 1;
                cells.push(Cell::default());
            }
            some
        };
        for (cell, merged) in row.cells.into_iter().zip(spans) {
            while self.ends.get(cells.len()).is_some_and(|end| *end > index) && empty(&mut cells) {}
            let from = cells.len();
            cells.push(cell);
            for _ in 1..merged.wide {
                empty(&mut cells);
            }
            if merged.tall > 1 {
                self.ends.resize(self.ends.len().max(cells.len()), 0);
                self.ends[from..cells.len()].fill(index + merged.tall);
            }
        }
        self.rows.push(Row {
            head: row.head,
            cells,
        });
    }

    /// The table, or what is in it when it is none.
    pub fn done(self) -> Vec<Block> {
        let mut out = gathered(self.before);
        let cells = || self.rows.iter().flat_map(|row| &row.cells);
        let filled = cells().filter(|cell| !cell.blocks.is_empty()).count();
        let nested = cells().any(|cell| {
            let table = |block: &Block| matches!(block, Block::Table(_));
            cell.blocks.iter().any(table)
        });
        if filled == 0 {
            return out;
        }
        if self.layout || nested || cells().count() == 1 {
            // it only places things on the page, as mails do
            let cells = self.rows.into_iter().flat_map(|row| row.cells);
            out.extend(cells.flat_map(|cell| cell.blocks));
        } else {
            out.push(Block::Table(self.rows));
        }
        out
    }
}
