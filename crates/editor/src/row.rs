// SPDX-License-Identifier: AGPL-3.0-or-later

//! One row of a note: a paragraph, a heading, a list item's text, a line
//! across, a cell of a table, a block of code.

use std::ops::Range;
use std::sync::Arc;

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
    /// A block of code, its lines without the fences around them.
    Code,
    /// A block of maths, its Markdown shown as written.
    Math,
    /// HTML or the address of a link, its Markdown shown as written.
    Block,
    /// A cell of a table.
    Cell {
        /// Its line, 0 for the header.
        line: usize,
        /// Its place in the line.
        column: usize,
    },
    /// The first line of a callout.
    Title,
    /// The first line of a folded section.
    Summary,
    /// A line of the note's Markdown, in the raw view.
    Source,
}

impl Kind {
    /// Whether it is a paragraph or a heading, that can become the other, or
    /// go in a list.
    #[must_use]
    pub fn text(self) -> bool {
        matches!(self, Self::Paragraph | Self::Heading(_))
    }

    /// Whether a line right under it is not a part of it.
    pub(crate) fn ends_itself(self) -> bool {
        self.text() || matches!(self, Self::Divider | Self::Code)
    }

    /// Whether it is a cell of a table.
    #[must_use]
    pub fn cell(self) -> bool {
        matches!(self, Self::Cell { .. })
    }
}

/// Where the words of a column stand.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Align {
    /// Not said, so on the left.
    #[default]
    None,
    /// `:---`
    Left,
    /// `:---:`
    Center,
    /// `---:`
    Right,
}

/// The table a cell is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grid {
    /// How its columns stand, one each.
    pub columns: Vec<Align>,
    /// How many lines it has, the header counted.
    pub lines: usize,
    /// Some of its cells are not in the note, a line of it being too short.
    pub(crate) ragged: bool,
}

/// The callout a row is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Callout {
    /// Rows of one callout share it, no other in the block has it.
    pub id: usize,
    /// `note`, `tip`, `warning` or any other word.
    pub kind: Arc<str>,
    /// `[!note]` as the note has it, with the sign some apps fold it by.
    pub(crate) mark: Arc<str>,
}

/// What stands before a list item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marker {
    /// `-`, `*` or `+`.
    Bullet(char),
    /// A number and the sign after it, `.` or `)`.
    Number(u32, char),
    /// The label of a footnote's text, which the item has.
    Note,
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

    /// The bullet or the number as written.
    pub(crate) fn write(self) -> String {
        match self {
            Self::Bullet(sign) => sign.to_string(),
            Self::Number(number, sign) => format!("{number}{sign}"),
            Self::Note => String::new(),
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
    /// The label of a footnote, for [`Marker::Note`].
    pub label: Option<Arc<str>>,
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
            label: None,
            first: true,
            loose: false,
            lead: 0,
            width: marker.write().len() + 1,
        }
    }

    /// What stands before its words, as written.
    pub(crate) fn sign(&self) -> String {
        match &self.label {
            Some(label) => format!("[^{label}]:"),
            None => self.marker.write(),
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
    /// A callout.
    Callout(Callout),
    /// A folded section, with a number no other in the block has.
    Fold(usize),
    /// A list item, or the text of a footnote.
    Item(Item),
}

impl Level {
    /// Gives it another number.
    pub(crate) fn renumber(&mut self, to: impl Fn(usize) -> usize) {
        match self {
            Self::Item(item) => item.id = to(item.id),
            Self::Callout(callout) => callout.id = to(callout.id),
            Self::Fold(id) => *id = to(*id),
            Self::Quote => {}
        }
    }

    /// Whether both are the same quote, callout, section or item.
    pub(crate) fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Quote, Self::Quote) => true,
            (Self::Item(a), Self::Item(b)) => a.id == b.id,
            (Self::Callout(a), Self::Callout(b)) => a.id == b.id,
            (Self::Fold(a), Self::Fold(b)) => a == b,
            _ => false,
        }
    }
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
    /// The word after the fence of a block of code, empty for none.
    pub language: Arc<str>,
    /// The table it is a cell of.
    pub grid: Option<Arc<Grid>>,
    /// Its whole lines, their last line break left out.
    pub(crate) lines: Range<usize>,
    /// What closes a folded section after its last row, in bytes.
    pub(crate) after: usize,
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
            language: Arc::default(),
            grid: None,
            lines: at..at,
            after: 0,
            inline: at..at,
            pieces: Vec::new(),
        }
    }

    /// The same, its block starting `by` further up.
    pub(crate) fn lower(mut self, by: usize) -> Self {
        for range in [&mut self.lines, &mut self.inline] {
            *range = range.start + by..range.end + by;
        }
        for piece in &mut self.pieces {
            piece.source += by;
        }
        self
    }

    /// The innermost list item.
    #[must_use]
    pub fn item(&self) -> Option<&Item> {
        self.levels.iter().rev().find_map(|level| match level {
            Level::Item(item) if item.marker != Marker::Note => Some(item),
            _ => None,
        })
    }

    /// Whether its words are text to style, not code or Markdown shown as
    /// written.
    #[must_use]
    pub fn styled(&self) -> bool {
        matches!(
            self.kind,
            Kind::Paragraph | Kind::Heading(_) | Kind::Cell { .. } | Kind::Title | Kind::Summary
        )
    }

    /// Whether it shows nothing of what the note has for it.
    pub(crate) fn held(&self) -> bool {
        self.kind == Kind::Paragraph
            && self.rich.is_empty()
            && !self.inline.is_empty()
            && !matches!(self.levels.last(), Some(Level::Item(_)))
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
