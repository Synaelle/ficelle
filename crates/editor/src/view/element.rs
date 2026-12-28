// SPDX-License-Identifier: AGPL-3.0-or-later

//! Draws the rows in sight, and what stands beside and behind their words.

use std::ops::Range;
use std::rc::Rc;

use gpui::{
    App, BorderStyle, Bounds, ContentMask, Corners, Edges, Element, ElementId, ElementInputHandler,
    Entity, GlobalElementId, Hsla, InspectorElementId, LayoutId, MouseMoveEvent, PathBuilder,
    Pixels, Point, SharedString, Style, TextRun, Window, fill, font, point, px, quad, relative,
    size,
};

use super::layout::{RowLayout, inset, scale};
use super::{Editor, Look};
use crate::document::Place;
use crate::row::{Item, Kind, Level, Marker};

/// Room around the note, in sizes of the words.
const MARGIN: f32 = 2.;

/// The bar's width, and its shortest length, in sizes of the words.
const BAR: (f32, f32) = (0.4, 2.);

/// The bar that shows how far down the note is.
pub(super) struct Bar {
    /// All the way it can go.
    track: Bounds<Pixels>,
    pub thumb: Bounds<Pixels>,
}

impl Bar {
    /// Whether `position` is on the bar's side of the window.
    pub fn at(&self, position: Point<Pixels>) -> bool {
        position.x >= self.track.left() - self.track.size.width && self.track.bottom() > position.y
    }

    /// How far down the note the bar is with its top at `y`, from 0 to 1.
    pub fn part(&self, y: Pixels) -> f32 {
        let free = self.track.size.height - self.thumb.size.height;
        ((y - self.track.top()) / free.max(px(1.))).clamp(0., 1.)
    }
}

/// A row and where it is on screen.
struct Drawn {
    index: usize,
    top: Pixels,
    layout: Rc<RowLayout>,
}

/// What was drawn, in the window's own places.
pub(super) struct Frame {
    pub bounds: Bounds<Pixels>,
    left: Pixels,
    /// The room rows are laid out in.
    pub width: Pixels,
    unit: Pixels,
    rows: Vec<Drawn>,
    pub bar: Option<Bar>,
}

impl Frame {
    fn words(&self, drawn: &Drawn) -> Point<Pixels> {
        point(
            self.left + drawn.layout.inset,
            drawn.top + drawn.layout.room,
        )
    }

    fn at(&self, y: Pixels) -> Option<&Drawn> {
        let past = self.rows.partition_point(|drawn| drawn.top <= y);
        self.rows.get(past.saturating_sub(1))
    }

    /// The place closest to `position`.
    pub fn place(&self, position: Point<Pixels>) -> Place {
        self.at(position.y)
            .map_or_else(Place::default, |drawn| Place {
                row: drawn.index,
                at: drawn.layout.closest(position - self.words(drawn)),
            })
    }

    /// The character under `position`, and whether it is over words at all.
    pub fn exact(&self, position: Point<Pixels>) -> Option<(Place, bool)> {
        let drawn = self.at(position.y)?;
        let inside = position - self.words(drawn);
        let half = point(self.unit / 4., px(0.));
        let at = drawn.layout.closest(inside - half);
        let place = Place {
            row: drawn.index,
            at,
        };
        Some((place, drawn.layout.over(inside)))
    }

    /// Whether `position` is under the last row.
    pub fn under(&self, position: Point<Pixels>) -> bool {
        self.rows
            .last()
            .is_some_and(|drawn| position.y > drawn.top + drawn.layout.height)
    }

    /// The row whose checkbox is at `position`.
    pub fn checkbox(&self, position: Point<Pixels>) -> Option<usize> {
        let drawn = self.at(position.y)?;
        let item = drawn.layout.row.item()?;
        let own = item.first && item.task.is_some();
        // the finger's room of a checkbox is all of its place
        let to = self.left + drawn.layout.inset;
        let from = to - self.unit * inset(&Level::Item(item.clone()));
        let line = position.y < drawn.top + drawn.layout.line_height;
        (own && line && position.x >= from && position.x < to).then_some(drawn.index)
    }

    /// Where the caret at `place` is.
    pub fn caret(&self, place: Place) -> Option<Bounds<Pixels>> {
        let drawn = self.rows.iter().find(|drawn| drawn.index == place.row)?;
        let layout = &drawn.layout;
        let at = self.words(drawn) + layout.caret(place.at);
        let tall = self.unit * scale(layout.row.kind) * 1.25;
        let width = (self.unit / 16.).max(px(1.));
        Some(Bounds::new(
            at + point(px(0.), (layout.line_height - tall) / 2.),
            size(width, tall),
        ))
    }
}

/// The note, filling the room it is given.
pub(super) struct NoteElement {
    pub editor: Entity<Editor>,
}

impl Editor {
    /// Lays out the rows from the one at the top down to the bottom edge.
    fn lay_out(&mut self, bounds: Bounds<Pixels>, window: &mut Window) {
        self.layouts.next_frame();
        let unit = self.look.size;
        let margin = unit * MARGIN;
        let width = (bounds.size.width - margin * 2.)
            .min(self.look.measure)
            .max(unit * 8.);
        let left = bounds.left() + ((bounds.size.width - width) / 2.).max(margin);
        let count = self.editing.document().len();
        if self.top.0 >= count {
            self.top = (count - 1, px(0.));
        }
        if self.reveal {
            self.reveal = false;
            self.bring_caret(bounds.size.height, width, window);
        }
        let by = std::mem::take(&mut self.scrolled);
        self.scroll_by(by, bounds.size.height, width, window);
        let mut rows = Vec::new();
        let mut y = bounds.top() - self.top.1;
        for index in self.top.0..count {
            if y > bounds.bottom() {
                break;
            }
            y += self.margin_above(index);
            let layout = self.layout(index, width, window);
            let height = layout.height;
            rows.push(Drawn {
                index,
                top: y,
                layout,
            });
            y += height;
        }
        let bar = self.bar(bounds, width);
        self.frame = Some(Frame {
            bounds,
            left,
            width,
            unit,
            rows,
            bar,
        });
    }

    /// How high each row is about to be, without laying it out: close enough
    /// for a bar, and quick in a note of thousands.
    #[expect(clippy::cast_precision_loss, reason = "it is a guess")]
    fn guesses(&self, width: Pixels) -> Vec<f32> {
        let letters = (width / (self.look.size * 0.5)).max(1.);
        self.editing
            .document()
            .rows()
            .map(|row| {
                let text = row.rich.text();
                let breaks = text.bytes().filter(|b| *b == b'\n').count();
                (text.len() as f32 / letters).floor() + breaks as f32 + scale(row.kind)
            })
            .collect()
    }

    fn bar(&self, bounds: Bounds<Pixels>, width: Pixels) -> Option<Bar> {
        let unit = self.look.size;
        let guesses = self.guesses(width);
        let line = unit * self.look.leading;
        let whole = line * guesses.iter().sum::<f32>() + unit * MARGIN;
        // the end of the note can be scrolled half way up
        let past = whole - bounds.size.height / 2.;
        if whole <= bounds.size.height {
            return None;
        }
        let above = line * guesses[..self.top.0].iter().sum::<f32>() + self.top.1;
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
    pub(super) fn go_to_part(&mut self, part: f32, width: Pixels) {
        let guesses = self.guesses(width);
        let mut left = part * guesses.iter().sum::<f32>();
        let last = guesses.len() - 1;
        let mut row = 0;
        while row < last && left > guesses[row] {
            left -= guesses[row];
            row += 1;
        }
        self.top = (row, self.look.size * self.look.leading * left);
    }

    /// Room over a row: the note's own at its top, and around blocks in a
    /// box, whose edge would touch the words otherwise.
    fn margin_above(&self, index: usize) -> Pixels {
        let unit = self.look.size;
        let Some(above) = index.checked_sub(1) else {
            return unit * MARGIN / 2.;
        };
        let document = self.editing.document();
        let boxed = |row: usize| matches!(document.row(row).kind, Kind::Block);
        if boxed(index) || boxed(above) {
            unit * (self.look.leading - 1.)
        } else {
            px(0.)
        }
    }

    fn full_height(&mut self, index: usize, width: Pixels, window: &mut Window) -> Pixels {
        self.margin_above(index) + self.layout(index, width, window).height
    }

    /// Moves the note under the window, no further than its ends.
    fn scroll_by(&mut self, by: Pixels, view: Pixels, width: Pixels, window: &mut Window) {
        let count = self.editing.document().len();
        let (mut row, mut offset) = self.top;
        offset += by;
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
            if offset < height || row + 1 == count {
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
        self.top = (row, offset);
    }

    /// Scrolls so that the caret is in sight, as little as needed.
    fn bring_caret(&mut self, view: Pixels, width: Pixels, window: &mut Window) {
        let head = self.editing.selection().head;
        let layout = self.layout(head.row, width, window);
        let line = layout.line_height;
        let inside = self.margin_above(head.row) + layout.room + layout.caret(head.at).y;
        let (row, offset) = self.top;
        if head.row < row || head.row == row && inside < offset {
            self.top = (head.row, (inside - line / 2.).max(px(0.)));
            return;
        }
        // how far down it is, as long as that is not past the edge
        let mut y = inside - offset;
        for above in row..head.row {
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
        let mut top = head.row;
        while room > px(0.) && top > 0 {
            top -= 1;
            room -= self.full_height(top, width, window);
        }
        self.top = (top, (-room).max(px(0.)));
    }
}

impl Element for NoteElement {
    type RequestLayoutState = ();
    type PrepaintState = ();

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
    ) {
        self.editor
            .update(cx, |editor, _| editor.lay_out(bounds, window));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        (): &mut (),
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
    }
}

impl Editor {
    fn draw(&self, focused: bool, window: &mut Window, cx: &mut App) {
        let Some(frame) = &self.frame else {
            return;
        };
        let look = &self.look;
        let selection = self.editing.selection();
        let selected = selection.range();
        for drawn in &frame.rows {
            let layout = &drawn.layout;
            let origin = frame.words(drawn);
            let row = &layout.row;
            if row.kind == Kind::Block {
                let left = origin.x - layout.room;
                let right = frame.left + frame.width;
                window.paint_quad(quad(
                    Bounds::from_corners(
                        point(left, drawn.top),
                        point(right, drawn.top + layout.height),
                    ),
                    Corners::all(look.size / 2.),
                    look.block,
                    Edges::all(px(1.)),
                    look.border,
                    BorderStyle::Solid,
                ));
            }
            for range in row.rich.ranges(|style| style.code && !style.raw) {
                code(layout, origin, &range, look, window);
            }
            if !selection.is_caret()
                && (selected.start.row..=selected.end.row).contains(&drawn.index)
            {
                let from = if drawn.index == selected.start.row {
                    selected.start.at
                } else {
                    0
                };
                let last = drawn.index == selected.end.row;
                let to = if last {
                    selected.end.at
                } else {
                    row.rich.len()
                };
                for (at, width) in layout.boxes(&(from..to), !last) {
                    let area = Bounds::new(origin + at, size(width, layout.line_height));
                    window.paint_quad(fill(area, look.selection));
                }
            }
            self.beside(drawn, frame, window, cx);
            layout.paint(origin, window, cx);
        }
        if self.editing.document().len() == 1
            && let Some(drawn) = frame.rows.first()
            && drawn.layout.row.rich.is_empty()
            && drawn.layout.row.levels.is_empty()
            && drawn.layout.row.kind == Kind::Paragraph
        {
            let color = look.muted;
            words(
                look.placeholder.clone(),
                color,
                frame.words(drawn),
                look,
                window,
                cx,
            );
        }
        if let Some(bar) = &frame.bar {
            let round = Corners::all(bar.thumb.size.width / 2.);
            window.paint_quad(fill(bar.thumb, look.line.opacity(0.7)).corner_radii(round));
        }
        if focused
            && self.caret_shown
            && let Some(caret) = frame.caret(selection.head)
        {
            window.paint_quad(fill(caret, look.text));
        }
    }

    /// The bars, bullets, numbers and checkboxes before a row's words.
    fn beside(&self, drawn: &Drawn, frame: &Frame, window: &mut Window, cx: &mut App) {
        let look = &self.look;
        let unit = look.size;
        let layout = &drawn.layout;
        let mut x = frame.left;
        let mut depth = 0;
        for level in &layout.row.levels {
            let room = unit * inset(level);
            match level {
                Level::Quote => {
                    let bar = Bounds::new(
                        point(x, drawn.top),
                        size((unit * 3. / 16.).round(), layout.height),
                    );
                    window.paint_quad(fill(bar, look.line));
                }
                Level::Item(item) => {
                    if item.first {
                        let middle = drawn.top + layout.room + layout.line_height / 2.;
                        self.marker(item, depth, point(x, middle), room, layout, window, cx);
                    }
                    depth += 1;
                }
            }
            x += room;
        }
        if layout.row.kind == Kind::Divider {
            let y = (drawn.top + layout.height / 2.).round();
            let line =
                Bounds::from_corners(point(x, y), point(frame.left + frame.width, y + px(1.)));
            window.paint_quad(fill(line, look.line));
        }
    }

    #[expect(clippy::too_many_arguments, reason = "all of it places one sign")]
    fn marker(
        &self,
        item: &Item,
        depth: usize,
        at: Point<Pixels>,
        room: Pixels,
        layout: &RowLayout,
        window: &mut Window,
        cx: &mut App,
    ) {
        let look = &self.look;
        let unit = look.size;
        if let Some(ticked) = item.task {
            return checkbox(point(at.x + unit * 0.4, at.y), ticked, look, window);
        }
        match item.marker {
            Marker::Bullet(_) => {
                let wide = (unit * 0.33).round();
                let left = at.x + room - unit * 0.55 - wide;
                let area = Bounds::new(point(left, at.y - wide / 2.), size(wide, wide));
                let round = if depth > 1 { px(0.) } else { wide / 2. };
                let filled = if depth == 1 {
                    Hsla::transparent_black()
                } else {
                    look.text
                };
                window.paint_quad(quad(
                    area,
                    Corners::all(round),
                    filled,
                    Edges::all(px(1.)),
                    look.text,
                    BorderStyle::Solid,
                ));
            }
            Marker::Number(..) => {
                let text: SharedString = item.marker.write().into();
                let run = plain(text.len(), look.text, look);
                let line = window.text_system().shape_line(text, unit, &[run], None);
                let left = at.x + room - unit * 0.4 - line.width();
                let top = at.y - layout.line_height / 2.;
                let align = gpui::TextAlign::Left;
                let _ = line.paint(
                    point(left, top),
                    layout.line_height,
                    align,
                    None,
                    window,
                    cx,
                );
            }
        }
    }
}

fn plain(len: usize, color: Hsla, look: &Look) -> TextRun {
    TextRun {
        len,
        font: font(look.font.clone()),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

fn words(
    text: SharedString,
    color: Hsla,
    at: Point<Pixels>,
    look: &Look,
    window: &mut Window,
    cx: &mut App,
) {
    let run = plain(text.len(), color, look);
    let line = window
        .text_system()
        .shape_line(text, look.size, &[run], None);
    let height = (look.size * look.leading).round();
    let _ = line.paint(at, height, gpui::TextAlign::Left, None, window, cx);
}

/// The box behind inline code, a word high.
fn code(
    layout: &RowLayout,
    origin: Point<Pixels>,
    range: &Range<usize>,
    look: &Look,
    window: &mut Window,
) {
    let unit = look.size;
    let tall = unit * scale(layout.row.kind) * 1.2;
    for (at, width) in layout.boxes(range, false) {
        let left = point(unit * 0.15, (tall - layout.line_height) / 2.);
        let area = Bounds::new(origin + at - left, size(width + unit * 0.3, tall));
        window.paint_quad(fill(area, look.code).corner_radii(Corners::all(unit / 4.)));
    }
}

fn checkbox(at: Point<Pixels>, ticked: bool, look: &Look, window: &mut Window) {
    let wide = (look.size * 14. / 16.).round();
    let area = Bounds::new(
        point(at.x.round(), (at.y - wide / 2.).round()),
        size(wide, wide),
    );
    let (inside, edge) = if ticked {
        (look.accent, look.accent)
    } else {
        (look.code, look.line)
    };
    window.paint_quad(quad(
        area,
        Corners::all(px(3.)),
        inside,
        Edges::all(px(1.)),
        edge,
        BorderStyle::Solid,
    ));
    if ticked {
        let spot = |x: f32, y: f32| area.origin + point(wide * (x / 16.), wide * (y / 16.));
        let mut tick = PathBuilder::stroke(wide * (2.2 / 16.));
        tick.move_to(spot(3.5, 8.5));
        tick.line_to(spot(6.5, 11.5));
        tick.line_to(spot(12.5, 4.5));
        if let Ok(tick) = tick.build() {
            window.paint_path(tick, look.on_accent);
        }
    }
}
