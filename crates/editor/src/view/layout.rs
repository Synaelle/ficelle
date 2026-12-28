// SPDX-License-Identifier: AGPL-3.0-or-later

//! Rows as shaped text, kept from one frame to the next while they last.

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    Font, FontStyle, FontWeight, Hsla, Pixels, Point, SharedString, Size, StrikethroughStyle,
    TextAlign, TextRun, UnderlineStyle, Window, WrappedLine, font, point, px,
};

use super::Look;
use super::pictures::{Place as Stand, Sizes, stand};
use crate::highlight;
use crate::rich::{ATOM, Object, Style, Wrap};
use crate::row::{Align, Kind, Level, Marker, Row};

/// Blank signs of exact widths, for what stands in the text and is no text:
/// GPUI has no other way to leave room in a line. From U+E000 on, each is
/// twice as wide as the one before, the first a 64th of the size. U+200B, of
/// no width, is where a line may break.
pub const ROOM: &[u8] = include_bytes!("../../fonts/Room.ttf");
const ROOM_FONT: &str = "Editor Room";
const ROOM_SIGNS: u32 = 12;

/// Text on its own wrap, a line of the row's or more.
struct Part {
    text: WrappedLine,
    /// Where it starts in the text laid out.
    start: usize,
    /// From the top left of the words.
    left: Pixels,
    top: Pixels,
    /// The room its lines stand in, for those that are not on the left.
    room: Pixels,
}

/// A line as it is seen.
#[derive(Clone)]
struct Line {
    part: usize,
    /// What it holds, in the text laid out.
    range: Range<usize>,
    left: Pixels,
    top: Pixels,
    height: Pixels,
    /// The row's text breaks after it, it is not only wrapped.
    ends: bool,
}

/// Something in the text that is laid out as other signs than its own.
#[derive(Debug, Clone)]
struct Swap {
    /// Where it is in the row's words.
    at: usize,
    /// Where it is in the text laid out.
    laid: Range<usize>,
}

/// What stands beside a row: pictures that text flows around.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Beside {
    /// How much of the width they take on the left and on the right.
    pub left: Pixels,
    pub right: Pixels,
    /// How far down the row each goes.
    pub left_until: Pixels,
    pub right_until: Pixels,
}

impl Beside {
    fn at(&self, y: Pixels) -> (Pixels, Pixels) {
        let part = |room: Pixels, until: Pixels| if y < until { room } else { px(0.) };
        (
            part(self.left, self.left_until),
            part(self.right, self.right_until),
        )
    }

    /// Where the next of them ends under `y`.
    fn next_end(&self, y: Pixels) -> Option<Pixels> {
        [self.left_until, self.right_until]
            .into_iter()
            .filter(|until| *until > y)
            .reduce(Pixels::min)
    }
}

/// A row laid out in a given width.
pub(super) struct RowLayout {
    parts: Vec<Part>,
    lines: Vec<Line>,
    swaps: Vec<Swap>,
    align: TextAlign,
    /// The height of a line of its words.
    pub line_height: Pixels,
    /// The size of its words.
    pub size: Pixels,
    /// How far the words are set in, past bullets and quote bars.
    pub inset: Pixels,
    /// Room above, below and beside, for a block in a box.
    pub room: Room,
    pub height: Pixels,
    /// How wide its longest line is, for one that does not wrap.
    pub wide: Pixels,
    pub row: Arc<Row>,
}

/// The room between a box and what is in it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Room {
    pub top: Pixels,
    pub side: Pixels,
    pub bottom: Pixels,
}

impl RowLayout {
    /// How many lines it has.
    pub fn lines(&self) -> usize {
        self.lines.len()
    }

    /// The place in the text laid out of a place in the words.
    fn laid(&self, at: usize) -> usize {
        let before = self.swaps.partition_point(|swap| swap.at < at);
        match before.checked_sub(1).map(|index| &self.swaps[index]) {
            Some(swap) => swap.laid.end + at - (swap.at + ATOM.len_utf8()),
            None => at,
        }
    }

    /// The place in the words of a place in the text laid out: inside of
    /// what is one sign, the closer of its ends.
    fn own(&self, laid: usize) -> usize {
        let before = self.swaps.partition_point(|swap| swap.laid.start < laid);
        match before.checked_sub(1).map(|index| &self.swaps[index]) {
            Some(swap) if laid < swap.laid.end => {
                let half = usize::midpoint(swap.laid.start, swap.laid.end);
                swap.at + if laid <= half { 0 } else { ATOM.len_utf8() }
            }
            Some(swap) => swap.at + ATOM.len_utf8() + laid - swap.laid.end,
            None => laid,
        }
    }

    /// How far right `laid` is in `line`, from the left of the words.
    fn x(&self, line: &Line, laid: usize) -> Pixels {
        let part = &self.parts[line.part];
        let whole = &part.text.unwrapped_layout;
        line.left + whole.x_for_index(laid - part.start)
            - whole.x_for_index(line.range.start - part.start)
    }

    /// The line that holds the caret at `laid`: at a wrap the one below,
    /// where typing goes on.
    fn line_of(&self, laid: usize) -> usize {
        self.lines
            .partition_point(|line| line.range.start <= laid)
            .saturating_sub(1)
    }

    /// The line the caret at `at` is on.
    pub fn line_at(&self, at: usize) -> usize {
        self.line_of(self.laid(at))
    }

    /// The top left of the caret at `at`, from the top left of the words,
    /// and the height of its line.
    pub fn caret(&self, at: usize) -> (Point<Pixels>, Pixels) {
        let laid = self.laid(at);
        let Some(line) = self.lines.get(self.line_of(laid)) else {
            return (point(px(0.), px(0.)), self.line_height);
        };
        // words stand at the foot of a line made high by a picture
        let foot = line.top + line.height - self.line_height;
        let x = self.x(line, laid.clamp(line.range.start, line.range.end));
        (point(x, foot), self.line_height)
    }

    /// The place closest to `x` on `line`.
    pub fn on_line(&self, line: usize, x: Pixels) -> usize {
        let Some(line) = self.lines.get(line) else {
            return 0;
        };
        let part = &self.parts[line.part];
        let whole = &part.text.unwrapped_layout;
        let start = line.range.start - part.start;
        let x = (x - line.left).max(px(0.)) + whole.x_for_index(start);
        let end = line.range.end - part.start;
        let mut at = whole.closest_index_for_x(x).clamp(start, end);
        // the end of a wrapped line is before its last space: past it is the
        // start of the next one
        if !line.ends && at == end && at > start {
            at = part.text.text[..at]
                .char_indices()
                .next_back()
                .map_or(start, |(at, _)| at);
        }
        self.own(part.start + at)
    }

    /// The place closest to `position`, from the top left of the words.
    pub fn closest(&self, position: Point<Pixels>) -> usize {
        let line = self
            .lines
            .partition_point(|line| line.top <= position.y)
            .saturating_sub(1);
        self.on_line(line, position.x)
    }

    /// Whether `position` is over the words, not beside them.
    pub fn over(&self, position: Point<Pixels>) -> bool {
        let line = self
            .lines
            .partition_point(|line| line.top <= position.y)
            .saturating_sub(1);
        self.lines.get(line).is_some_and(|line| {
            let end = self.x(line, line.range.end);
            position.x >= line.left && position.x <= end && position.y < line.top + line.height
        })
    }

    /// The boxes around `range`, one a line: where each is, its width and its
    /// height. `on`: the row goes on being selected past its end.
    pub fn boxes(&self, range: &Range<usize>, on: bool) -> Vec<(Point<Pixels>, Size<Pixels>)> {
        let range = self.laid(range.start)..self.laid(range.end);
        let mut out = Vec::new();
        for (index, line) in self.lines.iter().enumerate() {
            let first = range.start.max(line.range.start);
            let last = range.end.min(line.range.end);
            // the line break after it is selected too
            let past = line.ends
                && range.start <= line.range.end
                && if index + 1 < self.lines.len() {
                    range.end > line.range.end
                } else {
                    on
                };
            if first < last || past && first <= last {
                let x = self.x(line, first);
                let mut width = self.x(line, last) - x;
                if past {
                    width += self.line_height / 5.;
                }
                let size = gpui::size(width, line.height);
                out.push((point(x, line.top), size));
            }
        }
        out
    }

    /// Where what is one sign at `at` stands: its left, the foot of its line
    /// and the room it has.
    pub fn object(&self, at: usize) -> Option<(Point<Pixels>, Pixels)> {
        let swap = self.swaps.iter().find(|swap| swap.at == at)?;
        let line = &self.lines[self.line_of(swap.laid.start)];
        let mut from = swap.laid.start.max(line.range.start);
        let mut line = line;
        // one on a line of its own has a line break before it
        if from == line.range.end && line.ends && swap.laid.end > from + 1 {
            line = &self.lines[self.line_of(from + 1)];
            from = line.range.start;
        }
        let to = swap.laid.end.min(line.range.end);
        let x = self.x(line, from);
        Some((
            point(x, line.top + line.height),
            self.x(line, to.max(from)) - x,
        ))
    }

    /// Draws the words, their top left at `origin`.
    pub fn paint(&self, origin: Point<Pixels>, window: &mut Window, cx: &mut gpui::App) {
        // a block of code can be much longer than the window
        let seen = window.content_mask().bounds;
        for part in &self.parts {
            let at = origin + point(part.left, part.top);
            if at.y > seen.bottom() {
                break;
            }
            #[expect(clippy::cast_precision_loss, reason = "a part has few lines")]
            let lines = (part.text.wrap_boundaries().len() + 1) as f32;
            if at.y + self.line_height * lines < seen.top() {
                continue;
            }
            let room = gpui::Bounds::new(at, gpui::size(part.room, self.line_height));
            // a glyph that cannot be drawn is not worth the whole note
            let _ = part
                .text
                .paint(at, self.line_height, self.align, Some(room), window, cx);
        }
    }
}

/// How far each list, quote or box sets a row in, in sizes of the words.
pub(super) fn inset(level: &Level) -> f32 {
    match level {
        Level::Quote | Level::Callout(_) => 19. / 16.,
        Level::Fold(_) => 17. / 16.,
        Level::Item(item) if item.marker == Marker::Note => {
            let label = item.label.as_deref().unwrap_or_default();
            #[expect(clippy::cast_precision_loss, reason = "a label is short")]
            let letters = label.chars().count().min(12) as f32;
            0.9 + letters * 0.5
        }
        Level::Item(item) if item.task.is_some() => 31. / 16.,
        // a long number goes on into the margin: the words stay in line
        Level::Item(_) => 1.5,
    }
}

/// How far a box around rows keeps them from its right side.
pub(super) fn inset_right(level: &Level) -> f32 {
    match level {
        Level::Callout(_) => 1.,
        Level::Fold(_) => 17. / 16.,
        Level::Quote | Level::Item(_) => 0.,
    }
}

/// How large the words of a row are, to the note's.
pub(super) fn scale(row: &Row) -> f32 {
    match row.kind {
        Kind::Heading(1) => 1.6,
        Kind::Heading(2) => 1.3,
        Kind::Heading(3) => 1.12,
        Kind::Code | Kind::Math | Kind::Block | Kind::Source => 0.88,
        _ if in_footnote(row) => 0.9,
        _ => 1.,
    }
}

fn in_footnote(row: &Row) -> bool {
    row.levels
        .iter()
        .any(|level| matches!(level, Level::Item(item) if item.marker == Marker::Note))
}

/// The room a row's own box leaves around its words.
fn room(row: &Row, unit: Pixels) -> Room {
    let (top, side, bottom) = match row.kind {
        // the strip at the top has the name of the language
        Kind::Code => (2.125, 1., 0.75),
        Kind::Math | Kind::Block => (0.75, 1., 0.75),
        Kind::Cell { .. } => (0.25, 0.5, 0.25),
        _ => (0., 0., 0.),
    };
    Room {
        top: unit * top,
        side: unit * side,
        bottom: unit * bottom,
    }
}

/// A part of a row drawn otherwise for a while.
#[derive(Debug, Clone)]
pub(super) enum Marked {
    /// An input method is still composing it.
    Composing(Range<usize>),
    /// The match of a search one is at.
    Found(Range<usize>),
}

impl Marked {
    fn range(&self) -> Range<usize> {
        match self {
            Self::Composing(range) | Self::Found(range) => range.clone(),
        }
    }
}

/// What a layout was made for.
#[derive(Clone, PartialEq)]
pub(super) struct Fit {
    pub width: Pixels,
    pub beside: Beside,
    /// The sizes of its pictures.
    pub sizes: Sizes,
    /// The margin the numbers of lines stand in, in the raw view.
    pub gutter: Pixels,
}

/// The rows laid out, by the row they are of.
#[derive(Default)]
pub(super) struct Layouts {
    kept: HashMap<*const Row, (Fit, Rc<RowLayout>)>,
    used: HashMap<*const Row, (Fit, Rc<RowLayout>)>,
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
        row: &Arc<Row>,
        fit: Fit,
        look: &Look,
        marked: Option<&Marked>,
        window: &mut Window,
    ) -> Rc<RowLayout> {
        if marked.is_some() {
            return Rc::new(lay(row, &fit, look, marked, window));
        }
        // the row is kept in its layout, so its address is not another's
        let key = Arc::as_ptr(row);
        if let Some((_, layout)) = self.used.get(&key).filter(|(made, _)| *made == fit) {
            return layout.clone();
        }
        let layout = match self.kept.remove(&key).filter(|(made, _)| *made == fit) {
            Some((_, layout)) => layout,
            None => Rc::new(lay(row, &fit, look, None, window)),
        };
        self.used.insert(key, (fit, layout.clone()));
        layout
    }
}

/// The text to shape, with what stands for the signs that are none.
struct Laid {
    text: String,
    runs: Vec<TextRun>,
    swaps: Vec<Swap>,
    /// The height a line needs for what is at these places.
    tall: Vec<(usize, Pixels)>,
}

pub(super) fn lay(
    row: &Arc<Row>,
    fit: &Fit,
    look: &Look,
    marked: Option<&Marked>,
    window: &mut Window,
) -> RowLayout {
    let unit = look.size;
    let room = room(row, unit);
    let inset = unit * row.levels.iter().map(inset).sum::<f32>();
    let right = unit * row.levels.iter().map(inset_right).sum::<f32>();
    let (inset, right) = if row.kind.cell() {
        // its table is set in, not each cell
        (room.side, room.side)
    } else {
        (inset + room.side + fit.gutter, right + room.side)
    };
    let size = unit * scale(row);
    let line_height = match row.kind {
        Kind::Heading(1 | 2) => (size * 1.25).max(unit * look.leading),
        Kind::Code | Kind::Math | Kind::Block | Kind::Source => size * look.leading,
        _ => unit * look.leading,
    }
    .round();
    let width = (fit.width - inset - right).max(unit * 2.);
    let laid = laid(row, look, size, width, &fit.sizes, marked);
    let align = match (&row.grid, row.kind) {
        (Some(grid), Kind::Cell { column, .. }) => match grid.columns.get(column) {
            Some(Align::Center) => TextAlign::Center,
            Some(Align::Right) => TextAlign::Right,
            _ => TextAlign::Left,
        },
        _ => TextAlign::Left,
    };
    let mut layout = RowLayout {
        parts: Vec::new(),
        lines: Vec::new(),
        swaps: laid.swaps.clone(),
        align,
        line_height,
        size,
        inset,
        room,
        height: px(0.),
        wide: px(0.),
        row: row.clone(),
    };
    let wraps = row.kind != Kind::Code;
    layout.fill(&laid, size, wraps.then_some(width), fit, window);
    let last = layout.lines.last();
    let bottom = last.map_or(line_height, |line| line.top + line.height);
    layout.height = bottom + room.top + room.bottom;
    layout.wide = layout
        .lines
        .iter()
        .map(|line| layout.x(line, line.range.end) - line.left)
        .fold(px(0.), Pixels::max);
    layout
}

impl RowLayout {
    /// Shapes the text into lines. `width` is where they wrap.
    fn fill(
        &mut self,
        laid: &Laid,
        size: Pixels,
        width: Option<Pixels>,
        fit: &Fit,
        window: &mut Window,
    ) {
        let mut top = px(0.);
        let mut start = 0;
        let runs = Runs::of(&laid.runs);
        for text in laid.text.split('\n') {
            let end = start + text.len();
            let mut from = start;
            loop {
                let (left, right) = fit.beside.at(top);
                let wrap = width.map(|width| (width - left - right).max(size * 2.));
                let styles = runs.part(from..end);
                let words: SharedString = laid.text[from..end].to_owned().into();
                let shaped = window
                    .text_system()
                    .shape_text(words, size, &styles, wrap, None);
                let Some(shaped) = shaped.ok().and_then(|texts| texts.into_iter().next()) else {
                    break;
                };
                let mut cuts = vec![0];
                cuts.extend(breaks(&shaped));
                // the lines there is room for beside a picture, or up to one
                // that is higher than the others
                let count = self.fitting(laid, from, &cuts, end, top, fit);
                let to = cuts.get(count).map_or(end, |cut| from + cut);
                let shaped = if to == end {
                    shaped
                } else {
                    let styles = runs.part(from..to);
                    let words: SharedString = laid.text[from..to].to_owned().into();
                    let shaped = window
                        .text_system()
                        .shape_text(words, size, &styles, wrap, None);
                    match shaped.ok().and_then(|texts| texts.into_iter().next()) {
                        Some(shaped) => shaped,
                        None => break,
                    }
                };
                top = self.push(shaped, from, to == end, (left, top), wrap, laid);
                if to == end {
                    break;
                }
                from = to;
            }
            start = end + 1;
        }
    }

    /// How many of the lines that start at `cuts` can be one text.
    fn fitting(
        &self,
        laid: &Laid,
        from: usize,
        cuts: &[usize],
        end: usize,
        top: Pixels,
        fit: &Fit,
    ) -> usize {
        let high = |index: usize| {
            let start = from + cuts[index];
            let end = cuts.get(index + 1).map_or(end, |cut| from + cut);
            laid.tall
                .iter()
                .any(|(at, height)| (start..=end).contains(at) && *height > self.line_height)
        };
        if high(0) {
            return 1;
        }
        let mut count = (1..cuts.len()).take_while(|index| !high(*index)).count() + 1;
        if let Some(until) = fit.beside.next_end(top) {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "it is above zero, and a row has few lines"
            )]
            let lines = ((until - top) / self.line_height).ceil() as usize;
            count = count.min(lines.max(1));
        }
        count
    }

    fn push(
        &mut self,
        text: WrappedLine,
        start: usize,
        ends: bool,
        (left, top): (Pixels, Pixels),
        wrap: Option<Pixels>,
        laid: &Laid,
    ) -> Pixels {
        let whole = &text.unwrapped_layout;
        let mut cuts = vec![0];
        cuts.extend(breaks(&text));
        cuts.push(text.len());
        let tall = laid
            .tall
            .iter()
            .filter(|(at, _)| (start..=start + text.len()).contains(at))
            .map(|(_, height)| *height)
            .fold(self.line_height, Pixels::max);
        let single = cuts.len() == 2;
        let height = if single { tall } else { self.line_height };
        let room = wrap.unwrap_or(px(0.));
        let mut y = top;
        for (index, cut) in cuts.windows(2).enumerate() {
            let wide = whole.x_for_index(cut[1]) - whole.x_for_index(cut[0]);
            let aside = match self.align {
                TextAlign::Center => (room - wide) / 2.,
                TextAlign::Right => room - wide,
                TextAlign::Left => px(0.),
            };
            self.lines.push(Line {
                part: self.parts.len(),
                range: start + cut[0]..start + cut[1],
                left: left + aside.max(px(0.)),
                top: y,
                height,
                ends: ends && index + 2 == cuts.len(),
            });
            y += height;
        }
        self.parts.push(Part {
            text,
            start,
            left,
            top: top + height - self.line_height,
            room,
        });
        y
    }
}

/// Where each line of `text` after its first starts, in its own bytes.
fn breaks(text: &WrappedLine) -> impl Iterator<Item = usize> + '_ {
    text.wrap_boundaries()
        .iter()
        .map(|b| text.runs()[b.run_ix].glyphs[b.glyph_ix].index)
}

/// The runs of a text, each with where it starts.
struct Runs<'a> {
    runs: &'a [TextRun],
    starts: Vec<usize>,
}

impl<'a> Runs<'a> {
    fn of(runs: &'a [TextRun]) -> Self {
        let starts = runs.iter().scan(0, |at, run| {
            let start = *at;
            *at += run.len;
            Some(start)
        });
        Self {
            runs,
            starts: starts.collect(),
        }
    }

    /// The runs of a part of the text.
    fn part(&self, range: Range<usize>) -> Vec<TextRun> {
        let first = self.starts.partition_point(|start| *start <= range.start);
        let first = first.saturating_sub(1);
        self.runs[first..]
            .iter()
            .zip(&self.starts[first..])
            .take_while(|(_, start)| **start < range.end)
            .filter_map(|(run, start)| {
                let from = range.start.max(*start);
                let to = range.end.min(start + run.len);
                (from < to).then(|| TextRun {
                    len: to - from,
                    ..run.clone()
                })
            })
            .collect()
    }
}

/// Blank signs as wide as `width`, in text of `size`.
fn blank(width: Pixels, size: Pixels) -> String {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a width on screen"
    )]
    let mut left = (width / (size / 64.)).floor().max(0.) as u32;
    let mut out = String::new();
    let most = 1 << (ROOM_SIGNS - 1);
    while left >= most * 2 {
        out.push(room_sign(ROOM_SIGNS - 1));
        left -= most;
    }
    for sign in (0..ROOM_SIGNS).rev() {
        if left >= 1 << sign {
            out.push(room_sign(sign));
            left -= 1 << sign;
        }
    }
    out
}

fn room_sign(index: u32) -> char {
    char::from_u32(0xE000 + index).unwrap_or(' ')
}

/// The text of a row to shape, each stretch in its font and colour.
fn laid(
    row: &Row,
    look: &Look,
    size: Pixels,
    width: Pixels,
    sizes: &Sizes,
    marked: Option<&Marked>,
) -> Laid {
    let mut out = Laid {
        text: String::new(),
        runs: Vec::new(),
        swaps: Vec::new(),
        tall: Vec::new(),
    };
    let tokens = if row.kind == Kind::Source {
        signs(row.rich.text())
    } else if row.kind == Kind::Code {
        highlight::language(&row.language).map_or_else(Vec::new, |language| {
            highlight::colours(language, row.rich.text())
        })
    } else {
        Vec::new()
    };
    let mut pictures = 0;
    for (range, style) in row.rich.stretches() {
        let run = run(row, style, look);
        let Some(atom) = &style.atom else {
            let own = marked.map_or(0..0, Marked::range);
            let mut cuts = vec![
                range.start,
                range.end,
                own.start.clamp(range.start, range.end),
                own.end.clamp(range.start, range.end),
            ];
            for (token, _) in &tokens {
                cuts.extend([token.start, token.end].map(|at| at.clamp(range.start, range.end)));
            }
            cuts.sort_unstable();
            cuts.dedup();
            for cut in cuts.windows(2) {
                let mut run = run.clone();
                run.len = cut[1] - cut[0];
                let token = tokens.partition_point(|(token, _)| token.end <= cut[0]);
                if let Some((token, kind)) = tokens.get(token)
                    && token.start <= cut[0]
                {
                    if row.kind == Kind::Source {
                        run.color = look.muted;
                    } else {
                        look.code_colors.dress(*kind, &mut run);
                    }
                }
                match marked {
                    Some(Marked::Composing(own)) if own.start <= cut[0] && cut[1] <= own.end => {
                        run.underline = Some(line(run.color));
                    }
                    Some(Marked::Found(own)) if own.start <= cut[0] && cut[1] <= own.end => {
                        run.color = look.on_accent;
                    }
                    _ => {}
                }
                out.runs.push(run);
            }
            out.text.push_str(&row.rich.text()[range]);
            continue;
        };
        for (index, _) in row.rich.text()[range.clone()].char_indices() {
            let start = out.text.len();
            let shown = match &atom.object {
                Object::Note { .. } => atom.said().replace('\n', " "),
                Object::Footnote(label) => {
                    #[expect(clippy::cast_precision_loss, reason = "a label is short")]
                    let letters = label.chars().count() as f32;
                    blank(size * (0.55 + letters * 0.42), size)
                }
                Object::Image(image) => {
                    let place = stand(image, sizes.get(pictures), width, look);
                    pictures += 1;
                    picture(&mut out, image.wrap, &place, size)
                }
            };
            let mut run = run.clone();
            if !matches!(atom.object, Object::Note { .. }) {
                run.font = font(ROOM_FONT);
                run.underline = None;
                run.strikethrough = None;
            }
            run.len = shown.len();
            out.text.push_str(&shown);
            out.runs.push(run);
            out.swaps.push(Swap {
                at: range.start + index,
                laid: start..out.text.len(),
            });
        }
    }
    out
}

/// What stands for a picture in the text.
fn picture(out: &mut Laid, wrap: Wrap, place: &Stand, size: Pixels) -> String {
    let start = out.text.len();
    let blank = blank(place.size.width, size);
    let shown = match wrap {
        Wrap::Inline => format!("\u{200b}{blank}\u{200b}"),
        // beside the text, it is drawn at the side of the row
        Wrap::Left | Wrap::Right => return "\u{200b}".to_owned(),
        Wrap::Center | Wrap::Full => {
            let alone = out.text.is_empty() || out.text.ends_with('\n');
            format!("{}{blank}", if alone { "" } else { "\n" })
        }
    };
    let at = start + usize::from(shown.starts_with('\n')) + 1;
    out.tall
        .push((at.min(start + shown.len()), place.size.height));
    shown
}

fn run(row: &Row, style: &Style, look: &Look) -> TextRun {
    let done = row.item().is_some_and(|item| item.task == Some(true));
    let muted = done
        || matches!(row.kind, Kind::Math)
        || row.levels.contains(&Level::Quote)
        || in_footnote(row);
    let color = match (row.kind, row.levels.last()) {
        (Kind::Title, Some(Level::Callout(callout))) => look.callout(&callout.kind),
        _ if muted => look.muted,
        _ => look.text,
    };
    let header = matches!(row.kind, Kind::Cell { line: 0, .. });
    let heavy = matches!(row.kind, Kind::Heading(_) | Kind::Title | Kind::Summary) || header;
    let mono = style.code
        || style.raw
        || matches!(
            row.kind,
            Kind::Code | Kind::Math | Kind::Block | Kind::Source
        );
    let family = if mono { &look.code_font } else { &look.font };
    let face = Font {
        weight: if style.bold || heavy {
            FontWeight::BOLD
        } else {
            FontWeight::NORMAL
        },
        style: if style.italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        },
        fallbacks: look.fallbacks.clone(),
        ..font(family.clone())
    };
    let note = matches!(
        style.atom.as_deref().map(|atom| &atom.object),
        Some(Object::Note { .. })
    );
    let link = style.link.is_some() || note;
    let color = if link { look.link } else { color };
    let struck = style.strike || done;
    TextRun {
        len: 0,
        font: face,
        color,
        background_color: None,
        // the one of a link to a note is drawn apart, in dots
        underline: (style.link.is_some() && !note || style.underline).then(|| line(color)),
        strikethrough: struck.then(|| StrikethroughStyle {
            thickness: px(1.),
            color: Some(color),
        }),
    }
}

/// The marks of Markdown in a line of it, which are muted.
fn signs(line: &str) -> Vec<(Range<usize>, highlight::Token)> {
    let mut out = Vec::new();
    let own = line.trim_start_matches([' ', '>']);
    let mut at = line.len() - own.len();
    if own.starts_with("```") || own.starts_with("~~~") {
        return vec![(0..line.len(), highlight::Token::Comment)];
    }
    let digits = own.bytes().take_while(u8::is_ascii_digit).count();
    let marks = own.bytes().take_while(|b| *b == b'#').count();
    let mut start = if (1..7).contains(&marks) && own[marks..].starts_with(' ') {
        marks + 1
    } else if own.starts_with("- ") || own.starts_with("* ") || own.starts_with("+ ") {
        2
    } else if digits > 0 && (own[digits..].starts_with(". ") || own[digits..].starts_with(") ")) {
        digits + 2
    } else {
        0
    };
    if start > 0
        && ["[ ] ", "[x] ", "[X] "]
            .iter()
            .any(|b| own[start..].starts_with(b))
    {
        start += 4;
    }
    at += start;
    if at > 0 {
        out.push((0..at, highlight::Token::Comment));
    }
    while at < line.len() {
        let rest = &line[at..];
        let pair = ["**", "__", "~~", "[[", "]]", "`"]
            .into_iter()
            .find(|sign| rest.starts_with(sign));
        match pair {
            Some(sign) => {
                out.push((at..at + sign.len(), highlight::Token::Comment));
                at += sign.len();
            }
            None => at += rest.chars().next().map_or(1, char::len_utf8),
        }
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
