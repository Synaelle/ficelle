// SPDX-License-Identifier: AGPL-3.0-or-later

//! Lays out the rows in sight, and scrolls them.

use std::rc::Rc;

use gpui::{
    App, Bounds, ContentMask, Element, ElementId, ElementInputHandler, Entity, GlobalElementId,
    InspectorElementId, LayoutId, MouseMoveEvent, Pixels, Point, Style, Window, point, px,
    relative, size,
};

use super::Editor;
use super::frame::{Bar, Drawn, DrawnPicture, DrawnTable, Frame};
use super::layout::{Beside, Fit, RowLayout, scale};
use super::pictures::{Natural, Picture, Sizes, stand};
use super::room::Ends;
use crate::document::Place;
use crate::rich::{ATOM, Image, Object, Wrap};
use crate::row::{Kind, Level, Row};

/// Room around the note, in sizes of the words.
pub(super) const MARGIN: f32 = 2.;

/// The bar's width, and its shortest length, in sizes of the words.
const BAR: (f32, f32) = (0.4, 2.);

/// How many rows up a picture that text flows around is looked for.
const FLOWS: usize = 60;

/// The room a picture beside the text keeps from it, in sizes of the words:
/// above it, beside it and below.
const AROUND: (f32, f32, f32) = (0.3, 1.2, 0.6);

/// What stands beside a row, and how far the row goes down to be clear of it.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Flow {
    beside: Beside,
    clear: Pixels,
}

/// The pictures of a row, each with where it is in it.
pub(super) fn images(row: &Row) -> impl Iterator<Item = (usize, &Image)> {
    row.rich.stretches().flat_map(|(range, style)| {
        let image = match style.atom.as_deref().map(|atom| &atom.object) {
            Some(Object::Image(image)) => Some(image),
            _ => None,
        };
        image.into_iter().flat_map(move |image| {
            range
                .clone()
                .step_by(ATOM.len_utf8())
                .map(move |at| (at, image))
        })
    })
}

/// How high each row is about to be, for the note at a version and a width.
pub(super) struct Guesses {
    of: (usize, Pixels),
    rows: Rc<[f32]>,
}

/// The note, filling the room it is given.
pub(super) struct NoteElement {
    pub editor: Entity<Editor>,
}

impl Editor {
    /// The sizes of the pictures in a row, of those known so far.
    pub(super) fn sizes(&self, row: &Row) -> Sizes {
        let held = self.pulled_in(row);
        let sizes: Vec<_> = images(row)
            .map(|(at, image)| match held {
                Some((own, stand)) if own == at => Natural::Held(stand),
                _ => self
                    .pictures
                    .get(&image.url)
                    .map_or(Natural::Unknown, Natural::of),
            })
            .collect();
        if sizes.is_empty() {
            Sizes::default()
        } else {
            Sizes::new(sizes)
        }
    }

    /// Asks for the pictures of a row.
    fn fetch(&mut self, index: usize, window: &mut Window, cx: &mut App) {
        let row = self.editing.document().row(index).clone();
        for (_, image) in images(&row) {
            let picture = match &self.source_of_pictures {
                Some(source) => source.picture(&image.url, window, cx),
                None => Picture::Missing,
            };
            let now = Natural::of(&picture);
            let was = self.pictures.insert(image.url.clone(), picture);
            if row.kind.cell() && was.is_none_or(|was| Natural::of(&was) != now) {
                self.tables.look_again();
            }
        }
    }

    /// Lays out the rows from the one at the top down to the bottom edge.
    /// Gives back where the head and the foot go.
    fn lay_out(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> (Point<Pixels>, Point<Pixels>) {
        self.layouts.next_frame();
        self.flows.clear();
        let unit = self.look.size;
        let (left, width) = self.column(bounds);
        let count = self.editing.document().len();
        if self.top.0 >= count {
            self.top = (count - 1, px(0.));
        }
        // those that flow into sight from above are drawn too
        let above = self.top.0.saturating_sub(FLOWS);
        for index in above..self.top.0 {
            self.fetch(index, window, cx);
        }
        if self.reveal {
            self.reveal = false;
            self.bring_caret(bounds.size.height, width, window);
        }
        if let Some(place) = self.show.take() {
            self.bring_middle(place, bounds.size.height, width, window);
            if self.menu.is_some() {
                // a list is placed by what was drawn before
                window.request_animation_frame();
            }
        }
        let by = std::mem::take(&mut self.scrolled);
        self.scroll_by(by, bounds.size.height, width, window);
        let mut frame = Frame {
            version: self.editing.version(),
            bounds,
            left,
            width,
            unit,
            rows: Vec::new(),
            tables: Vec::new(),
            pictures: Vec::new(),
            bar: None,
            ends: (point(left, px(0.)), point(left, bounds.bottom())),
            words: (bounds.top(), bounds.bottom()),
        };
        self.pictures_above(&mut frame, window);
        let mut y = bounds.top() - self.top.1;
        let over = self.over_first();
        // out of sight it is right over the edge
        frame.ends.0.y = if self.top.0 == 0 {
            y
        } else {
            y.min(bounds.top()) - over
        };
        frame.words.0 = if self.has_head() {
            (frame.ends.0.y + over).max(bounds.top())
        } else {
            bounds.top()
        };
        for index in self.top.0..count {
            if y > bounds.bottom() {
                break;
            }
            self.fetch(index, window, cx);
            y += self.margin_above(index, width, window);
            y += self.place_row(index, y, &mut frame, window);
            if index + 1 == count && self.under_last() > px(0.) {
                frame.ends.1.y = y;
                frame.words.1 = y.min(bounds.bottom());
            }
        }
        frame.bar = self.bar(bounds, width);
        let ends = frame.ends;
        self.frame = Some(frame);
        ends
    }

    /// Puts a row in the frame at `y`, and gives back its height: a cell's is
    /// 0 but for the first of its line, which has all of it.
    fn place_row(
        &mut self,
        index: usize,
        y: Pixels,
        frame: &mut Frame,
        window: &mut Window,
    ) -> Pixels {
        let width = frame.width;
        let document = self.editing.document();
        let row = document.row(index).clone();
        if let (Kind::Cell { line, column }, Some(table)) = (row.kind, document.table(index)) {
            return self.place_cell(index, table.start, (line, column), y, frame, window);
        }
        let layout = self.layout(index, width, window);
        let shift = if row.kind == Kind::Code {
            let seen = width - layout.inset - layout.room.side;
            self.shift(index, layout.wide - seen)
        } else {
            px(0.)
        };
        let words = point(frame.left + layout.inset - shift, y + layout.room.top);
        let height = layout.height;
        let box_left = frame.left + layout.inset - layout.room.side;
        let right = frame.unit
            * row
                .levels
                .iter()
                .map(super::layout::inset_right)
                .sum::<f32>();
        let bounds = Bounds::from_corners(
            point(box_left, y),
            point(frame.left + width - right, y + height),
        );
        self.place_pictures(index, &layout, words, bounds, frame);
        frame.rows.push(Drawn {
            index,
            bounds,
            words,
            layout,
        });
        height
    }

    fn place_cell(
        &mut self,
        index: usize,
        first: usize,
        (line, column): (usize, usize),
        y: Pixels,
        frame: &mut Frame,
        window: &mut Window,
    ) -> Pixels {
        let table = self.table(first, frame.width, window);
        let seen = frame.width - table.inset;
        let shift = self.shift(first, table.width - seen);
        // the cells of a line are all at its top, though only the first one
        // moves what is under it down
        let (_, height) = table.lines[line];
        let top = if column == 0 { y } else { y - height };
        let (left, wide) = table.columns[column];
        let origin = point(frame.left + table.inset - shift, top);
        if frame.tables.last().is_none_or(|last| last.first != first) {
            let (above, _) = table.lines[line];
            frame.tables.push(DrawnTable {
                first,
                origin: point(origin.x, top - above),
                lines: line..line,
                seen: Bounds::from_corners(
                    point(frame.left + table.inset - px(1.), frame.bounds.top()),
                    point(frame.left + frame.width + px(1.), frame.bounds.bottom()),
                ),
                layout: table.clone(),
            });
        }
        if let Some(last) = frame.tables.last_mut() {
            last.lines.end = line + 1;
        }
        let layout = self.layout(index, wide, window);
        let words = origin + point(left + layout.inset, layout.room.top);
        let bounds = Bounds::new(origin + point(left, px(0.)), size(wide, height));
        self.place_pictures(index, &layout, words, bounds, frame);
        frame.rows.push(Drawn {
            index,
            bounds,
            words,
            layout,
        });
        if column == 0 { height } else { px(0.) }
    }

    /// How far the block in `row` is moved sideways, no more than what it has
    /// out of sight.
    fn shift(&self, row: usize, over: Pixels) -> Pixels {
        self.shifts
            .iter()
            .find(|(own, _)| *own == row)
            .map_or(px(0.), |(_, shift)| *shift)
            .clamp(px(0.), over.max(px(0.)))
    }

    /// Moves the block in `row` sideways.
    pub(super) fn set_shift(&mut self, row: usize, shift: Pixels) {
        self.shifts.retain(|(own, _)| *own != row);
        if shift > px(0.) {
            self.shifts.push((row, shift));
        }
    }

    fn place_pictures(
        &self,
        index: usize,
        layout: &Rc<RowLayout>,
        words: gpui::Point<Pixels>,
        bounds: Bounds<Pixels>,
        frame: &mut Frame,
    ) {
        let row = &layout.row;
        let sizes = self.sizes(row);
        let room = bounds.size.width - (words.x - bounds.left()) - layout.room.side;
        let unit = frame.unit;
        for (count, (at, image)) in images(row).enumerate() {
            let place = stand(image, sizes.get(count), room, &self.look);
            let Some((foot, _)) = layout.object(at) else {
                continue;
            };
            let origin = match image.wrap {
                Wrap::Left => point(words.x, words.y + unit * AROUND.0),
                Wrap::Right => point(bounds.right() - place.size.width, words.y + unit * AROUND.0),
                Wrap::Center | Wrap::Full => point(
                    words.x + (room - place.size.width) / 2.,
                    words.y + foot.y - place.size.height,
                ),
                Wrap::Inline => words + foot - point(px(0.), place.size.height),
            };
            frame.pictures.push(DrawnPicture {
                at: Place { row: index, at },
                image: image.clone(),
                bounds: Bounds::new(origin, place.size),
                room,
            });
        }
    }

    /// The pictures of rows above the top that go down into sight.
    fn pictures_above(&mut self, frame: &mut Frame, window: &mut Window) {
        let mut y = frame.bounds.top() - self.top.1;
        for index in (self.top.0.saturating_sub(FLOWS)..self.top.0).rev() {
            y -= self.full_height(index, frame.width, window);
            let row = self.editing.document().row(index).clone();
            if !flows(&row) {
                continue;
            }
            let layout = self.layout(index, frame.width, window);
            let top = y + self.margin_above(index, frame.width, window);
            let words = point(frame.left + layout.inset, top + layout.room.top);
            let right: f32 = row.levels.iter().map(super::layout::inset_right).sum();
            let bounds = Bounds::new(
                point(frame.left + layout.inset, top),
                size(
                    frame.width - layout.inset - frame.unit * right,
                    layout.height,
                ),
            );
            self.place_pictures(index, &layout, words, bounds, frame);
        }
    }

    /// How high each row is about to be, without laying it out: close enough
    /// for a bar, and quick in a note of thousands.
    fn guesses(&self, width: Pixels) -> Rc<[f32]> {
        let version = self.editing.version();
        let mut kept = self.guessed.borrow_mut();
        if let Some(kept) = kept.as_ref().filter(|kept| kept.of == (version, width)) {
            return kept.rows.clone();
        }
        let rows: Rc<[f32]> = self.guess(width).into();
        *kept = Some(Guesses {
            of: (version, width),
            rows: rows.clone(),
        });
        rows
    }

    /// How far the note can be scrolled: its end stops half way up.
    fn scrolls(&self, guesses: &[f32], view: Pixels) -> Pixels {
        let line = self.look.size * self.look.leading;
        let words = line * guesses.iter().sum::<f32>();
        let ends = self.over_first() + self.under_last() + self.look.size * (MARGIN / 2.);
        words + ends - view / 2.
    }

    #[expect(clippy::cast_precision_loss, reason = "it is a guess")]
    fn guess(&self, width: Pixels) -> Vec<f32> {
        let letters = (width / (self.look.size * 0.5)).max(1.);
        self.editing
            .document()
            .rows()
            .map(|row| {
                if let Kind::Cell { column, .. } = row.kind {
                    return if column == 0 { 1.4 } else { 0. };
                }
                let text = row.rich.text();
                let breaks = text.bytes().filter(|b| *b == b'\n').count();
                let boxed = if row.kind == Kind::Code { 2.4 } else { 0. };
                let pictures = images(row).count() as f32 * 8.;
                let wrapped = (text.len() as f32 / letters).floor();
                wrapped + breaks as f32 + scale(row) + boxed + pictures
            })
            .collect()
    }

    fn bar(&self, bounds: Bounds<Pixels>, width: Pixels) -> Option<Bar> {
        let unit = self.look.size;
        let guesses = self.guesses(width);
        let line = unit * self.look.leading;
        let past = self.scrolls(&guesses, bounds.size.height);
        if past <= bounds.size.height / 2. {
            return None;
        }
        let mut above = line * guesses[..self.top.0].iter().sum::<f32>() + self.top.1;
        if self.top.0 > 0 {
            above += self.over_first();
        }
        let track = Bounds::new(
            point(bounds.right() - unit * (BAR.0 + 0.2), bounds.top()),
            size(unit * BAR.0, bounds.size.height),
        );
        let tall = (bounds.size.height * (bounds.size.height / (past + bounds.size.height)))
            .max(unit * BAR.1);
        let free = bounds.size.height - tall;
        let y = track.top() + free * (above / past).clamp(0., 1.);
        Some(Bar {
            track,
            thumb: Bounds::new(point(track.left(), y), size(track.size.width, tall)),
        })
    }

    /// Goes to a part of the note, from 0 at its top to 1.
    pub(super) fn go_to_part(&mut self, part: f32, width: Pixels, view: Pixels) {
        let guesses = self.guesses(width);
        let line = self.look.size * self.look.leading;
        let mut left = self.scrolls(&guesses, view) * part;
        let last = guesses.len() - 1;
        let mut row = 0;
        // the first row has what is over it
        let mut high = self.over_first() + line * guesses[0];
        while row < last && left > high {
            left -= high;
            row += 1;
            high = line * guesses[row];
        }
        self.top = (row, left);
    }

    /// The row laid out where it is, beside the pictures that are there.
    pub(super) fn layout(
        &mut self,
        index: usize,
        width: Pixels,
        window: &mut Window,
    ) -> Rc<RowLayout> {
        let beside = self.flow(index, width, window).beside;
        self.layout_beside(index, width, beside, window)
    }

    /// The margin for the numbers of lines in the raw view: as wide as the
    /// last one, of three digits at least.
    pub(super) fn gutter(&self) -> Pixels {
        let document = self.editing.document();
        if !document.raw() {
            return px(0.);
        }
        #[expect(clippy::cast_precision_loss, reason = "a few digits")]
        let digits = (document.len().ilog10() + 1).max(3) as f32;
        self.look.size * (digits * 0.44 + 1.2)
    }

    fn layout_beside(
        &mut self,
        index: usize,
        width: Pixels,
        beside: Beside,
        window: &mut Window,
    ) -> Rc<RowLayout> {
        let row = self.editing.document().row(index).clone();
        let fit = Fit {
            width,
            beside,
            sizes: self.sizes(&row),
            gutter: self.gutter(),
        };
        let marked = self.marked_in(index);
        self.layouts
            .get(&row, fit, &self.look, marked.as_ref(), window)
    }

    /// What stands beside a row. Rows in a box, and tables, go under it.
    fn flow(&mut self, index: usize, width: Pixels, window: &mut Window) -> Flow {
        let document = self.editing.document();
        if document.row(index).kind.cell() {
            return Flow::default();
        }
        if let Some(flow) = self.flows.get(&index) {
            return *flow;
        }
        let from = index.saturating_sub(FLOWS);
        let Some(first) = (from..=index).find(|row| flows(document.row(*row))) else {
            return Flow::default();
        };
        let mut beside = Beside::default();
        for row in first..=index {
            let boxed = self.boxed(row);
            let mut clear = px(0.);
            if boxed {
                clear = beside.left_until.max(beside.right_until).max(px(0.));
                beside = Beside::default();
            }
            self.add_flows(row, width, &mut beside);
            let flow = Flow { beside, clear };
            self.flows.insert(row, flow);
            if row < index {
                let mut by = self.row_height(row, width, beside, window);
                by += self.plain_margin(row + 1);
                for until in [&mut beside.left_until, &mut beside.right_until] {
                    *until = (*until - by).max(px(0.));
                }
            }
        }
        self.flows.get(&index).copied().unwrap_or_default()
    }

    /// Adds the pictures of a row that the text goes beside.
    fn add_flows(&self, index: usize, width: Pixels, beside: &mut Beside) {
        let row = self.editing.document().row(index);
        if !flows(row) {
            return;
        }
        let unit = self.look.size;
        let inset = unit * row.levels.iter().map(super::layout::inset).sum::<f32>();
        let sizes = self.sizes(row);
        for (count, (_, image)) in images(row).enumerate() {
            let place = stand(image, sizes.get(count), width - inset, &self.look);
            let wide = place.size.width + unit * AROUND.1;
            let until = place.size.height + unit * (AROUND.0 + AROUND.2);
            match image.wrap {
                Wrap::Left => {
                    beside.left = wide.max(beside.left);
                    beside.left_until = until.max(beside.left_until);
                }
                Wrap::Right => {
                    beside.right = wide.max(beside.right);
                    beside.right_until = until.max(beside.right_until);
                }
                _ => {}
            }
        }
    }

    fn row_height(
        &mut self,
        index: usize,
        width: Pixels,
        beside: Beside,
        window: &mut Window,
    ) -> Pixels {
        let document = self.editing.document();
        if let (Kind::Cell { line, column }, Some(table)) =
            (document.row(index).kind, document.table(index))
        {
            if column > 0 {
                return px(0.);
            }
            return self.table(table.start, width, window).lines[line].1;
        }
        self.layout_beside(index, width, beside, window).height
    }

    /// Whether a row is in a box, or a cell.
    fn boxed(&self, index: usize) -> bool {
        let row = self.editing.document().row(index);
        let own = matches!(
            row.kind,
            Kind::Code | Kind::Math | Kind::Block | Kind::Divider | Kind::Cell { .. }
        );
        own || row
            .levels
            .iter()
            .any(|level| matches!(level, Level::Callout(_) | Level::Fold(_)))
    }

    fn margin_above(&mut self, index: usize, width: Pixels, window: &mut Window) -> Pixels {
        self.plain_margin(index) + self.flow(index, width, window).clear
    }

    /// Room over a row: the note's own at its top, and around blocks in a
    /// box, whose edge would touch the words otherwise.
    fn plain_margin(&self, index: usize) -> Pixels {
        let unit = self.look.size;
        let document = self.editing.document();
        let row = document.row(index);
        let opened = |shared: usize| -> f32 {
            row.levels
                .iter()
                .skip(shared)
                .map(|level| inside(level).0)
                .sum()
        };
        let Some(above) = index.checked_sub(1) else {
            return self.over_first() + unit * opened(0);
        };
        let shared = document.shared(above, index);
        let over = document.row(above);
        let closed: f32 = over
            .levels
            .iter()
            .skip(shared)
            .map(|level| inside(level).1)
            .sum();
        let own = |row: &Row| {
            matches!(
                row.kind,
                Kind::Code | Kind::Math | Kind::Block | Kind::Divider
            )
        };
        // from one cell to the next there is none
        let table = match (row.kind, over.kind) {
            (Kind::Cell { line, column }, _) => (line, column) == (0, 0),
            (_, Kind::Cell { .. }) => true,
            _ => false,
        };
        let opened = opened(shared);
        let boxed = own(row) || own(over) || table || opened > 0. || closed > 0.;
        let around = if boxed {
            self.look.leading - 1.
        } else if over.kind == Kind::Title {
            0.25
        } else {
            0.
        };
        let lines = document.lines_above(index);
        #[expect(clippy::cast_precision_loss, reason = "a few lines")]
        let empty = lines as f32 * self.look.leading;
        // words right under others are as close as their lines are
        let under = lines == 0 && over.kind.text() && row.kind == Kind::Paragraph;
        let close = under && (!over.rich.is_empty() || row.rich.is_empty());
        let apart = if self.look.even || close {
            0.
        } else {
            apart(over, row, shared, self.look.leading)
        };
        unit * (opened + closed + empty + around.max(apart))
    }

    pub(super) fn full_height(
        &mut self,
        index: usize,
        width: Pixels,
        window: &mut Window,
    ) -> Pixels {
        let flow = self.flow(index, width, window);
        let own = self.plain_margin(index)
            + flow.clear
            + self.row_height(index, width, flow.beside, window);
        if index == self.last_top() {
            own + self.under_last()
        } else {
            own
        }
    }

    /// Moves the note under the window, no further than its ends.
    fn scroll_by(&mut self, by: Pixels, view: Pixels, width: Pixels, window: &mut Window) {
        let count = self.editing.document().len();
        let last = self.last_top();
        let (mut row, mut offset) = self.top;
        offset += by;
        // the top is never in the middle of a line of cells
        while let Kind::Cell { column: 1.., .. } = self.editing.document().row(row).kind {
            row -= 1;
        }
        while offset < px(0.) {
            if row == 0 {
                offset = px(0.);
                break;
            }
            row -= 1;
            offset += self.full_height(row, width, window);
        }
        loop {
            let height = self.full_height(row, width, window);
            if offset < height || row >= last {
                break;
            }
            offset -= height;
            row += 1;
        }
        // the end of the note stops half way up, so that writing there is
        // not at the very bottom
        let mut left = -offset;
        for below in row..count {
            left += self.full_height(below, width, window);
            if left >= view / 2. {
                break;
            }
        }
        let mut lack = view / 2. - left;
        if lack > px(0.) && (row > 0 || offset > px(0.)) {
            while lack > px(0.) {
                if offset >= lack {
                    offset -= lack;
                    break;
                }
                lack -= offset;
                offset = px(0.);
                if row == 0 {
                    break;
                }
                row -= 1;
                offset = self.full_height(row, width, window);
            }
        }
        while let Kind::Cell { column: 1.., .. } = self.editing.document().row(row).kind {
            row -= 1;
        }
        self.top = (row, offset);
    }

    /// How far under the top of `row`, its margin counted, the caret at `at`
    /// is, with the height of its line.
    fn caret_in(
        &mut self,
        place: Place,
        width: Pixels,
        window: &mut Window,
    ) -> (usize, Pixels, Pixels) {
        let document = self.editing.document();
        let mut row = place.row;
        let mut own = width;
        if let (Kind::Cell { column, .. }, Some(table)) =
            (document.row(row).kind, document.table(row))
        {
            own = self.table(table.start, width, window).columns[column].1;
            row -= column;
        }
        let layout = self.layout(place.row, own, window);
        let (at, line) = layout.caret(place.at);
        let inside = self.margin_above(row, width, window) + layout.room.top + at.y;
        (row, inside, line)
    }

    /// Scrolls so that the caret is in sight, as little as needed.
    fn bring_caret(&mut self, view: Pixels, width: Pixels, window: &mut Window) {
        let place = self.editing.selection().head;
        self.bring_across(place, width, window);
        let (caret, inside, line) = self.caret_in(place, width, window);
        let whole = std::mem::take(&mut self.room.whole_head);
        if whole && inside + line * 1.5 <= view {
            self.top = (0, px(0.));
            return;
        }
        let (row, offset) = self.top;
        if caret < row || caret == row && inside < offset {
            self.top = (caret, (inside - line / 2.).max(px(0.)));
            return;
        }
        // how far down it is, as long as that is not past the edge
        let mut y = inside - offset;
        for above in row..caret {
            y += self.full_height(above, width, window);
            if y > view * 2. {
                break;
            }
        }
        let limit = view - line * 1.5;
        if y <= limit {
            return;
        }
        // up from the caret until the window is full
        let mut room = limit - inside;
        let mut top = caret;
        while room > px(0.) && top > 0 {
            top -= 1;
            room -= self.full_height(top, width, window);
        }
        self.top = (top, (-room).max(px(0.)));
    }

    /// Scrolls `place` to the middle, when it is out of sight or close to an
    /// edge.
    fn bring_middle(&mut self, place: Place, view: Pixels, width: Pixels, window: &mut Window) {
        self.bring_across(place, width, window);
        let (caret, inside, line) = self.caret_in(place, width, window);
        let (row, offset) = self.top;
        let near = (self.look.size * 6.).min(view / 4.);
        let mut y = inside - offset;
        for above in row..caret {
            y += self.full_height(above, width, window);
            if y > view * 2. {
                break;
            }
        }
        if caret >= row && y >= near && y <= view - near - line {
            return;
        }
        let mut room = view / 2. - inside;
        let mut top = caret;
        while room > px(0.) && top > 0 {
            top -= 1;
            room -= self.full_height(top, width, window);
        }
        self.top = (top, (-room).max(px(0.)));
    }

    /// Moves a block that is wider than the note so that the caret in it is
    /// in sight.
    fn bring_across(&mut self, place: Place, width: Pixels, window: &mut Window) {
        let document = self.editing.document();
        let row = document.row(place.row).clone();
        let (first, x, seen, over) = match (row.kind, document.table(place.row)) {
            (Kind::Code, _) => {
                let layout = self.layout(place.row, width, window);
                let seen = width - layout.inset - layout.room.side;
                let x = layout.caret(place.at).0.x;
                (place.row, x, seen, layout.wide - seen)
            }
            (Kind::Cell { column, .. }, Some(cells)) => {
                let table = self.table(cells.start, width, window);
                let (left, wide) = table.columns[column];
                let layout = self.layout(place.row, wide, window);
                let x = left + layout.inset + layout.caret(place.at).0.x;
                let seen = width - table.inset;
                (cells.start, x, seen, table.width - seen)
            }
            _ => return,
        };
        let near = self.look.size;
        let shift = self.shift(first, over);
        if x < shift + near {
            self.set_shift(first, (x - near).max(px(0.)));
        } else if x > shift + seen - near {
            self.set_shift(first, x - seen + near);
        }
    }
}

/// The room between two rows that are not close together, in sizes of the
/// words: paragraphs, and more around headings and after lists. The items of
/// a list stay close.
fn apart(over: &Row, row: &Row, shared: usize, leading: f32) -> f32 {
    if row.kind == Kind::Source || row.kind.cell() && over.kind.cell() {
        return 0.;
    }
    let heading = |row: &Row, part: f32| match row.kind {
        Kind::Heading(_) => part * scale(row),
        _ => 0.,
    };
    let headings = heading(over, 0.4).max(heading(row, 1.4));
    let around = &row.levels[..shared];
    let inside = around.iter().any(|level| !matches!(level, Level::Quote));
    let same_list = match (over.levels.get(shared), row.levels.get(shared)) {
        (Some(Level::Item(a)), Some(Level::Item(b))) => a.marker.same_list(b.marker),
        _ => false,
    };
    if inside || same_list {
        return headings;
    }
    // a list or a quote that ends leaves a line's height under it
    let ended = if over.levels.len() > shared { 1. } else { 0. };
    ((leading - 1.) * 1.15).max(ended).max(headings)
}

/// The room a callout or a section leaves above and below what is in it, in
/// sizes of the words.
pub(super) fn inside(level: &Level) -> (f32, f32) {
    match level {
        Level::Callout(_) => (0.75, 0.75),
        Level::Fold(_) => (0.5, 0.75),
        Level::Quote | Level::Item(_) => (0., 0.),
    }
}

/// Whether text goes beside a picture of the row.
fn flows(row: &Row) -> bool {
    images(row).any(|(_, image)| matches!(image.wrap, Wrap::Left | Wrap::Right))
}

impl Element for NoteElement {
    type RequestLayoutState = ();
    type PrepaintState = Ends;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Ends {
        let mut ends = Ends::lay(&self.editor, bounds, window, cx);
        let places = self.editor.update(cx, |editor, cx| {
            let focused = editor.focus.is_focused(window);
            editor.wake(focused, window.is_window_active(), cx);
            editor.set_ends(ends.heights());
            let places = editor.lay_out(bounds, window, cx);
            editor.look_at_words(cx);
            places
        });
        ends.place(places, bounds, window, cx);
        ends
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        ends: &mut Ends,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.editor.read(cx).focus.clone();
        window.handle_input(
            &focus,
            ElementInputHandler::new(bounds, self.editor.clone()),
            cx,
        );
        let editor = self.editor.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
            if phase.bubble() {
                editor.update(cx, |editor, cx| editor.mouse_move(event, cx));
            }
        });
        let focused = focus.is_focused(window);
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            self.editor
                .update(cx, |editor, cx| editor.draw(focused, window, cx));
        });
        ends.paint(bounds, window, cx);
    }
}
