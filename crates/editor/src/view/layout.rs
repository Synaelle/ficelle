// SPDX-License-Identifier: AGPL-3.0-or-later

//! Rows as shaped text, kept from one frame to the next while they last.

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    Font, FontStyle, FontWeight, Hsla, Pixels, Point, SharedString, StrikethroughStyle, TextRun,
    UnderlineStyle, Window, WrappedLine, font, point, px,
};

use super::Look;
use crate::document::Document;
use crate::row::{Kind, Level, Row};

/// A row laid out in a given width.
pub(super) struct RowLayout {
    texts: Vec<WrappedLine>,
    /// Where each of `texts` starts in the row's words.
    starts: Vec<usize>,
    /// Lines above each of `texts`.
    above: Vec<usize>,
    pub line_height: Pixels,
    /// How far the words are set in, past bullets and quote bars.
    pub inset: Pixels,
    /// Room above and below, for a block in a box.
    pub room: Pixels,
    pub height: Pixels,
    pub row: Arc<Row>,
}

impl RowLayout {
    /// How many lines it has.
    #[expect(clippy::cast_precision_loss, reason = "a row has few lines")]
    pub fn lines(&self) -> f32 {
        let last = self
            .texts
            .last()
            .map_or(1, |text| text.wrap_boundaries().len() + 1);
        (self.above.last().copied().unwrap_or(0) + last) as f32
    }

    /// The text that holds `at`, and where it starts.
    fn holding(&self, at: usize) -> usize {
        self.starts
            .partition_point(|start| *start <= at)
            .saturating_sub(1)
    }

    /// Where each line of `text` after its first starts, in its own bytes.
    fn breaks(text: &WrappedLine) -> impl Iterator<Item = usize> + '_ {
        text.wrap_boundaries()
            .iter()
            .map(|b| text.runs()[b.run_ix].glyphs[b.glyph_ix].index)
    }

    #[expect(clippy::cast_precision_loss, reason = "a row has few lines")]
    fn y(&self, line: usize) -> Pixels {
        self.line_height * line as f32
    }

    /// The top left of the caret at `at`, from the top left of the words. At
    /// a wrap it is at the start of the line below, where typing goes on.
    pub fn caret(&self, at: usize) -> Point<Pixels> {
        let index = self.holding(at);
        let Some(text) = self.texts.get(index) else {
            return point(px(0.), px(0.));
        };
        let own = (at - self.starts[index]).min(text.len());
        let mut start = 0;
        let mut line = self.above[index];
        for next in Self::breaks(text) {
            if next > own {
                break;
            }
            start = next;
            line += 1;
        }
        let whole = &text.unwrapped_layout;
        point(
            whole.x_for_index(own) - whole.x_for_index(start),
            self.y(line),
        )
    }

    /// The place closest to `position`, from the top left of the words.
    pub fn closest(&self, position: Point<Pixels>) -> usize {
        let y = position
            .y
            .clamp(px(0.), self.line_height * (self.lines() - 0.5));
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "clamped"
        )]
        let line = (y / self.line_height) as usize;
        let index = self
            .above
            .partition_point(|above| *above <= line)
            .saturating_sub(1);
        let Some(text) = self.texts.get(index) else {
            return 0;
        };
        let own = line - self.above[index];
        let breaks: Vec<_> = Self::breaks(text).collect();
        let start = own.checked_sub(1).map_or(0, |before| breaks[before]);
        let end = breaks.get(own).copied();
        let whole = &text.unwrapped_layout;
        let x = position.x.max(px(0.)) + whole.x_for_index(start);
        let mut at = whole
            .closest_index_for_x(x)
            .clamp(start, end.unwrap_or(text.len()));
        // the end of a wrapped line is before its last space: past it is the
        // start of the next one
        if Some(at) == end && at > start {
            at = text.text[..at]
                .char_indices()
                .next_back()
                .map_or(start, |(at, _)| at);
        }
        self.starts[index] + at
    }

    /// Whether `position` is over the words, not beside them.
    pub fn over(&self, position: Point<Pixels>) -> bool {
        let at = self.closest(position);
        let caret = self.caret(at);
        position.x >= px(0.) && position.x <= caret.x + self.line_height / 2.
    }

    /// The boxes around `range`, one a line. `on`: the row goes on being
    /// selected past its end.
    pub fn boxes(&self, range: &Range<usize>, on: bool) -> Vec<(Point<Pixels>, Pixels)> {
        let mut out = Vec::new();
        for (index, text) in self.texts.iter().enumerate() {
            let from = self.starts[index];
            let whole = &text.unwrapped_layout;
            let mut start = 0;
            let ends = Self::breaks(text).chain([text.len()]).enumerate();
            for (line, end) in ends {
                let first = range.start.max(from + start);
                let last = range.end.min(from + end);
                // the line break after it is selected too
                let past = end == text.len()
                    && if index + 1 < self.texts.len() {
                        range.start <= from + end && range.end > from + end
                    } else {
                        on && range.start <= from + end
                    };
                if first < last || past && first <= last {
                    let left = whole.x_for_index(start);
                    let x = whole.x_for_index(first - from) - left;
                    let mut width = whole.x_for_index(last - from) - left - x;
                    if past {
                        width += self.line_height / 5.;
                    }
                    out.push((point(x, self.y(self.above[index] + line)), width));
                }
                start = end;
            }
        }
        out
    }

    /// Draws the words, their top left at `origin`.
    pub fn paint(&self, origin: Point<Pixels>, window: &mut Window, cx: &mut gpui::App) {
        for (index, text) in self.texts.iter().enumerate() {
            let at = origin + point(px(0.), self.y(self.above[index]));
            let align = gpui::TextAlign::Left;
            // a glyph that cannot be drawn is not worth the whole note
            let _ = text.paint(at, self.line_height, align, None, window, cx);
        }
    }
}

/// How far each list and quote sets a row in, in sizes of the words.
pub(super) fn inset(level: &Level) -> f32 {
    match level {
        Level::Quote => 19. / 16.,
        Level::Item(item) if item.task.is_some() => 31. / 16.,
        // a long number goes on into the margin: the words stay in line
        Level::Item(_) => 1.5,
    }
}

/// How large a heading is, to the words.
pub(super) fn scale(kind: Kind) -> f32 {
    match kind {
        Kind::Heading(1) => 1.6,
        Kind::Heading(2) => 1.3,
        Kind::Heading(3) => 1.12,
        _ => 1.,
    }
}

/// The rows laid out, by the row they are of.
#[derive(Default)]
pub(super) struct Layouts {
    kept: HashMap<*const Row, (Pixels, Rc<RowLayout>)>,
    used: HashMap<*const Row, (Pixels, Rc<RowLayout>)>,
}

impl Layouts {
    pub fn clear(&mut self) {
        self.kept.clear();
        self.used.clear();
    }

    /// Forgets the rows not asked for since the last time.
    pub fn next_frame(&mut self) {
        self.kept = std::mem::take(&mut self.used);
    }

    pub fn get(
        &mut self,
        document: &Document,
        index: usize,
        width: Pixels,
        look: &Look,
        marked: Option<&Range<usize>>,
        window: &mut Window,
    ) -> Rc<RowLayout> {
        let row = document.row(index);
        if marked.is_some() {
            return Rc::new(lay(row, width, look, marked, window));
        }
        // the row is kept in its layout, so its address is not another's
        let key = Arc::as_ptr(row);
        if let Some((_, layout)) = self.used.get(&key).filter(|(at, _)| *at == width) {
            return layout.clone();
        }
        let layout = match self.kept.remove(&key).filter(|(at, _)| *at == width) {
            Some((_, layout)) => layout,
            None => Rc::new(lay(row, width, look, None, window)),
        };
        self.used.insert(key, (width, layout.clone()));
        layout
    }
}

fn lay(
    row: &Arc<Row>,
    width: Pixels,
    look: &Look,
    marked: Option<&Range<usize>>,
    window: &mut Window,
) -> RowLayout {
    let unit = look.size;
    let block = row.kind == Kind::Block;
    let room = if block { unit * 0.75 } else { px(0.) };
    let inset = unit * row.levels.iter().map(inset).sum::<f32>() + room;
    let size = unit * scale(row.kind);
    let line_height = match row.kind {
        Kind::Heading(_) => (size * 1.25).max(unit * look.leading),
        _ => unit * look.leading,
    }
    .round();
    let runs = runs(row, look, marked);
    let text: SharedString = row.rich.text().to_owned().into();
    let wrap = Some((width - inset - room).max(unit * 4.));
    let texts: Vec<WrappedLine> = window
        .text_system()
        .shape_text(text, size, &runs, wrap, None)
        .map_or_else(|_| Vec::new(), |texts| texts.into_iter().collect());
    let mut starts = Vec::with_capacity(texts.len());
    let mut above = Vec::with_capacity(texts.len());
    let (mut start, mut lines) = (0, 0);
    for text in &texts {
        starts.push(start);
        above.push(lines);
        start += text.len() + 1;
        lines += text.wrap_boundaries().len() + 1;
    }
    let mut layout = RowLayout {
        texts,
        starts,
        above,
        line_height,
        inset,
        room,
        height: px(0.),
        row: row.clone(),
    };
    layout.height = line_height * layout.lines().max(1.) + room * 2.;
    layout
}

fn runs(row: &Row, look: &Look, marked: Option<&Range<usize>>) -> Vec<TextRun> {
    let done = row.item().is_some_and(|item| item.task == Some(true));
    let quoted = row.levels.contains(&Level::Quote);
    let color = if done || quoted {
        look.muted
    } else {
        look.text
    };
    let heading = matches!(row.kind, Kind::Heading(_));
    let mut out = Vec::new();
    let mut push = |range: Range<usize>, run: &TextRun| {
        let marked = marked.cloned().unwrap_or(0..0);
        let cuts = [
            range.start,
            marked.start.clamp(range.start, range.end),
            marked.end.clamp(range.start, range.end),
            range.end,
        ];
        for (index, cut) in cuts.windows(2).enumerate() {
            if cut[0] < cut[1] {
                let mut run = run.clone();
                run.len = cut[1] - cut[0];
                if index == 1 {
                    run.underline = Some(line(run.color));
                }
                out.push(run);
            }
        }
    };
    for (range, style) in row.rich.stretches() {
        let mono = style.code || style.raw;
        let family = if mono { &look.code_font } else { &look.font };
        let face = Font {
            weight: if style.bold || heading {
                FontWeight::BOLD
            } else {
                FontWeight::NORMAL
            },
            style: if style.italic {
                FontStyle::Italic
            } else {
                FontStyle::Normal
            },
            ..font(family.clone())
        };
        let link = style.link.is_some();
        let color = if link { look.link } else { color };
        let struck = style.strike || done;
        let run = TextRun {
            len: range.len(),
            font: face,
            color,
            background_color: None,
            underline: link.then(|| line(color)),
            strikethrough: struck.then(|| StrikethroughStyle {
                thickness: px(1.),
                color: Some(color),
            }),
        };
        push(range, &run);
    }
    out
}

fn line(color: Hsla) -> UnderlineStyle {
    UnderlineStyle {
        thickness: px(1.),
        color: Some(color),
        wavy: false,
    }
}
