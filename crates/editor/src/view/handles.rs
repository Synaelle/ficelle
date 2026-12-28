// SPDX-License-Identifier: AGPL-3.0-or-later

//! A picture that is selected: what is drawn around it, what its sides do
//! when they are pulled, and how it is carried somewhere else. Words selected
//! are carried the same way.

mod bar;

use std::sync::Arc;

use gpui::{
    App, BorderStyle, Bounds, Context, Corners, CursorStyle, Edges, Hsla, Modifiers,
    ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Point, Size, Window, fill, point, px, quad, size,
};

use super::frame::{DrawnPicture, Frame};
use super::pictures::{Natural, Place as Stand, cuts, stand};
use super::{Editor, Look};
use crate::document::Place;
use crate::rich::{ATOM, Image, Wrap};
use crate::row::Row;

/// The smallest a picture is made, wide and high.
const LEAST: (Pixels, Pixels) = (px(48.), px(32.));

/// How far the pointer goes before what is held comes with it: no more is a
/// click.
pub(super) const SLOP: f64 = 4.;

/// Around a handle, a press still takes it.
const NEAR: f32 = 3.;

/// A side of a picture or a corner: -1 for the left and the top, 1 for the
/// right and the bottom, 0 for the middle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Grip {
    x: i8,
    y: i8,
}

const fn grip(x: i8, y: i8) -> Grip {
    Grip { x, y }
}

/// Every side and corner, for a crop.
const ALL: [Grip; 8] = [
    grip(-1, -1),
    grip(0, -1),
    grip(1, -1),
    grip(1, 0),
    grip(1, 1),
    grip(0, 1),
    grip(-1, 1),
    grip(-1, 0),
];

impl Grip {
    /// The handles of a picture: those on the sides it can grow to.
    fn of(wrap: Wrap, crops: bool) -> &'static [Self] {
        match wrap {
            Wrap::Full => &[],
            _ if crops => &ALL,
            Wrap::Inline | Wrap::Left => const { &[grip(1, 0), grip(1, 1), grip(0, 1)] },
            Wrap::Right => const { &[grip(-1, 0), grip(-1, 1), grip(0, 1)] },
            Wrap::Center => {
                const { &[grip(-1, 0), grip(1, 0), grip(-1, 1), grip(1, 1), grip(0, 1)] }
            }
        }
    }

    /// Its middle, on the edge of `bounds`.
    fn on(self, bounds: Bounds<Pixels>) -> Point<Pixels> {
        let half = bounds.size / 2.;
        bounds.center()
            + point(
                half.width * f32::from(self.x),
                half.height * f32::from(self.y),
            )
    }

    fn cursor(self) -> CursorStyle {
        match (self.x, self.y) {
            (0, _) => CursorStyle::ResizeUpDown,
            (_, 0) => CursorStyle::ResizeLeftRight,
            (x, y) if x == y => CursorStyle::ResizeUpLeftDownRight,
            _ => CursorStyle::ResizeUpRightDownLeft,
        }
    }
}

/// What of a picture is under the pointer.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) enum Under {
    /// None of it.
    #[default]
    Text,
    /// A link to a note.
    Note,
    Picture(Place),
    Grip(Grip),
    /// The bar over it, and the button there.
    Bar(Option<Wrap>),
}

/// What the button is down on.
pub(super) enum Held {
    /// The words selected, to be put somewhere else.
    Words(Carried),
    /// All of a picture, for the same.
    Whole(Carried),
    /// One of its handles.
    Side(Pulled),
}

pub(super) struct Carried {
    /// Where it was taken.
    pub at: Place,
    from: Point<Pixels>,
    /// It is past the first few pixels.
    pub moving: bool,
    /// Where it lands.
    to: Option<Place>,
}

impl Carried {
    pub fn new(at: Place, from: Point<Pixels>) -> Self {
        Self {
            at,
            from,
            moving: false,
            to: None,
        }
    }
}

pub(super) struct Pulled {
    at: Place,
    grip: Grip,
    /// The sides are cut, the picture stays as large as it is.
    crops: bool,
    from: Point<Pixels>,
    image: Image,
    natural: Natural,
    room: Pixels,
    /// How it was shown at first.
    start: Stand,
    /// How it is shown now.
    now: Option<Stand>,
}

impl Pulled {
    /// The picture with its handle pulled to `position`, and how it is shown.
    fn at(&self, position: Point<Pixels>, free: bool, look: &Look) -> (Image, Stand) {
        let moved = position - self.from;
        if self.crops {
            self.cropped(moved)
        } else {
            self.resized(moved, free, look)
        }
    }

    fn resized(&self, moved: Point<Pixels>, free: bool, look: &Look) -> (Image, Stand) {
        let Size { width, height } = self.start.size;
        let ratio = width / height.max(px(1.));
        // a centred one grows on both sides
        let twice = if self.image.wrap == Wrap::Center {
            2.
        } else {
            1.
        };
        let mut wide = width + moved.x * f32::from(self.grip.x) * twice;
        let high = height + moved.y * f32::from(self.grip.y);
        if !free {
            // the way it was pulled more leads, the other one follows
            let down = (high - height).abs() * ratio > (wide - width).abs();
            if self.grip.x == 0 || self.grip.y != 0 && down {
                wide = high * ratio;
            }
            wide = wide.max(LEAST.1 * ratio);
        }
        let mut image = self.image.clone();
        image.width = Some(whole(wide.min(self.room.floor()).max(LEAST.0)));
        image.height = free.then(|| whole(high.max(LEAST.1)));
        let stand = stand(&image, self.natural, self.room, look);
        (image, stand)
    }

    fn cropped(&self, moved: Point<Pixels>) -> (Image, Stand) {
        let all = self.start.whole;
        let [mut top, mut right, mut bottom, mut left] = cuts(&self.image);
        let (across, down) = (moved.x / all.width, moved.y / all.height);
        let least = (
            (LEAST.0 / all.width).min(1.),
            (LEAST.1 / all.height).min(1.),
        );
        let most = (self.room / all.width).min(1.);
        // what stays has a smallest size, and no more than its room across
        let cut = |part: f32, other: f32, least: f32, most: f32| {
            part.min(1. - other - least).max(1. - other - most).max(0.)
        };
        match self.grip.x {
            -1 => left = cut(left + across, right, least.0, most),
            1 => right = cut(right - across, left, least.0, most),
            _ => {}
        }
        match self.grip.y {
            -1 => top = cut(top + down, bottom, least.1, 1.),
            1 => bottom = cut(bottom - down, top, least.1, 1.),
            _ => {}
        }
        let shown = size(
            all.width * (1. - left - right),
            all.height * (1. - top - bottom),
        );
        let mut image = self.image.clone();
        image.crop = [top, right, bottom, left].map(thousandths);
        image.width = Some(whole(shown.width));
        image.height = image.height.map(|_| whole(shown.height));
        let stand = Stand {
            size: shown,
            whole: all,
            cut: point(all.width * left, all.height * top),
        };
        (image, stand)
    }
}

/// A size as the note keeps it.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a size on screen, above zero"
)]
fn whole(size: Pixels) -> u32 {
    f32::from(size).round() as u32
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "it is from 0 to 1"
)]
fn thousandths(part: f32) -> u16 {
    (part * 1000.).round() as u16
}

impl Editor {
    /// The picture selected alone.
    fn picked<'a>(&self, frame: &'a Frame) -> Option<&'a DrawnPicture> {
        let selected = self.editing.selection().range();
        frame.pictures.iter().find(|drawn| {
            selected.start == drawn.at
                && selected.end.row == drawn.at.row
                && selected.end.at == drawn.at.at + ATOM.len_utf8()
        })
    }

    /// Whether a picture is selected alone: it has its outline then, and no
    /// caret.
    pub(super) fn picks(&self) -> bool {
        let selected = self.editing.selection().range();
        selected.start.row == selected.end.row
            && selected.end.at == selected.start.at + ATOM.len_utf8()
            && self.editing.image(selected.start).is_some()
    }

    /// The address of the picture that is selected alone.
    #[must_use]
    pub fn picked_image(&self) -> Option<&str> {
        let at = self.editing.selection().range().start;
        let image = self.editing.image(at).filter(|_| self.picks());
        image.map(|image| &*image.url)
    }

    /// How the picture at `at` is shown while its handle is held.
    pub(super) fn pulled(&self, at: Place) -> Option<Stand> {
        match &self.held {
            Some(Held::Side(side)) if side.at == at => side.now,
            _ => None,
        }
    }

    /// The same for a picture in `row`, with where it is in it.
    pub(super) fn pulled_in(&self, row: &Row) -> Option<(usize, Stand)> {
        let Some(Held::Side(side)) = &self.held else {
            return None;
        };
        let own = self.editing.document().row(side.at.row);
        side.now
            .filter(|_| std::ptr::eq(Arc::as_ptr(own), row))
            .map(|now| (side.at.at, now))
    }

    fn natural(&self, image: &Image) -> Natural {
        let picture = self.pictures.get(&image.url);
        picture.map_or(Natural::Unknown, Natural::of)
    }

    /// The handles of a picture. One that is not there has no size to change.
    fn grips(&self, drawn: &DrawnPicture, alt: bool) -> &'static [Grip] {
        match self.natural(&drawn.image) {
            Natural::Known(_) => Grip::of(drawn.image.wrap, alt),
            _ => &[],
        }
    }

    pub(super) fn under(&self, position: Point<Pixels>, alt: bool) -> Under {
        let Some(frame) = self.seen() else {
            return Under::Text;
        };
        if let Some(bar) = self.layout_bar(frame)
            && bar.bounds.contains(&position)
        {
            return Under::Bar(bar.button_at(position));
        }
        if let Some(picked) = self.picked(frame) {
            let reach = self.handle_size() / 2. + px(NEAR);
            let away = |grip: &Grip| (grip.on(picked.bounds) - position).magnitude();
            let closest = self
                .grips(picked, alt)
                .iter()
                .filter(|grip| {
                    let off = grip.on(picked.bounds) - position;
                    off.x.abs() <= reach && off.y.abs() <= reach
                })
                .min_by(|a, b| away(a).total_cmp(&away(b)));
            if let Some(grip) = closest {
                return Under::Grip(*grip);
            }
        }
        let picture = frame.picture(position);
        picture
            .filter(|drawn| frame.seen(drawn.at.row).contains(&position))
            .map(|drawn| Under::Picture(drawn.at))
            .or_else(|| self.note_at(position).map(|_| Under::Note))
            .unwrap_or_default()
    }

    /// The pointer is somewhere else, or Alt went down or up.
    pub(super) fn point_at(&mut self, position: Point<Pixels>, alt: bool, cx: &mut Context<Self>) {
        let under = self.under(position, alt);
        if self.under != under {
            self.under = under;
            cx.notify();
        }
    }

    pub(super) fn cursor(&self) -> CursorStyle {
        match self.under {
            Under::Text => CursorStyle::IBeam,
            Under::Note => CursorStyle::PointingHand,
            Under::Picture(_) | Under::Bar(_) => CursorStyle::Arrow,
            Under::Grip(grip) => grip.cursor(),
        }
    }

    /// Takes hold of the picture under the pointer, or of what is around the
    /// one selected. False when there is none.
    pub(super) fn press_picture(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) -> bool {
        match self.under(event.position, event.modifiers.alt) {
            Under::Text | Under::Note => false,
            // it is selected with the words up to it
            Under::Picture(_) if event.modifiers.shift => false,
            Under::Picture(at) => {
                self.pick(at, cx);
                self.held = Some(Held::Whole(Carried::new(at, event.position)));
                true
            }
            Under::Grip(grip) => {
                self.held = self.pull(grip, event).map(Held::Side);
                cx.notify();
                true
            }
            Under::Bar(wrap) => {
                if let Some(wrap) = wrap {
                    self.set_wrap(wrap, cx);
                }
                true
            }
        }
    }

    fn pull(&self, grip: Grip, event: &MouseDownEvent) -> Option<Pulled> {
        let drawn = self.picked(self.seen()?)?;
        let natural = self.natural(&drawn.image);
        Some(Pulled {
            at: drawn.at,
            grip,
            crops: event.modifiers.alt,
            from: event.position,
            image: drawn.image.clone(),
            natural,
            room: drawn.room,
            start: stand(&drawn.image, natural, drawn.room, &self.look),
            now: None,
        })
    }

    /// Changes the note where it is seen: it does not scroll to the caret,
    /// which would take what is held from under the pointer.
    pub(super) fn change_in_sight(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut crate::edit::Editing),
    ) {
        self.change(cx, change);
        self.reveal = false;
    }

    /// Places the picture selected otherwise in the text.
    pub fn set_wrap(&mut self, wrap: Wrap, cx: &mut Context<Self>) {
        let at = self.editing.selection().range().start;
        let Some(image) = self.editing.image(at).filter(|image| image.wrap != wrap) else {
            return;
        };
        let image = Image {
            wrap,
            ..image.clone()
        };
        self.change_in_sight(cx, |editing| editing.set_image(at, image));
    }

    pub(super) fn drag_held(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if event.pressed_button != Some(MouseButton::Left) {
            // let go of where nothing told of it
            return self.let_go(cx);
        }
        self.drag_to(event.position, event.modifiers, cx);
        if matches!(&self.held, Some(Held::Whole(carried) | Held::Words(carried)) if carried.moving)
        {
            self.follow_pointer(event.position.y);
        }
    }

    fn drag_to(&mut self, position: Point<Pixels>, keys: Modifiers, cx: &mut Context<Self>) {
        let landing = self.landing(position, keys.control);
        match &mut self.held {
            Some(Held::Whole(carried) | Held::Words(carried)) => {
                carried.moving |= (position - carried.from).magnitude() > SLOP;
                if !carried.moving {
                    return;
                }
                carried.to = landing;
            }
            Some(Held::Side(side)) => {
                side.now = Some(side.at(position, keys.shift, &self.look).1);
                let row = side.at.row;
                self.lay_table_again(row);
            }
            None => return,
        }
        cx.notify();
    }

    /// Where what is carried would go at `position`: nowhere when it is there
    /// already, or for a picture where there are no words.
    fn landing(&self, position: Point<Pixels>, copies: bool) -> Option<Place> {
        let frame = self.seen()?;
        let to = frame.place(position);
        let carried = match &self.held {
            Some(Held::Words(_)) => {
                let lands = frame.over_note(position) && self.editing.lands(to, copies);
                return lands.then_some(to);
            }
            Some(Held::Whole(carried)) => carried,
            _ => return None,
        };
        let stays = to.row == carried.at.row
            && (carried.at.at..=carried.at.at + ATOM.len_utf8()).contains(&to.at);
        let fits = self.editing.document().row(to.row).styled();
        (frame.over_note(position) && fits && (copies || !stays)).then_some(to)
    }

    /// The columns of a table are as wide as what is in them.
    fn lay_table_again(&mut self, row: usize) {
        if let Some(table) = self.editing.document().table(row) {
            self.tables.lay_again(table.start);
        }
    }

    pub(super) fn let_go(&mut self, cx: &mut Context<Self>) {
        match self.held.take() {
            Some(Held::Side(side)) => self.lay_table_again(side.at.row),
            Some(Held::Whole(_) | Held::Words(_)) => {}
            None => return,
        }
        cx.notify();
    }

    pub(super) fn drop_held(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        let keys = event.modifiers;
        let to = self.landing(event.position, keys.control);
        match &self.held {
            Some(Held::Words(carried)) if carried.moving => {
                if let Some(to) = to {
                    self.change_in_sight(cx, |editing| {
                        editing.move_words(to, keys.control);
                    });
                }
            }
            // it was a click: the caret goes there
            Some(Held::Words(carried)) => {
                let at = carried.at;
                self.change_in_sight(cx, |editing| editing.select(at, at));
            }
            Some(Held::Whole(carried)) if carried.moving => {
                let at = carried.at;
                if let Some(to) = to {
                    self.change_in_sight(cx, |editing| editing.move_image(at, to, keys.control));
                }
            }
            Some(Held::Side(side)) if side.now.is_some() => {
                let at = side.at;
                let (image, _) = side.at(event.position, keys.shift, &self.look);
                if image != side.image {
                    self.change_in_sight(cx, |editing| editing.set_image(at, image));
                }
            }
            _ => {}
        }
        self.let_go(cx);
        self.point_at(event.position, keys.alt, cx);
    }

    /// Alt shows the handles to crop, Shift frees the height, Ctrl copies.
    pub(super) fn keys_held(
        &mut self,
        event: &ModifiersChangedEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let position = window.mouse_position();
        if self.held.is_some() {
            self.drag_to(position, event.modifiers, cx);
        } else if self.picks() {
            self.point_at(position, event.modifiers.alt, cx);
            cx.notify();
        }
    }

    fn handle_size(&self) -> Pixels {
        self.look.size * 10. / 16.
    }

    /// What is around the picture selected alone, and where the one carried
    /// lands.
    pub(super) fn draw_handles(&self, frame: &Frame, window: &mut Window, cx: &App) {
        let mut lands = self.dropping;
        if let Some(Held::Whole(carried) | Held::Words(carried)) = &self.held
            && carried.moving
        {
            window.set_window_cursor_style(if window.modifiers().control {
                CursorStyle::DragCopy
            } else {
                CursorStyle::Arrow
            });
            lands = carried.to;
        }
        if let Some(to) = lands
            && let Some(line) = frame.caret(to)
        {
            let line = Bounds::new(line.origin, size(px(1.), line.size.height));
            let bounds = frame.seen(to.row);
            window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                window.paint_quad(fill(line, self.look.text));
            });
        }
        let Some(drawn) = self.picked(frame) else {
            return;
        };
        let mut alt = window.modifiers().alt;
        if let Some(Held::Side(side)) = &self.held {
            window.set_window_cursor_style(side.grip.cursor());
            alt = side.crops;
        }
        let seen = frame.seen(drawn.at.row);
        window.with_content_mask(Some(gpui::ContentMask { bounds: seen }), |window| {
            self.draw_around(drawn, alt, window);
        });
        if let Some(bar) = self.layout_bar(frame) {
            self.draw_bar(&bar, window, cx);
        }
    }

    fn draw_around(&self, drawn: &DrawnPicture, alt: bool, window: &mut Window) {
        window.paint_quad(quad(
            drawn.bounds.dilate(px(4.)),
            Corners::all(px(4.)),
            Hsla::transparent_black(),
            Edges::all(px(2.)),
            self.look.accent,
            BorderStyle::Solid,
        ));
        let side = self.handle_size();
        for grip in self.grips(drawn, alt) {
            let middle = grip.on(drawn.bounds);
            window.paint_quad(quad(
                Bounds::centered_at(middle, size(side, side)),
                Corners::all(px(2.)),
                self.look.accent,
                Edges::all(px(2.)),
                self.look.page,
                BorderStyle::Solid,
            ));
        }
    }
}
