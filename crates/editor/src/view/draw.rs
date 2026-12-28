// SPDX-License-Identifier: AGPL-3.0-or-later

//! Draws the frame: the boxes behind the words, what stands beside them, the
//! words themselves, pictures and the caret.

use std::ops::Range;

use gpui::{
    App, BorderStyle, Bounds, ContentMask, Corners, Edges, Hsla, PathBuilder, Pixels, Point,
    SharedString, TextRun, Window, fill, font, point, px, quad, size,
};

use super::element::inside;
use super::frame::{Drawn, DrawnTable, Frame};
use super::layout::{RowLayout, inset, inset_right};
use super::overlay::Texts;
use super::pictures::{Natural, Picture, paint, stand};
use super::{Editor, Look};
use crate::document::Place;
use crate::highlight;
use crate::rich::{ATOM, Object};
use crate::row::{Item, Kind, Level, Marker};

/// The mark before the first line of a folded section.
const OPEN: &str = "\u{25be}";

impl Editor {
    pub(super) fn draw(&self, focused: bool, window: &mut Window, cx: &mut App) {
        let Some(frame) = &self.frame else {
            return;
        };
        self.boxes(frame, window);
        for table in &frame.tables {
            self.table_back(table, window);
        }
        for drawn in &frame.rows {
            self.draw_row(drawn, frame, window, cx);
        }
        for table in &frame.tables {
            table_lines(table, &self.look, window);
        }
        self.draw_pictures(frame, window, cx);
        self.hint(frame, window, cx);
        if let Some(bar) = &frame.bar {
            let round = Corners::all(bar.thumb.size.width / 2.);
            window.paint_quad(fill(bar.thumb, self.look.line.opacity(0.7)).corner_radii(round));
        }
        if focused
            && self.caret_shown
            && !self.picks()
            && let Some(drawn) = frame.row(self.editing.selection().head.row)
        {
            clipped(drawn, frame, window, |window| {
                if let Some(caret) = self.caret_now(frame, window) {
                    window.paint_quad(fill(caret, self.look.text));
                }
            });
        }
    }

    /// The callouts and the folded sections, behind the rows in them.
    fn boxes(&self, frame: &Frame, window: &mut Window) {
        let document = self.editing.document();
        let unit = self.look.size;
        let deepest = frame
            .rows
            .iter()
            .map(|drawn| drawn.layout.row.levels.len())
            .max();
        // from the outside in
        for depth in 0..deepest.unwrap_or(0) {
            let mut index = 0;
            while let Some(first) = frame.rows.get(index) {
                index += 1;
                let Some(level) = first.layout.row.levels.get(depth) else {
                    continue;
                };
                if !matches!(level, Level::Callout(_) | Level::Fold(_)) {
                    continue;
                }
                let mut last = first;
                while let Some(next) = frame.rows.get(index)
                    && document.shared(last.index, next.index) > depth
                {
                    last = next;
                    index += 1;
                }
                let levels = &first.layout.row.levels;
                let room = |part: fn(&Level) -> f32, levels: &[Level]| {
                    unit * levels.iter().map(part).sum::<f32>()
                };
                let starts =
                    first.index == 0 || document.shared(first.index - 1, first.index) <= depth;
                let ends = last.index + 1 == document.len()
                    || document.shared(last.index, last.index + 1) <= depth;
                // what goes on out of sight is drawn past the edge
                let past = unit * 2.;
                let top = if starts {
                    let opened = if first.index == 0 {
                        0
                    } else {
                        document.shared(first.index - 1, first.index)
                    };
                    let from = opened.max(depth);
                    first.bounds.top() - room(|level| inside(level).0, &levels[from..])
                } else {
                    frame.bounds.top() - past
                };
                let bottom = if ends {
                    let levels = &last.layout.row.levels;
                    last.bounds.bottom() + room(|level| inside(level).1, &levels[depth..])
                } else {
                    frame.bounds.bottom() + past
                };
                let area = Bounds::from_corners(
                    point(frame.left + room(inset, &levels[..depth]), top),
                    point(
                        frame.left + frame.width - room(inset_right, &levels[..depth]),
                        bottom,
                    ),
                );
                self.draw_box(level, area, window);
            }
        }
    }

    fn draw_box(&self, level: &Level, area: Bounds<Pixels>, window: &mut Window) {
        let look = &self.look;
        let round = Corners::all(look.size / 2.);
        if let Level::Callout(callout) = level {
            let color = look.callout(&callout.kind);
            window.paint_quad(quad(
                area,
                round,
                color.opacity(0.09),
                Edges {
                    left: (look.size * 3. / 16.).round(),
                    ..Edges::default()
                },
                color,
                BorderStyle::Solid,
            ));
        } else {
            window.paint_quad(quad(
                area,
                round,
                Hsla::transparent_black(),
                Edges::all(px(1.)),
                look.border,
                BorderStyle::Solid,
            ));
        }
    }

    /// The header of a table and the cells selected in it.
    fn table_back(&self, table: &DrawnTable, window: &mut Window) {
        let layout = &table.layout;
        window.with_content_mask(Some(ContentMask { bounds: table.seen }), |window| {
            if table.lines.contains(&0) {
                let (top, height) = layout.lines[0];
                let area = Bounds::new(
                    table.origin + point(px(0.), top),
                    size(layout.width, height),
                );
                window.paint_quad(fill(area, self.look.code));
            }
            if let Some(cells) = self.editing.cells(false)
                && cells.table.start == table.first
            {
                for line in cells.lines.clone() {
                    for column in cells.columns.clone() {
                        let (top, height) = layout.lines[line];
                        let (left, width) = layout.columns[column];
                        let area =
                            Bounds::new(table.origin + point(left, top), size(width, height));
                        window.paint_quad(fill(area, self.look.accent.opacity(0.18)));
                    }
                }
            }
        });
    }

    fn draw_row(&self, drawn: &Drawn, frame: &Frame, window: &mut Window, cx: &mut App) {
        let look = &self.look;
        let layout = &drawn.layout;
        let row = &layout.row;
        if matches!(row.kind, Kind::Block | Kind::Code | Kind::Math) {
            window.paint_quad(quad(
                drawn.bounds,
                Corners::all(look.size / 2.),
                look.block,
                Edges::all(px(1.)),
                look.border,
                BorderStyle::Solid,
            ));
        }
        self.beside(drawn, frame, window, cx);
        clipped(drawn, frame, window, |window| {
            for range in row
                .rich
                .ranges(|style| style.code && !style.raw && style.atom.is_none())
                .into_iter()
                .chain(formulas(row))
            {
                code(layout, drawn.words, &range, look, window);
            }
            self.draw_found(drawn, window);
            self.draw_selection(drawn, window);
            self.draw_misspelled(drawn, window);
            layout.paint(drawn.words, window, cx);
            self.draw_signs(drawn, window, cx);
        });
        if row.kind == Kind::Code {
            self.draw_language(drawn, frame, window, cx);
        }
    }

    fn draw_selection(&self, drawn: &Drawn, window: &mut Window) {
        for area in self.selected_in(drawn) {
            window.paint_quad(fill(area, self.look.selection));
        }
    }

    /// The boxes behind what is selected in a row. None for cells and a
    /// picture selected alone, which show it otherwise.
    pub(super) fn selected_in(&self, drawn: &Drawn) -> Vec<Bounds<Pixels>> {
        let selection = self.editing.selection();
        let selected = selection.range();
        let within = (selected.start.row..=selected.end.row).contains(&drawn.index);
        // a picture has its outline, and is not where its sign is in the line
        let marked = self.picks() || self.editing.cells(false).is_some();
        if selection.is_caret() || !within || marked {
            return Vec::new();
        }
        let from = if drawn.index == selected.start.row {
            selected.start.at
        } else {
            0
        };
        let last = drawn.index == selected.end.row;
        let to = if last {
            selected.end.at
        } else {
            drawn.layout.row.rich.len()
        };
        let boxes = drawn.layout.boxes(&(from..to), !last);
        let placed = |(at, size)| Bounds::new(drawn.words + at, size);
        boxes.into_iter().map(placed).collect()
    }

    fn draw_found(&self, drawn: &Drawn, window: &mut Window) {
        for (index, (row, range)) in self.found.iter().enumerate() {
            if *row != drawn.index {
                continue;
            }
            let color = if self.current == Some(index) {
                self.look.accent
            } else {
                self.look.found
            };
            for (at, size) in drawn.layout.boxes(range, false) {
                window.paint_quad(fill(Bounds::new(drawn.words + at, size), color));
            }
        }
    }

    /// The labels of footnotes and the dots under links to notes.
    fn draw_signs(&self, drawn: &Drawn, window: &mut Window, cx: &mut App) {
        let look = &self.look;
        let layout = &drawn.layout;
        for (range, style) in layout.row.rich.stretches() {
            let Some(atom) = &style.atom else {
                continue;
            };
            for at in range.step_by(ATOM.len_utf8()) {
                match &atom.object {
                    Object::Footnote(label) => {
                        let Some((foot, _)) = layout.object(at) else {
                            continue;
                        };
                        let small = layout.size * 0.75;
                        let top = foot.y - layout.line_height - layout.size * 0.3;
                        words(
                            format!("[{label}]").into(),
                            look.accent,
                            drawn.words + point(foot.x, top),
                            (small, layout.line_height),
                            look.font.clone(),
                            window,
                            cx,
                        );
                    }
                    Object::Note { .. } => {
                        for (from, size) in layout.boxes(&(at..at + ATOM.len_utf8()), false) {
                            let y = from.y + (size.height + layout.size) / 2.;
                            dots(drawn.words + point(from.x, y), size.width, look, window);
                        }
                    }
                    Object::Image(_) => {}
                }
            }
        }
    }

    fn draw_pictures(&self, frame: &Frame, window: &mut Window, cx: &mut App) {
        let selected = self.editing.selection().range();
        let missing = Picture::Missing;
        for drawn in &frame.pictures {
            let picture = self.pictures.get(&drawn.image.url).unwrap_or(&missing);
            let natural = self
                .pulled(drawn.at)
                .map_or_else(|| Natural::of(picture), Natural::Held);
            let place = stand(&drawn.image, natural, drawn.room, &self.look);
            let bounds = frame.seen(drawn.at.row);
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                paint(
                    &drawn.image,
                    picture,
                    &place,
                    drawn.bounds,
                    (&self.look, &self.texts.on_the_web),
                    window,
                    cx,
                );
            });
            let end = Place {
                at: drawn.at.at + ATOM.len_utf8(),
                ..drawn.at
            };
            if selected.start <= drawn.at && end <= selected.end {
                let alone = selected.start == drawn.at && selected.end == end;
                if !alone {
                    window.paint_quad(fill(drawn.bounds, self.look.selection));
                }
            }
        }
        self.draw_handles(frame, window, cx);
    }

    /// The word for the language of a block of code, in its corner.
    fn draw_language(&self, drawn: &Drawn, frame: &Frame, window: &mut Window, cx: &mut App) {
        let look = &self.look;
        let word = &drawn.layout.row.language;
        let name = language_name(word, &self.texts);
        let area = frame.language(drawn);
        let small = look.size * 0.75;
        let run = TextRun {
            len: name.len(),
            font: font(look.ui_font.clone()),
            color: look.muted,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = window.text_system().shape_line(name, small, &[run], None);
        let arrow = look.size * 0.8;
        let left = area.right() - arrow - look.size * 0.25 - line.width();
        let align = gpui::TextAlign::Left;
        let mask = ContentMask { bounds: area };
        window.with_content_mask(Some(mask), |window| {
            let at = point(left.max(area.left()), area.top());
            let _ = line.paint(at, area.size.height, align, None, window, cx);
        });
        let middle = area.origin.y + area.size.height / 2.;
        let tip = point(area.right() - arrow / 2., middle + look.size * 0.12);
        let wide = look.size * 0.22;
        let mut path = PathBuilder::stroke(px(1.2));
        path.move_to(tip - point(wide, wide));
        path.line_to(tip);
        path.line_to(tip + point(wide, -wide));
        if let Ok(path) = path.build() {
            window.paint_path(path, look.muted);
        }
    }

    /// What an empty note says.
    fn hint(&self, frame: &Frame, window: &mut Window, cx: &mut App) {
        let look = &self.look;
        if self.editing.document().len() == 1
            && let Some(drawn) = frame.rows.first()
            && drawn.layout.row.rich.is_empty()
            && drawn.layout.row.levels.is_empty()
            && drawn.layout.row.kind == Kind::Paragraph
        {
            let text = look.placeholder.clone();
            let sizes = (look.size, drawn.layout.line_height);
            words(
                text,
                look.muted,
                drawn.words,
                sizes,
                look.font.clone(),
                window,
                cx,
            );
        }
        // a callout with no title of its own is called by what it is
        for drawn in &frame.rows {
            let row = &drawn.layout.row;
            if let (Kind::Title, true, Some(Level::Callout(callout))) =
                (row.kind, row.rich.is_empty(), row.levels.last())
            {
                let mut letters = callout.kind.chars();
                let first = letters.next().map(|c| c.to_uppercase().to_string());
                let text = first.unwrap_or_default() + letters.as_str();
                let run = TextRun {
                    len: text.len(),
                    font: font(look.font.clone()).bold(),
                    color: look.callout(&callout.kind),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let line = window
                    .text_system()
                    .shape_line(text.into(), look.size, &[run], None);
                let height = drawn.layout.line_height;
                let align = gpui::TextAlign::Left;
                let _ = line.paint(drawn.words, height, align, None, window, cx);
            }
        }
    }

    /// The bars, bullets, numbers and checkboxes before a row's words.
    fn beside(&self, drawn: &Drawn, frame: &Frame, window: &mut Window, cx: &mut App) {
        let look = &self.look;
        let unit = look.size;
        let layout = &drawn.layout;
        let row = &layout.row;
        if matches!(row.kind, Kind::Cell { line, column } if line > 0 || column > 0) {
            return;
        }
        let mut x = frame.left;
        let mut depth = 0;
        for level in &row.levels {
            let room = unit * inset(level);
            match level {
                Level::Quote => {
                    let bar = Bounds::new(
                        point(x, drawn.bounds.top()),
                        size((unit * 3. / 16.).round(), drawn.bounds.size.height),
                    );
                    window.paint_quad(fill(bar, look.line));
                }
                Level::Item(item) => {
                    if item.first {
                        let middle = drawn.words.y + layout.line_height / 2.;
                        self.marker(item, depth, point(x, middle), room, layout, window, cx);
                    }
                    depth += usize::from(item.marker != Marker::Note);
                }
                Level::Callout(_) | Level::Fold(_) => {}
            }
            x += room;
        }
        if row.kind == Kind::Source {
            let number = (drawn.index + 1).to_string();
            let run = plain(number.len(), look.muted, look.code_font.clone());
            let line = window
                .text_system()
                .shape_line(number.into(), layout.size, &[run], None);
            let at = drawn.words - point(line.width() + unit * 0.9, px(0.));
            let align = gpui::TextAlign::Left;
            let _ = line.paint(at, layout.line_height, align, None, window, cx);
        }
        if row.kind == Kind::Summary {
            let sizes = (unit, layout.line_height);
            let at = drawn.words - point(unit * 0.95, px(0.));
            words(
                OPEN.into(),
                look.muted,
                at,
                sizes,
                look.code_font.clone(),
                window,
                cx,
            );
        }
        if row.kind == Kind::Divider {
            let y = drawn.bounds.center().y.round();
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
        let top = at.y - layout.line_height / 2.;
        let (text, color, size) = match item.marker {
            Marker::Bullet(_) => return bullet(at, room, depth, look, window),
            Marker::Number(..) => (item.marker.write(), look.text, unit),
            Marker::Note => {
                let label = item.label.as_deref().unwrap_or_default();
                let sizes = (layout.size, layout.line_height);
                return words(
                    format!("{label}.").into(),
                    look.muted,
                    point(at.x, top),
                    sizes,
                    look.font.clone(),
                    window,
                    cx,
                );
            }
        };
        let run = plain(text.len(), color, look.font.clone());
        let line = window
            .text_system()
            .shape_line(text.into(), size, &[run], None);
        let left = at.x + room - unit * 0.4 - line.width();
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

/// Draws a row where it is seen: a block wider than the note only shows a
/// part of itself.
fn clipped(drawn: &Drawn, frame: &Frame, window: &mut Window, draw: impl FnOnce(&mut Window)) {
    let bounds = match drawn.layout.row.kind {
        Kind::Code => drawn.bounds,
        Kind::Cell { .. } => {
            let table = frame.tables.iter().rev().find(|t| t.first <= drawn.index);
            match table {
                Some(table) => table.seen,
                None => return draw(window),
            }
        }
        _ => return draw(window),
    };
    window.with_content_mask(Some(ContentMask { bounds }), draw);
}

/// The lines between the cells of a table and around it.
fn table_lines(table: &DrawnTable, look: &Look, window: &mut Window) {
    let layout = &table.layout;
    let first = layout.lines[table.lines.start].0;
    let (top, height) = layout.lines[table.lines.end - 1];
    let last = top + height;
    window.with_content_mask(Some(ContentMask { bounds: table.seen }), |window| {
        // on whole pixels of the screen, or some would look wider than others
        let scale = window.scale_factor();
        let whole = |at: Pixels| (at * scale).round() / scale;
        let mut line = |from: Point<Pixels>, to: Point<Pixels>| {
            let from = (table.origin + from).map(whole);
            let to = (table.origin + to).map(whole);
            let wide = point(whole(px(1.)), whole(px(1.)));
            let area = Bounds::from_corners(from, to + wide);
            window.paint_quad(fill(area, look.border));
        };
        let across = table.lines.clone().map(|index| layout.lines[index].0);
        for y in across.chain([last]) {
            line(point(px(0.), y), point(layout.width, y));
        }
        for x in layout.columns.iter().map(|(x, _)| *x).chain([layout.width]) {
            line(point(x, first), point(x, last));
        }
    });
}

/// What the language of a block of code is called.
fn language_name(word: &str, texts: &Texts) -> SharedString {
    if word.is_empty() {
        return texts.plain_text.clone();
    }
    let known = highlight::language(word)
        .and_then(|id| highlight::LANGUAGES.iter().find(|(_, own)| *own == id));
    match known {
        Some((name, _)) => (*name).into(),
        None => word.to_owned().into(),
    }
}

/// The formulas in the words of a row, which stand in a box as code does.
fn formulas(row: &crate::row::Row) -> Vec<Range<usize>> {
    if !row.styled() {
        return Vec::new();
    }
    row.rich
        .stretches()
        .filter(|(range, style)| style.raw && row.rich.text()[range.clone()].starts_with('$'))
        .map(|(range, _)| range)
        .collect()
}

fn plain(len: usize, color: Hsla, family: SharedString) -> TextRun {
    TextRun {
        len,
        font: font(family),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

/// Draws a few words, in a size and on a line of a height.
fn words(
    text: SharedString,
    color: Hsla,
    at: Point<Pixels>,
    (size, height): (Pixels, Pixels),
    family: SharedString,
    window: &mut Window,
    cx: &mut App,
) {
    let run = plain(text.len(), color, family);
    let line = window.text_system().shape_line(text, size, &[run], None);
    let _ = line.paint(at, height, gpui::TextAlign::Left, None, window, cx);
}

/// A row of dots, under a link to a note.
fn dots(at: Point<Pixels>, width: Pixels, look: &Look, window: &mut Window) {
    let dot = px(1.);
    let mut x = px(0.);
    while x < width {
        let area = Bounds::new(point((at.x + x).round(), at.y.round()), size(dot, dot));
        window.paint_quad(fill(area, look.link));
        x += dot * 3.;
    }
}

fn bullet(at: Point<Pixels>, room: Pixels, depth: usize, look: &Look, window: &mut Window) {
    let unit = look.size;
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

/// The box behind inline code, a word high.
fn code(
    layout: &RowLayout,
    origin: Point<Pixels>,
    range: &Range<usize>,
    look: &Look,
    window: &mut Window,
) {
    let unit = look.size;
    let tall = layout.size * 1.2;
    for (at, own) in layout.boxes(range, false) {
        let top = at.y + own.height - (layout.line_height + tall) / 2.;
        let area = Bounds::new(
            origin + point(at.x - unit * 0.15, top),
            size(own.width + unit * 0.3, tall),
        );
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
