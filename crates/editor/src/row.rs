// SPDX-License-Identifier: AGPL-3.0-or-later

//! One row of a note: a paragraph, a heading, a list item's text, a line
//! across, or a block still shown as written.

use std::ops::Range;

use crate::rich::Rich;

/// What a row is, apart from the lists and quotes it is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Plain text.
    Paragraph,
    /// A heading, 1 to 6.
    Heading(u8),
    /// A line across the note.
    Divider,
    /// A block of code, a table, maths or HTML, its Markdown shown as written.
    Block,
}

/// What stands before a list item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marker {
    /// `-`, `*` or `+`.
    Bullet(char),
    /// A number and the sign after it, `.` or `)`.
    Number(u32, char),
}

impl Marker {
    /// Whether both can be in one list.
    #[must_use]
    pub fn same_list(self, other: Self) -> bool {
        match (self, other) {
            (Self::Bullet(a), Self::Bullet(b)) | (Self::Number(_, a), Self::Number(_, b)) => a == b,
            _ => false,
        }
    }

    pub(crate) fn write(self) -> String {
        match self {
            Self::Bullet(sign) => sign.to_string(),
            Self::Number(number, sign) => format!("{number}{sign}"),
        }
    }
}

/// A list item a row is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// Rows of one item share it, no other in the block has it.
    pub id: usize,
    /// Its bullet or number.
    pub marker: Marker,
    /// A checkbox, ticked or not.
    pub task: Option<bool>,
    /// The row that carries the marker, false for what follows it.
    pub first: bool,
    /// Its list keeps a blank line between items.
    pub loose: bool,
    /// Spaces before the marker, more than its list needs.
    pub(crate) lead: usize,
    /// How far the item's other lines are set in.
    pub(crate) width: usize,
}

impl Item {
    pub(crate) fn new(id: usize, marker: Marker, task: Option<bool>) -> Self {
        Self {
            id,
            marker,
            task,
            first: true,
            loose: false,
            lead: 0,
            width: marker.write().len() + 1,
        }
    }

    /// Gives it another marker, its other lines set in as much as that needs.
    pub(crate) fn remark(&mut self, marker: Marker) {
        self.width = self.width + marker.write().len() - self.marker.write().len();
        self.marker = marker;
    }
}

/// One thing a row is inside of, the outermost first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Level {
    /// A quote.
    Quote,
    /// A list item.
    Item(Item),
}

/// Text shown and the source it is the same as, byte for byte. Between two
/// of them the source has marks that are not shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Piece {
    pub shown: Range<usize>,
    pub source: usize,
}

/// A row. Places in the source count from the start of its block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// What it is.
    pub kind: Kind,
    /// The lists and quotes it is in.
    pub levels: Vec<Level>,
    /// Its words.
    pub rich: Rich,
    /// Its whole lines, their last line break left out.
    pub(crate) lines: Range<usize>,
    /// Its own text, after the marks of `levels` and of a heading.
    pub(crate) inline: Range<usize>,
    /// What is plain in it: outside of any styled words.
    pub(crate) pieces: Vec<Piece>,
}

impl Row {
    /// An empty line at `at`.
    pub(crate) fn blank(at: usize) -> Self {
        Self {
            kind: Kind::Paragraph,
            levels: Vec::new(),
            rich: Rich::default(),
            lines: at..at,
            inline: at..at,
            pieces: Vec::new(),
        }
    }

    /// The innermost list item.
    #[must_use]
    pub fn item(&self) -> Option<&Item> {
        self.levels.iter().rev().find_map(|level| match level {
            Level::Item(item) => Some(item),
            Level::Quote => None,
        })
    }

    /// Whether its words are text to style, not Markdown shown as written.
    #[must_use]
    pub fn styled(&self) -> bool {
        matches!(self.kind, Kind::Paragraph | Kind::Heading(_))
    }

    /// Where `shown` is in the source, in a row shown as written.
    pub(crate) fn source_of(&self, shown: usize) -> usize {
        self.pieces
            .iter()
            .rev()
            .find(|piece| piece.shown.start <= shown)
            .map_or(self.inline.end, |piece| {
                piece.source + shown - piece.shown.start
            })
    }

    /// The place closest to `source`, before it.
    pub(crate) fn shown_of(&self, source: usize) -> usize {
        self.pieces
            .iter()
            .rev()
            .find(|piece| piece.source <= source)
            .map_or(0, |piece| {
                piece
                    .shown
                    .end
                    .min(piece.shown.start + source - piece.source)
            })
    }

    /// The closest places to `shown`, before and after it, where no mark is
    /// open: what lies outside of them can stay as written.
    pub(crate) fn seams(&self, shown: &Range<usize>) -> (usize, usize, Range<usize>) {
        let mut from = (0, self.inline.start);
        let mut to = (self.rich.len(), self.inline.end);
        for piece in &self.pieces {
            let end = piece.source + piece.shown.len();
            if piece.shown.start <= shown.start {
                let at = shown.start.min(piece.shown.end);
                from = (at, piece.source + at - piece.shown.start);
            }
            if piece.shown.end >= shown.end {
                let at = shown.end.max(piece.shown.start);
                to = (at, end - (piece.shown.end - at));
                break;
            }
        }
        (from.0, to.0, from.1..to.1)
    }
}
