// SPDX-License-Identifier: AGPL-3.0-or-later

//! Whole rows put back in the note, and checked: what is around them can make
//! them something else than they are alone.

use std::ops::Range;
use std::sync::Arc;

use super::{Document, Placed};
use crate::row::{Kind, Level, Row};
use crate::write::{Draft, Way, between};

impl Document {
    /// Replaces whole rows by `drafts`. What parts them from the rows around
    /// them stays as written unless it no longer does.
    pub(crate) fn redraft(&mut self, range: Range<usize>, drafts: &[Draft]) {
        self.set_open_line(None);
        let mut range = range;
        let mut drafts: Vec<_> = drafts.iter().cloned().flat_map(Draft::by_line).collect();
        // an item whose first row went goes on from the next one
        let top = range.start.checked_sub(1).map(|row| self.draft(row));
        for index in 0..drafts.len() {
            let (above, below) = drafts.split_at_mut(index);
            below[0].lead(above.last().or(top.as_ref()));
        }
        if range.end < self.len() {
            let mut next = self.draft(range.end);
            if next.lead(drafts.last().or(top.as_ref())) {
                drafts.push(next);
                range.end += 1;
            }
        }
        // a space that held an empty line open may not be needed any more
        for draft in &mut drafts {
            if draft.kind == Kind::Paragraph && draft.rich.is_empty() {
                draft.lines = vec![String::new()];
            }
        }
        self.keep_apart(&range, &mut drafts, true);
        let mut count = self.len() - range.len() + drafts.len();
        // lines that say one thing where they are can say another where they
        // go: `-|-` under `a|b` is a table
        let ways = [
            Way::Kept,
            Way::Parted,
            Way::Respelled,
            Way::Escaped,
            Way::Whole,
        ];
        for way in ways {
            if way == Way::Whole {
                self.widen(&mut range, &mut drafts, |a, b| a.base == b.base);
            }
            if matches!(way, Way::Respelled | Way::Whole) {
                self.take_in_items(&mut range, &mut drafts);
            }
            if way != Way::Kept {
                // bars at its edges can be missing: a table is written whole
                let table = |a: &Placed, b: &Placed| {
                    a.row.grid.is_some()
                        && b.row.grid.is_some()
                        && a.base == b.base
                        && !matches!(b.row.kind, Kind::Cell { line: 0, column: 0 })
                };
                self.widen(&mut range, &mut drafts, table);
                let rows = drafts.len();
                self.keep_apart(&range, &mut drafts, false);
                count += drafts.len() - rows;
            }
            if !matches!(way, Way::Kept | Way::Parted) {
                for draft in &mut drafts {
                    draft.respell(way != Way::Respelled);
                    draft.keep_together();
                }
            }
            let above = range.start.checked_sub(1).map(|row| self.draft(row));
            let below = (range.end < self.len()).then(|| self.draft(range.end));
            for index in 0..drafts.len() {
                let last = index
                    .checked_sub(1)
                    .map_or(above.as_ref(), |last| drafts.get(last));
                let next = drafts.get(index + 1).or(below.as_ref());
                let (last, next) = if drafts[index].blank() {
                    // one of the empty lines between two lists parts them
                    let words = |draft: &&Draft| !draft.blank();
                    let over = drafts[..index].iter().rev().find(words).cloned();
                    let under = drafts[index + 1..].iter().find(words).cloned();
                    (
                        over.or_else(|| self.words_by((0..range.start).rev())),
                        under.or_else(|| self.words_by(range.end..self.len())),
                    )
                } else {
                    (last.cloned(), next.cloned())
                };
                let (last, next) = (last.as_ref(), next.as_ref());
                if drafts[index].hollow(last, next, way) {
                    drafts[index].hold_open();
                }
            }
            let around = (above.as_ref(), below.as_ref());
            let (place, out) = self.rewritten(&range, around, &drafts, way == Way::Kept);
            let changes = self.changes.len();
            let under = self.block_from(range.end);
            self.write_in(place, &out);
            let fine = self.len() == count
                && self.shows(range.start, above.as_ref(), &drafts)
                && self.goes_on(range.start + drafts.len(), &under);
            if self.held || fine || way == Way::Whole {
                break;
            }
            self.revert(changes);
        }
    }

    /// The first of `rows` that is not an empty line.
    fn words_by(&self, mut rows: impl Iterator<Item = usize>) -> Option<Draft> {
        rows.find_map(|row| Some(self.draft(row)).filter(|draft| !draft.blank()))
    }

    /// Puts an empty line between two rows where the second one would go on in
    /// the first. With `kept`, what is around them stays as close as it is.
    fn keep_apart(&mut self, range: &Range<usize>, drafts: &mut Vec<Draft>, kept: bool) {
        // a table or a section that was fine without one still is
        let close = |above: &Draft, below: &Draft| {
            kept && above.takes_in(below) && below.kind != Kind::Paragraph
        };
        let mut above = range.start.checked_sub(1).map(|row| self.draft(row));
        if !range.is_empty() {
            above = above.filter(|above| !close(above, &self.draft(range.start)));
        }
        let mut next = (range.end < self.len()).then(|| self.draft(range.end));
        if !range.is_empty() {
            next = next.filter(|next| !close(&self.draft(range.end - 1), next));
        }
        let mut index = 0;
        while let Some(below) = drafts.get(index).or(next.as_ref()) {
            let last = index == drafts.len();
            if above.as_ref().is_some_and(|above| above.takes_in(below)) {
                let levels = above.as_ref().map_or_default(|above| above.shared(below));
                drafts.insert(index, Draft::nothing(levels));
                self.grown.push(range.start + index);
                index += 1;
            }
            if last {
                return;
            }
            above = Some(drafts[index].clone());
            index += 1;
        }
    }

    /// Takes in the rows on both sides of `range`, and all that is in the same
    /// items as they are: it is set in as far.
    fn take_in_items(&self, range: &mut Range<usize>, drafts: &mut Vec<Draft>) {
        let mut goes_on = true;
        while goes_on && range.start > 0 {
            range.start -= 1;
            let above = self.draft(range.start);
            let last = range.start.checked_sub(1).map(|row| self.draft(row));
            goes_on = last.is_some_and(|last| last.shares_item(&above));
            drafts.insert(0, above);
        }
        goes_on = true;
        while goes_on && range.end < self.len() {
            let below = self.draft(range.end);
            range.end += 1;
            let next = (range.end < self.len()).then(|| self.draft(range.end));
            // one set in more than it needs was so for the one before it, and
            // code with no fence is only code as long as that is no item
            goes_on = next.is_some_and(|next| {
                next.shares_item(&below) || next.set_in() || next.kind == Kind::Code
            });
            drafts.push(below);
        }
    }

    /// Takes back the changes made since there were `count` of them.
    pub(crate) fn revert(&mut self, count: usize) {
        for change in self.changes.split_off(count).into_iter().rev() {
            self.splice(change.at..change.at + change.added.len(), &change.removed);
        }
        self.changes.truncate(count);
    }

    /// Whether the rows from `first` on are what `drafts` were meant to be,
    /// and those around them what they were.
    fn shows(&self, first: usize, above: Option<&Draft>, drafts: &[Draft]) -> bool {
        let mut last: Option<(&Row, &Draft)> = None;
        for (index, draft) in drafts.iter().enumerate() {
            let row = self.row(first + index);
            if !draft.is_shown(row) {
                return false;
            }
            // rows of one item or section are still of one
            if let Some((row_above, draft_above)) = last {
                let together = |a: &[Level], b: &[Level]| {
                    a.iter().zip(b).map(|(a, b)| a.same(b)).collect::<Vec<_>>()
                };
                if together(&row_above.levels, &row.levels)
                    != together(&draft_above.levels, &draft.levels)
                {
                    return false;
                }
            }
            last = Some((row, draft));
        }
        above.is_none_or(|was| {
            let row = self.row(first - 1);
            row.kind == was.kind && row.rich == was.rich && row.levels.len() == was.levels.len()
        })
    }

    /// The rows from `row` on that a change above them could make something
    /// else: those of its block.
    pub(super) fn block_from(&self, row: usize) -> Vec<Arc<Row>> {
        let rows = &self.rows[row.min(self.len())..];
        let same = |placed: &&Placed| placed.base == rows[0].base;
        rows.iter()
            .take_while(same)
            .map(|placed| placed.row.clone())
            .collect()
    }

    /// Whether the rows from `row` on are what `was` says they were.
    pub(super) fn goes_on(&self, row: usize, was: &[Arc<Row>]) -> bool {
        let rows = self.rows.get(row..row + was.len());
        rows.is_some_and(|rows| {
            rows.iter().zip(was).all(|(is, was)| {
                let is = &is.row;
                is.kind == was.kind && is.rich == was.rich && is.levels.len() == was.levels.len()
            })
        })
    }

    /// Takes in the rows around `range` for as long as `with` finds two that
    /// go together.
    fn widen(
        &self,
        range: &mut Range<usize>,
        drafts: &mut Vec<Draft>,
        with: impl Fn(&Placed, &Placed) -> bool,
    ) {
        while range.start > 0 && with(&self.rows[range.start - 1], &self.rows[range.start]) {
            range.start -= 1;
            drafts.insert(0, self.draft(range.start));
        }
        while range.end < self.len() && with(&self.rows[range.end - 1], &self.rows[range.end]) {
            drafts.push(self.draft(range.end));
            range.end += 1;
        }
    }

    /// What `drafts` in place of the rows in `range` come to, and what of the
    /// Markdown it takes the place of. With `kept`, what is `around` them is
    /// touched only where it has to be.
    fn rewritten(
        &self,
        range: &Range<usize>,
        around: (Option<&Draft>, Option<&Draft>),
        drafts: &[Draft],
        kept: bool,
    ) -> (Range<usize>, String) {
        let (above, below) = around;
        let (first, last) = (self.draft(range.start), self.draft(range.end - 1));
        let mut start = self.lines_of(range.start).start;
        let mut end = self.lines_of(range.end - 1).end;
        let mut out = String::new();
        for (index, draft) in drafts.iter().enumerate() {
            if index > 0 {
                out.push_str(&between(&drafts[index - 1], Some(draft)));
            }
            out.push_str(&draft.write());
        }
        match (above, drafts.first()) {
            (Some(above), Some(is))
                if !kept || between(above, Some(&first)) != between(above, Some(is)) =>
            {
                start = self.lines_of(range.start - 1).end;
                out.insert_str(0, &between(above, Some(is)));
            }
            (Some(_), None) => start = self.lines_of(range.start - 1).end,
            _ => {}
        }
        match (below, drafts.last()) {
            (Some(below), Some(is))
                if !kept || between(&last, Some(below)) != between(is, Some(below)) =>
            {
                end = self.lines_of(range.end).start;
                out.push_str(&between(is, Some(below)));
            }
            (Some(below), None) => {
                end = self.lines_of(range.end).start;
                if let Some(above) = above {
                    out.push_str(&between(above, Some(below)));
                }
            }
            // the last row, with what closes the sections it is in
            (None, is) => {
                let is = is.or(above);
                let closers = is.map_or_default(|is| between(is, None));
                if !kept || closers != between(&last, None) {
                    end += self.rows[range.end - 1].row.after;
                    out.push_str(&closers);
                }
            }
            _ => {}
        }
        (start..end, out)
    }
}
