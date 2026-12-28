// SPDX-License-Identifier: AGPL-3.0-or-later

//! A note open in the editor: its Markdown and the rows it reads as.

use std::ops::Range;
use std::sync::Arc;

use crate::parse::{Block, blocks, inset};
use crate::rich::{Rich, Style};
use crate::row::{Kind, Level, Row};
use crate::write::{Draft, between, inline, later, words};

/// A place in the note: between two characters of a row.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    /// The row, from the top.
    pub row: usize,
    /// Bytes of the row's words before it.
    pub at: usize,
}

/// A change to the Markdown, to undo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Change {
    pub at: usize,
    pub removed: String,
    pub added: String,
}

/// A row and where its block starts in the note.
#[derive(Debug, Clone)]
struct Placed {
    base: usize,
    row: Arc<Row>,
}

/// The note.
#[derive(Debug, Clone)]
pub struct Document {
    source: String,
    blocks: Vec<Block>,
    rows: Vec<Placed>,
    /// The row whose last line is empty and about to be typed on. Markdown
    /// has no such line, so it is only shown.
    pub(crate) open_line: Option<usize>,
    /// Many changes are being made, the rows are laid out after the last.
    held: bool,
    /// Changes since they were last taken.
    pub(crate) changes: Vec<Change>,
}

impl Document {
    /// Reads `source`, keeping it as it is.
    #[must_use]
    pub fn new(source: impl Into<String>) -> Self {
        let source = source.into();
        let blocks = blocks(&source);
        let mut document = Self {
            source,
            blocks,
            rows: Vec::new(),
            open_line: None,
            held: false,
            changes: Vec::new(),
        };
        document.place();
        document
    }

    /// The note's Markdown.
    #[must_use]
    pub fn source(&self) -> &str {
        &self.source
    }

    /// How many rows it has, never none.
    #[must_use]
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// Whether it says nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.source.trim().is_empty()
    }

    /// A row. The same row is the same `Arc` as long as its block is not
    /// touched.
    #[must_use]
    pub fn row(&self, index: usize) -> &Arc<Row> {
        &self.rows[index].row
    }

    /// Every row, from the top.
    pub fn rows(&self) -> impl Iterator<Item = &Arc<Row>> {
        self.rows.iter().map(|placed| &placed.row)
    }

    /// The end of the note.
    #[must_use]
    pub fn end(&self) -> Place {
        let row = self.len() - 1;
        Place {
            row,
            at: self.row(row).rich.len(),
        }
    }

    /// Lays the rows out, with the empty lines that no block holds: past the
    /// blank line that only parts two blocks, each two line breaks are one.
    fn place(&mut self) {
        if self.held {
            return;
        }
        let mut rows: Vec<Placed> = Vec::with_capacity(self.rows.len() + 1);
        let mut end: Option<usize> = None;
        for block in &self.blocks {
            let gap = end.unwrap_or(0)..block.range.start;
            blanks(&self.source, gap, end.is_some(), true, &mut rows);
            rows.extend(block.rows.iter().map(|row| Placed {
                base: block.range.start,
                row: row.clone(),
            }));
            end = Some(block.range.end);
        }
        let gap = end.unwrap_or(0)..self.source.len();
        blanks(&self.source, gap, end.is_some(), false, &mut rows);
        self.rows = rows;
        if let Some(placed) = self.open_line.and_then(|row| self.rows.get_mut(row)) {
            let mut row = (*placed.row).clone();
            row.rich.push("\n", &Style::default());
            placed.row = Arc::new(row);
        }
    }

    /// Makes many changes at once. Meanwhile only the rows above the last one
    /// changed are still where they were: go from the last up.
    pub(crate) fn hold(&mut self, change: impl FnOnce(&mut Self)) {
        self.held = true;
        change(self);
        self.held = false;
        self.place();
    }

    /// Opens an empty last line in `row`, or with `None` closes the one open.
    pub(crate) fn set_open_line(&mut self, row: Option<usize>) {
        if self.open_line != row {
            self.open_line = row;
            self.place();
        }
    }

    /// Replaces `range` of the Markdown and reads again what it touches.
    pub(crate) fn splice(&mut self, range: Range<usize>, with: &str) {
        // only what differs
        let old = &self.source[range.clone()];
        let mut head = old
            .bytes()
            .zip(with.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        while !old.is_char_boundary(head) || !with.is_char_boundary(head) {
            head -= 1;
        }
        let mut tail = old[head..]
            .bytes()
            .rev()
            .zip(with[head..].bytes().rev())
            .take_while(|(a, b)| a == b)
            .count();
        while !old.is_char_boundary(old.len() - tail) || !with.is_char_boundary(with.len() - tail) {
            tail -= 1;
        }
        let range = range.start + head..range.end - tail;
        let with = &with[head..with.len() - tail];
        if range.is_empty() && with.is_empty() {
            return;
        }
        self.changes.push(Change {
            at: range.start,
            removed: self.source[range.clone()].to_owned(),
            added: with.to_owned(),
        });
        self.source.replace_range(range.clone(), with);
        self.read_again(&range, with.len());
        self.place();
    }

    /// Reads the blocks around a change. The block on each side is read with
    /// them, since a change can join it: when both come out as they were,
    /// nothing past them can have changed.
    fn read_again(&mut self, range: &Range<usize>, added: usize) {
        let moved = |at: usize| at + added - range.len();
        let count = self.blocks.len();
        let mut from = self
            .blocks
            .partition_point(|block| block.range.end < range.start);
        let mut to = self
            .blocks
            .partition_point(|block| block.range.start <= range.end);
        from = from.saturating_sub(1);
        to = (to + 1).min(count);
        // a link's address can be defined anywhere in the note
        let whole = self.source.contains("]:");
        let mut step = 1;
        loop {
            if whole {
                (from, to) = (0, count);
            }
            let start = if from == 0 {
                0
            } else {
                self.blocks[from].range.start
            };
            let end = if to == count {
                self.source.len()
            } else {
                // up to the next block, with the blank lines before it
                moved(self.blocks[to].range.start)
            };
            let mut read = blocks(&self.source[start..end]);
            for block in &mut read {
                block.range = block.range.start + start..block.range.end + start;
            }
            let first = from == 0
                || read.first().is_some_and(|new| {
                    new.range == self.blocks[from].range && new.rows == self.blocks[from].rows
                });
            let last = to == count
                || read.last().is_some_and(|new| {
                    let old = &self.blocks[to - 1];
                    old.range.start > range.end
                        && new.range == (moved(old.range.start)..moved(old.range.end))
                        && new.rows == old.rows
                });
            if first && last {
                // rows that did not change stay the ones already laid out
                for new in &mut read {
                    let old = self.blocks[from..to]
                        .iter()
                        .find(|old| old.rows == new.rows);
                    if let Some(old) = old {
                        new.rows.clone_from(&old.rows);
                    }
                }
                for block in &mut self.blocks[to..] {
                    block.range = moved(block.range.start)..moved(block.range.end);
                }
                self.blocks.splice(from..to, read);
                return;
            }
            step *= 4;
            if !first {
                from = from.saturating_sub(step);
            }
            if !last {
                to = (to + step).min(count);
            }
        }
    }

    fn lines_of(&self, row: usize) -> Range<usize> {
        let placed = &self.rows[row];
        placed.base + placed.row.lines.start..placed.base + placed.row.lines.end
    }

    /// Replaces words of one row, its lists and quotes left alone. Gives
    /// back where the new words end.
    pub(crate) fn rewrite(&mut self, index: usize, range: Range<usize>, with: &Rich) -> Place {
        let end = range.start + with.len();
        let Placed { base, row } = self.rows[index].clone();
        if !row.styled() {
            // shown as written, so changed as written: it may become
            // something else, a fence closed or a table begun
            let from = base + row.source_of(range.start);
            let to = base + row.source_of(range.end);
            let with = with
                .text()
                .replace('\n', &format!("\n{}", later(&row.levels)));
            let caret = from + with.len();
            self.splice(from..to, &with);
            return self.place_of(caret);
        }
        let (whole, end) = row.rich.replaced(range.clone(), with).settled_at(end);
        // an item with no words may need a blank line above it (`between`)
        let item = row.item().is_some_and(|item| item.first);
        if item && whole.is_empty() != row.rich.is_empty() && !self.held {
            let mut draft = self.draft(index);
            draft.lines = words(&whole, row.kind)
                .split('\n')
                .map(str::to_owned)
                .collect();
            self.redraft(index..index + 1, &[draft]);
            return Place {
                row: index,
                at: end,
            };
        }
        let open = whole.text().ends_with('\n');
        if open || self.open_line == Some(index) {
            self.open_line = open.then_some(index);
            self.draft_words(index, &words(&whole, row.kind));
            self.place();
            return Place {
                row: index,
                at: end,
            };
        }
        let (from, to, source) = row.seams(&range);
        let before = self.own_lines(&row, base + row.inline.start..base + source.start);
        let after = self.own_lines(&row, base + source.end..base + row.inline.end);
        let tail = row.rich.len() - to;
        // what is kept on each side is still there once spaces have settled
        let middle = whole
            .len()
            .checked_sub(tail)
            .filter(|upto| *upto >= from)
            .filter(|upto| {
                whole.slice(0..from) == row.rich.slice(0..from)
                    && whole.slice(*upto..whole.len()) == row.rich.slice(to..row.rich.len())
            });
        let written = middle
            .and_then(|upto| inline(&before, &whole.slice(from..upto), &after, &whole, row.kind));
        match written {
            Some(written) => {
                if row.levels.is_empty() || !format!("{before}{written}{after}").contains('\n') {
                    self.splice(base + source.start..base + source.end, &written);
                    return Place {
                        row: index,
                        at: end,
                    };
                }
                self.draft_words(index, &format!("{before}{written}{after}"));
            }
            None => self.draft_words(index, &words(&whole, row.kind)),
        }
        Place {
            row: index,
            at: end,
        }
    }

    /// The place that shows `offset` of the Markdown.
    pub(crate) fn place_of(&self, offset: usize) -> Place {
        let row = self
            .rows
            .partition_point(|placed| placed.base + placed.row.lines.start <= offset)
            .saturating_sub(1);
        let Placed { base, row: found } = &self.rows[row];
        let at = found.shown_of(offset.saturating_sub(*base));
        Place { row, at }
    }

    /// A part of a row's Markdown, without what starts its lines in a list
    /// or a quote.
    fn own_lines(&self, row: &Row, range: Range<usize>) -> String {
        let mut out = String::new();
        for (index, line) in self.source[range].split('\n').enumerate() {
            if index > 0 {
                out.push('\n');
                out.push_str(line[inset(line, &row.levels)..].trim_start());
            } else {
                out.push_str(line);
            }
        }
        out
    }

    /// Gives a row new Markdown of its own, set in as its lists need.
    fn draft_words(&mut self, index: usize, written: &str) {
        let mut draft = self.draft(index);
        draft.lines = written.split('\n').map(str::to_owned).collect();
        // it is what it was, so what parts it from its neighbours stays
        self.splice(self.lines_of(index), &draft.write());
    }

    /// A row as it would be written.
    pub(crate) fn draft(&self, index: usize) -> Draft {
        let Placed { base, row } = &self.rows[index];
        let mut draft = Draft::of(row, &self.source[*base..]);
        // two blocks can both have an item 0, two drafts of a note not
        for level in &mut draft.levels {
            if let Level::Item(item) = level {
                item.id += base;
            }
        }
        draft
    }

    /// A row's words as Markdown of their own.
    pub(crate) fn words_of(rich: &Rich, kind: Kind) -> Vec<String> {
        let rich = rich.settled();
        words(&rich, kind).split('\n').map(str::to_owned).collect()
    }

    /// Replaces whole rows by `drafts`. What parts them from the rows around
    /// them stays as written unless it no longer does.
    pub(crate) fn redraft(&mut self, range: Range<usize>, drafts: &[Draft]) {
        let above = range.start.checked_sub(1).map(|row| self.draft(row));
        let below = (range.end < self.len()).then(|| self.draft(range.end));
        let old: Vec<_> = range.clone().map(|row| self.draft(row)).collect();
        let mut start = self.lines_of(range.start).start;
        let mut end = self.lines_of(range.end - 1).end;
        let mut out = String::new();
        for (index, draft) in drafts.iter().enumerate() {
            if index > 0 {
                out.push_str(&between(&drafts[index - 1], draft));
            }
            out.push_str(&draft.write());
        }
        match (&above, old.first(), drafts.first()) {
            (Some(above), Some(was), Some(is)) if between(above, was) != between(above, is) => {
                start = self.lines_of(range.start - 1).end;
                out.insert_str(0, &between(above, is));
            }
            (Some(_), _, None) => start = self.lines_of(range.start - 1).end,
            _ => {}
        }
        match (&below, old.last(), drafts.last()) {
            (Some(below), Some(was), Some(is)) if between(was, below) != between(is, below) => {
                end = self.lines_of(range.end).start;
                out.push_str(&between(is, below));
            }
            (Some(below), _, None) => {
                end = self.lines_of(range.end).start;
                if let Some(above) = &above {
                    out.push_str(&between(above, below));
                }
            }
            _ => {}
        }
        self.splice(start..end, &out);
    }
}

/// The empty rows in `gap`. `after`: a block ends where it starts, `before`:
/// one starts where it ends.
fn blanks(source: &str, gap: Range<usize>, after: bool, before: bool, rows: &mut Vec<Placed>) {
    let breaks: Vec<usize> = source[gap.clone()]
        .match_indices('\n')
        .map(|(at, _)| gap.start + at + 1)
        .collect();
    let skip = 2 * usize::from(after);
    let count = match (after, before) {
        (true, true) => breaks.len().saturating_sub(2) / 2,
        (false, false) => 1 + breaks.len() / 2,
        _ => breaks.len() / 2,
    };
    for index in 0..count {
        let line = skip + 2 * index;
        let at = if line == 0 {
            gap.start
        } else {
            breaks.get(line - 1).copied().unwrap_or(gap.end)
        };
        rows.push(Placed {
            base: at,
            row: Arc::new(Row::blank(0)),
        });
    }
}

#[cfg(test)]
mod tests;
