// SPDX-License-Identifier: AGPL-3.0-or-later

//! A note open in the editor: its Markdown and the rows it reads as.

mod redraft;

use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;

use crate::parse::{Block, Links, Under, blanks, blocks_in, folds, inset, lines};
use crate::rich::{AROUND, Rich, Style};
use crate::row::{Kind, Row};
use crate::write::{Draft, inline, later, words};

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

/// Up to so many changes, reading around each is less than reading it all.
pub(crate) const FEW: usize = 8;

/// The note.
#[derive(Debug, Clone)]
pub struct Document {
    source: String,
    blocks: Vec<Block>,
    links: Links,
    rows: Vec<Placed>,
    /// The row whose last line is empty and about to be typed on. Markdown
    /// has no such line, so it is only shown.
    pub(crate) open_line: Option<usize>,
    /// The row that ends with a space just typed, where Markdown keeps none:
    /// a cell, the first line of a section.
    open_space: Option<usize>,
    /// Many changes are being made, the rows are laid out after the last.
    held: bool,
    /// Its lines are shown as they are written.
    raw: bool,
    /// The empty lines that came between rows to keep them apart, since they
    /// were last taken.
    pub(crate) grown: Vec<usize>,
    /// Changes since they were last taken.
    pub(crate) changes: Vec<Change>,
    /// Its lines end as Windows ends them.
    windows: bool,
}

impl Document {
    /// Reads `source`, keeping it as it is.
    #[must_use]
    pub fn new(source: impl Into<String>) -> Self {
        let source = source.into();
        let mut document = Self {
            windows: false,
            source,
            blocks: Vec::new(),
            links: Links::default(),
            rows: Vec::new(),
            open_line: None,
            open_space: None,
            held: false,
            raw: false,
            grown: Vec::new(),
            changes: Vec::new(),
        };
        document.read();
        document
    }

    /// Whether its lines are shown as they are written.
    #[must_use]
    pub fn raw(&self) -> bool {
        self.raw
    }

    /// Shows the lines as they are written, or what they read as.
    pub(crate) fn set_raw(&mut self, raw: bool) {
        self.open_line = None;
        self.raw = raw;
        self.read();
    }

    /// Reads all of it.
    fn read(&mut self) {
        let all = 0..self.source.len();
        if self.source.contains('\n') {
            self.windows = self.source.contains("\r\n");
        }
        self.blocks = if self.raw {
            lines(&self.source)
        } else {
            self.links = Links::of(&self.source);
            blocks_in(&self.source, all, &folds(&self.source), &self.links)
        };
        self.place();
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

    /// How many of the quotes, items, callouts and sections of a row the one
    /// under it is in too.
    pub(crate) fn shared(&self, above: usize, below: usize) -> usize {
        let (a, b) = (&self.rows[above], &self.rows[below]);
        if a.base != b.base {
            return 0;
        }
        a.row
            .levels
            .iter()
            .zip(&b.row.levels)
            .take_while(|(a, b)| a.same(b))
            .count()
    }

    /// How many empty lines part a row from the one above it: those are no
    /// rows, a list or a table needs them under it.
    pub(crate) fn lines_above(&self, row: usize) -> usize {
        let Some(above) = row.checked_sub(1) else {
            return 0;
        };
        let (over, is) = (&self.rows[above], &self.rows[row]);
        if self.raw || over.row.kind == Kind::Summary || over.row.kind.cell() && is.row.kind.cell()
        {
            return 0;
        }
        let from = self.lines_of(above).end + over.row.after;
        let to = self.lines_of(row).start;
        let gap = self.source.get(from..to).unwrap_or_default();
        gap.matches('\n').count().saturating_sub(1)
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

    /// Lays the rows out, with the empty lines that no block holds.
    fn place(&mut self) {
        if self.held {
            return;
        }
        let mut rows: Vec<Placed> = Vec::with_capacity(self.rows.len() + 1);
        let mut end = 0;
        let mut above: Option<Arc<Row>> = None;
        for block in &self.blocks {
            let gap = end..block.range.start;
            let under = Under::Block(&self.source[block.range.clone()]);
            empty(&self.source, gap, above.as_deref(), under, &mut rows);
            rows.extend(block.rows.iter().map(|row| Placed {
                base: block.range.start,
                row: row.clone(),
            }));
            end = block.range.end;
            above = block.rows.last().cloned();
        }
        let gap = end..self.source.len();
        empty(&self.source, gap, above.as_deref(), Under::End, &mut rows);
        self.rows = rows;
        let end = if self.open_line.is_some() { "\n" } else { " " };
        if let Some(placed) = self.open_row().and_then(|row| self.rows.get_mut(row)) {
            let mut row = (*placed.row).clone();
            row.rich.push(end, &Style::default());
            placed.row = Arc::new(row);
        }
    }

    /// Makes all of `changes`, each to the note as the one before left it.
    pub(crate) fn splice_all<'a>(
        &mut self,
        changes: impl ExactSizeIterator<Item = (Range<usize>, &'a str)>,
    ) {
        let few = changes.len() <= FEW;
        let each = |this: &mut Self| {
            for (range, with) in changes {
                this.splice(range, with);
            }
        };
        if few {
            each(self);
        } else {
            self.hold(each);
        }
    }

    /// Makes many changes at once, and reads the note after the last. Meanwhile
    /// only the rows above the last one changed are still where they were: go
    /// from the last up.
    pub(crate) fn hold(&mut self, change: impl FnOnce(&mut Self)) {
        self.held = true;
        change(self);
        self.held = false;
        self.read();
    }

    /// Opens an empty last line in `row`, or with `None` closes the one open.
    pub(crate) fn set_open_line(&mut self, row: Option<usize>) {
        self.open_end(row, None);
    }

    fn open_end(&mut self, line: Option<usize>, space: Option<usize>) {
        if (self.open_line, self.open_space) != (line, space) {
            (self.open_line, self.open_space) = (line, space);
            self.place();
        }
    }

    /// The row that ends with something only shown.
    pub(crate) fn open_row(&self) -> Option<usize> {
        self.open_line.or(self.open_space)
    }

    /// [`Self::splice`] with the line breaks of the note.
    pub(crate) fn write_in(&mut self, range: Range<usize>, with: &str) {
        self.splice(range, &self.native(with));
    }

    /// `text` with the line breaks of the note.
    pub(crate) fn native<'a>(&self, text: &'a str) -> Cow<'a, str> {
        if self.windows && text.contains('\n') {
            text.replace("\r\n", "\n").replace('\n', "\r\n").into()
        } else {
            text.into()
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
        let removed = self.source[range.clone()].to_owned();
        self.source.replace_range(range.clone(), with);
        if self.held {
            // all of it is read after the last one
        } else if self.read_again(&range, &removed, with.len()) {
            self.place();
        } else {
            self.read();
        }
        self.changes.push(Change {
            at: range.start,
            removed,
            added: with.to_owned(),
        });
    }

    /// Reads the blocks around a change. The block on each side is read with
    /// them, since a change can join it: when both come out as they were,
    /// nothing past them can have changed. False when it changes what is far
    /// from it: where a section ends, the address of a link defined apart.
    fn read_again(&mut self, range: &Range<usize>, removed: &str, added: usize) -> bool {
        if self.links.doubled {
            return false;
        }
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
        let folds = if self.raw {
            Vec::new()
        } else {
            folds(&self.source)
        };
        let mut step = 1;
        loop {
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
            // the sections past the ones read here have to be what they were
            let first_fold = folds.partition_point(|fold| fold.range.start < start);
            let last_fold = folds.partition_point(|fold| fold.range.start < end);
            let is = |block: &&Block| block.fold();
            let above = self.blocks[..from]
                .iter()
                .filter(is)
                .map(|block| block.range.clone());
            let below = self.blocks[to..].iter().filter(is);
            let below = below.map(|block| moved(block.range.start)..moved(block.range.end));
            let same = above.eq(folds[..first_fold].iter().map(|fold| fold.range.clone()))
                && below.eq(folds[last_fold..].iter().map(|fold| fold.range.clone()))
                && folds[..last_fold]
                    .last()
                    .is_none_or(|fold| fold.range.end <= end);
            if !same {
                return false;
            }
            let mut read = if self.raw {
                let mut read = lines(&self.source[start..end]);
                for block in &mut read {
                    block.range = block.range.start + start..block.range.end + start;
                }
                read
            } else {
                let folds = &folds[first_fold..last_fold];
                blocks_in(&self.source, start..end, folds, &self.links)
            };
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
                if !self.raw && !self.same_links(start..end, range.start, removed, added) {
                    return false;
                }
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
                return true;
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

    /// Whether the links defined in `part` of the note are what they were
    /// before `added` bytes at `at` took the place of `removed`.
    fn same_links(&self, part: Range<usize>, at: usize, removed: &str, added: usize) -> bool {
        let is = &self.source[part.clone()];
        let was = [
            &self.source[part.start..at],
            removed,
            &self.source[at + added..part.end],
        ];
        let was = was.concat();
        if !Links::any(is) && !Links::any(&was) {
            return true;
        }
        let links = Links::of(is);
        links == Links::of(&was) && links.within(&self.links)
    }

    fn lines_of(&self, row: usize) -> Range<usize> {
        let placed = &self.rows[row];
        placed.base + placed.row.lines.start..placed.base + placed.row.lines.end
    }

    /// Replaces words of one row, its lists and quotes left alone. Gives
    /// back where the new words end.
    pub(crate) fn rewrite(&mut self, index: usize, range: Range<usize>, with: &Rich) -> Place {
        let mut place = self.rewritten_row(index, range, with);
        for line in std::mem::take(&mut self.grown) {
            place.row += usize::from(place.row >= line);
        }
        place
    }

    fn rewritten_row(&mut self, index: usize, range: Range<usize>, with: &Rich) -> Place {
        let end = range.start + with.len();
        if self.left_out(index) {
            self.fill_table(index);
        }
        let row = self.row(index).clone();
        if row.kind == Kind::Code {
            return self.rewrite_code(index, range, with.text());
        }
        if !row.styled() {
            if !self.raw && with.is_empty() && range.len() == row.rich.len() {
                // nothing is left of it but an empty line
                let levels = self.draft(index).levels;
                self.redraft(index..index + 1, &[Draft::nothing(levels)]);
                return Place { row: index, at: 0 };
            }
            // shown as written, so changed as written: it may become
            // something else, a fence closed or a table begun
            let base = self.rows[index].base;
            let from = base + row.source_of(range.start);
            let to = base + row.source_of(range.end);
            let with = with
                .text()
                .replace('\n', &format!("\n{}", later(&row.levels)));
            let with = self.native(&with).into_owned();
            let caret = from + with.len();
            self.write_in(from..to, &with);
            return self.place_of(caret);
        }
        let (whole, end) = row.rich.replaced(range.clone(), with).settled_at(end);
        // an item with no words may need a blank line above it (`between`)
        let item = row.item().is_some_and(|item| item.first);
        if item && whole.is_empty() != row.rich.is_empty() && !self.held {
            let mut draft = self.draft(index);
            draft.say(&whole);
            self.redraft(index..index + 1, &[draft]);
            return Place {
                row: index,
                at: end,
            };
        }
        let place = Place {
            row: index,
            at: end,
        };
        let line = row.kind == Kind::Paragraph && whole.text().ends_with('\n');
        let space = (row.kind.cell() || row.kind == Kind::Summary) && whole.text().ends_with(' ');
        if line || space || self.open_row() == Some(index) {
            self.set_open_line(None);
            let mut whole = whole;
            if line {
                whole = whole.slice(0..whole.text().trim_end_matches('\n').len());
            } else if space {
                whole = whole.slice(0..whole.text().trim_end_matches(' ').len());
            }
            let rich = self.row(index).rich.clone();
            let same = rich.shared(&whole);
            self.rewrite(index, same..rich.len(), &whole.slice(same..whole.len()));
            self.open_end(line.then_some(index), space.then_some(index));
            return Place {
                at: end.min(self.row(index).rich.len()),
                ..place
            };
        }

        let above = self.rows[index.saturating_sub(1)..index].to_vec();
        let above: Vec<_> = above.into_iter().map(|placed| placed.row).collect();
        let under = self.block_from(index + 1);
        let (changes, count) = (self.changes.len(), self.len());
        self.rewrite_words(index, range, &whole);
        if self.held {
            return place;
        }
        // what it says alone it may not say where it is: `[!note]` at the
        // start of a quote
        let is = self.row(index.min(self.len() - 1));
        let fine = is.kind == row.kind
            && is.levels == row.levels
            && is.rich.reads_as(&whole)
            && self.len() == count
            && self.goes_on(index - above.len(), &above)
            && self.goes_on(index + 1, &under);
        if !fine {
            self.revert(changes);
            // a table without bars at its edges needs them all at once
            let rows = self.table(index).unwrap_or(index..index + 1);
            let mut drafts: Vec<_> = rows.clone().map(|row| self.draft(row)).collect();
            let own = &mut drafts[index - rows.start];
            own.say(&whole);
            if row.rich.text().contains('\n') {
                own.keep_together();
            }
            self.redraft(rows, &drafts);
            return self.landed(place, &whole);
        }
        place
    }

    /// Where `place` of a row written as `whole` is. What stands for
    /// something can only be spelled out in some places.
    pub(crate) fn landed(&mut self, place: Place, whole: &Rich) -> Place {
        let mut place = place;
        for line in std::mem::take(&mut self.grown) {
            place.row += usize::from(place.row >= line);
        }
        // its lines can have become rows
        while place.at > self.rows.get(place.row).map_or(0, |is| is.row.rich.len())
            && whole.text().contains('\n')
            && place.row + 1 < self.len()
        {
            place.at -= self.row(place.row).rich.len() + 1;
            place.row += 1;
        }
        let text = self.rows.get(place.row).map(|is| is.row.rich.text());
        let text = text.unwrap_or_default().replace('\n', " ");
        // a space at the end is not kept everywhere
        let is = |words: &str| words.replace('\n', " ").trim_end() == text.trim_end();
        let at = if !is(whole.text()) && is(&whole.spelled()) {
            whole.slice(0..place.at).spelled().len()
        } else {
            place.at
        };
        Place { at, ..place }
    }

    /// Replaces words of many rows, given from the top. They are read again
    /// once, and only when one does not say what it should, one by one.
    pub(crate) fn rewrite_all(&mut self, parts: &[(usize, Range<usize>, Rich)]) {
        let each = |this: &mut Self| {
            for (row, range, with) in parts.iter().rev() {
                this.rewrite(*row, range.clone(), with);
            }
        };
        if parts.len() <= FEW {
            return each(self);
        }
        let (changes, was) = (self.changes.len(), self.rows.clone());
        self.hold(each);
        let same = |(is, was): (&Placed, &Placed)| {
            is.row.kind == was.row.kind && is.row.levels.len() == was.row.levels.len()
        };
        if self.len() != was.len() || !self.rows.iter().zip(&was).all(same) {
            self.revert(changes);
            return each(self);
        }
        for (row, range, with) in parts.iter().rev() {
            let whole = was[*row].row.rich.replaced(range.clone(), with).settled();
            if !self.row(*row).rich.reads_as(&whole) {
                let mut draft = self.draft(*row);
                draft.say(&whole);
                self.redraft(*row..row + 1, &[draft]);
            }
        }
    }

    /// Writes `whole`, that is what a row says with `range` of it replaced.
    fn rewrite_words(&mut self, index: usize, range: Range<usize>, whole: &Rich) {
        let Placed { base, row } = self.rows[index].clone();
        if row.kind.cell() && whole.is_empty() && !row.inline.is_empty() {
            // one space is left, not the two that were around the words
            let to = base + row.inline.end;
            let both = self.source[..base + row.inline.start].ends_with(' ')
                && self.source[to..].starts_with(' ');
            return self.write_in(base + row.inline.start..to + usize::from(both), "");
        }
        // a mark that goes on past an end is not closed and opened there
        let mut around = range.clone();
        let goes_on = |at: usize| {
            let (before, after) = (whole.style_before(at), whole.style_after(at));
            at > 0 && at < whole.len() && AROUND.iter().any(|m| before.has(*m) && after.has(*m))
        };
        if goes_on(range.start) {
            let before = row.rich.text()[..range.start].chars().next_back();
            around.start -= before.map_or(0, char::len_utf8);
        }
        if goes_on((whole.len() + range.end).saturating_sub(row.rich.len())) {
            let after = row.rich.text()[range.end..].chars().next();
            around.end += after.map_or(0, char::len_utf8);
        }
        let (from, to, source) = row.seams(&around);
        let before = self.own_lines(&row, base + row.inline.start..base + source.start);
        let after = self.own_lines(&row, base + source.end..base + row.inline.end);
        let tail = row.rich.len() - to;
        // what is kept on each side is still there once spaces have settled
        let middle = whole
            .len()
            .checked_sub(tail)
            .filter(|upto| *upto >= from)
            .filter(|upto| {
                [from, *upto]
                    .iter()
                    .all(|at| whole.text().is_char_boundary(*at))
            })
            .filter(|upto| {
                whole.slice(0..from) == row.rich.slice(0..from)
                    && whole.slice(*upto..whole.len()) == row.rich.slice(to..row.rich.len())
            });
        let written = middle
            .and_then(|upto| inline(&before, &whole.slice(from..upto), &after, whole, row.kind));
        match written {
            Some(written) => {
                // `[!note]` needs a space before the first word of a title
                let glued = row.kind == Kind::Title
                    && row.inline.is_empty()
                    && !self.source[..base + source.start].ends_with(' ');
                let mut written = if glued {
                    format!(" {written}")
                } else {
                    written
                };
                if row.kind.cell() && row.inline.is_empty() && !written.is_empty() {
                    // an empty cell can have no space on either side
                    let at = base + row.inline.start;
                    if self.source[..at].ends_with('|') {
                        written.insert(0, ' ');
                    }
                    if self.source[at..].starts_with('|') {
                        written.push(' ');
                    }
                }
                if row.levels.is_empty() || !written.contains('\n') {
                    return self.write_in(base + source.start..base + source.end, &written);
                }
                self.draft_words(index, &format!("{before}{written}{after}"));
            }
            None => self.draft_words(index, &words(whole, row.kind).0),
        }
    }

    /// The place in the Markdown of a place in the note: where no mark is
    /// open around it, the closest one before.
    pub(crate) fn offset_of(&self, place: Place) -> usize {
        let Placed { base, row } = &self.rows[place.row];
        if place.at >= row.rich.len() {
            return base + row.inline.end;
        }
        let piece = row.pieces.iter().rev().find(|p| p.shown.start <= place.at);
        base + piece.map_or(row.inline.start, |piece| {
            piece.source + (place.at - piece.shown.start).min(piece.shown.len())
        })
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
            let line = line.strip_suffix('\r').unwrap_or(line);
            if index > 0 {
                out.push('\n');
                out.push_str(line[inset(line, &row.levels)..].trim_start());
            } else {
                out.push_str(line);
            }
        }
        out
    }

    /// Replaces a part of a block of code.
    fn rewrite_code(&mut self, index: usize, range: Range<usize>, with: &str) -> Place {
        let Placed { base, row } = self.rows[index].clone();
        let at = range.start + with.len();
        let mut text = row.rich.text().to_owned();
        text.replace_range(range.clone(), with);
        // where it is written as it is shown, only what changed is touched
        let line = row
            .pieces
            .iter()
            .rev()
            .find(|piece| piece.shown.start <= range.start);
        // an empty line can lack the signs of what it is in
        let plain = line.is_some_and(|line| row.levels.is_empty() || !line.shown.is_empty())
            && !with.contains('\n')
            && !row.rich.text()[range.clone()].contains('\n')
            && !text.is_empty();
        let place = Place { row: index, at };
        if plain {
            let (changes, count) = (self.changes.len(), self.len());
            let from = base + row.source_of(range.start);
            self.write_in(from..from + range.len(), with);
            let is = &self.rows[index.min(self.len() - 1)].row;
            let same = is.kind == Kind::Code && is.rich.text() == text;
            if self.held || same && self.len() == count {
                return place;
            }
            self.revert(changes);
        }
        let draft = Draft::code(self.draft(index).levels, &row.language, &text);
        self.redraft(index..index + 1, &[draft]);
        place
    }

    /// The rows of the table that `index` is a cell of.
    pub(crate) fn table(&self, index: usize) -> Option<Range<usize>> {
        let row = &self.rows[index].row;
        let (Kind::Cell { line, column }, Some(grid)) = (row.kind, &row.grid) else {
            return None;
        };
        let first = index - line * grid.columns.len() - column;
        Some(first..first + grid.lines * grid.columns.len())
    }

    /// Whether `index` is a cell that its line leaves out, being too short.
    fn left_out(&self, index: usize) -> bool {
        let Placed { base, row } = &self.rows[index];
        let after = &self.source[base + row.inline.end..];
        let line = after.split('\n').next().unwrap_or_default();
        row.grid.as_ref().is_some_and(|grid| grid.ragged)
            && row.inline.is_empty()
            && line.trim().is_empty()
    }

    /// Writes the cells that a table's shorter lines leave out.
    fn fill_table(&mut self, index: usize) {
        if let Some(rows) = self.table(index) {
            let drafts: Vec<_> = rows.clone().map(|row| self.draft(row)).collect();
            self.redraft(rows, &drafts);
        }
    }

    /// Gives a row new Markdown of its own, set in as its lists need.
    fn draft_words(&mut self, index: usize, written: &str) {
        let row = self.row(index).clone();
        if row.kind.cell() || matches!(row.kind, Kind::Title | Kind::Summary) {
            let base = self.rows[index].base;
            self.write_in(base + row.inline.start..base + row.inline.end, written);
            return;
        }
        let mut draft = self.draft(index);
        draft.lines = written.split('\n').map(str::to_owned).collect();
        // it is what it was, so what parts it from its neighbours stays
        self.write_in(self.lines_of(index), &draft.write());
    }

    /// A row as it would be written.
    pub(crate) fn draft(&self, index: usize) -> Draft {
        let Placed { base, row } = &self.rows[index];
        let mut draft = Draft::of(row, &self.source[*base..]);
        if self.open_row() == Some(index) {
            // what is only shown is not a part of it
            draft.rich = draft.rich.slice(0..draft.rich.len() - 1);
        }
        // two blocks can both have an item 0, two drafts of a note not
        for level in &mut draft.levels {
            level.renumber(|id| id + base);
        }
        draft
    }

    /// A row's words as Markdown of their own.
    pub(crate) fn words_of(rich: &Rich, kind: Kind) -> Vec<String> {
        let rich = rich.settled();
        words(&rich, kind)
            .0
            .split('\n')
            .map(str::to_owned)
            .collect()
    }
}

/// The empty rows in `gap` (see [`blanks`]).
fn empty(
    source: &str,
    gap: Range<usize>,
    above: Option<&Row>,
    under: Under,
    rows: &mut Vec<Placed>,
) {
    for base in blanks(source, gap, above, under) {
        rows.push(Placed {
            base,
            row: Arc::new(Row::blank(0)),
        });
    }
}

#[cfg(test)]
mod tests;
