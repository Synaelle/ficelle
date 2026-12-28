// SPDX-License-Identifier: AGPL-3.0-or-later

//! The mouse in the note: a press, a click on a link, selecting, scrolling.

use gpui::{
    Bounds, Context, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    ScrollEvent, Window, point, px,
};

use super::Editor;
use super::frame::Frame;
use super::handles::{Carried, Held, SLOP};
use crate::document::Place;
use crate::edit::Target;
use crate::rich::{ATOM, Object};
use crate::row::Kind;

/// A press that is a click when it is let go where it began.
pub(super) struct Pressed {
    from: Point<Pixels>,
    place: Place,
    target: Target,
}

impl Pressed {
    fn near(&self, position: Point<Pixels>) -> bool {
        (position - self.from).magnitude() <= SLOP
    }
}

impl Editor {
    pub(super) fn mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        self.pressed = None;
        let Some(frame) = &self.frame else {
            return;
        };
        if let Some(bar) = frame.bar.as_ref().filter(|bar| bar.at(event.position)) {
            // beside the bar, it comes under the pointer
            let held = if bar
                .thumb
                .contains(&point(bar.thumb.center().x, event.position.y))
            {
                event.position.y - bar.thumb.top()
            } else {
                bar.thumb.size.height / 2.
            };
            self.dragging = Some(held);
            return self.drag_bar(event.position.y, cx);
        }
        // an input method goes on composing where it is, whatever is clicked
        if self.marked.is_some() {
            return;
        }
        let single = event.click_count == 1 && !event.modifiers.shift;
        // it is over all the rest
        if self.press_picture(event, cx) {
            if let Some(Held::Whole(carried)) = self.held.as_ref().filter(|_| single) {
                let place = carried.at;
                self.press(event.position, place, self.linked_picture(place));
            }
            return;
        }
        let Some(frame) = self.seen() else {
            return;
        };
        if let Some(row) = frame.checkbox(event.position) {
            return self.change_in_sight(cx, |editing| editing.tick(row));
        }
        if let Some(code) = frame.language_at(event.position) {
            let row = code.index;
            return self.ask_language(row, cx);
        }
        let under = frame.under(event.position);
        let place = frame.place(event.position);
        if single {
            self.press(event.position, place, self.target_at(event.position));
            if self.over_selected(event.position) {
                // it may be to carry the words selected
                self.held = Some(Held::Words(Carried::new(place, event.position)));
                return;
            }
        }
        self.selecting = event.click_count == 1;
        let extend = event.modifiers.shift;
        self.change(cx, |editing| match event.click_count {
            // under the note, a click goes on writing
            1 if under && !extend => editing.write_at_end(),
            1 => editing.select(
                if extend {
                    editing.selection().anchor
                } else {
                    place
                },
                place,
            ),
            2 => editing.select_word(place),
            _ => editing.select_row(place),
        });
    }

    fn drag_bar(&mut self, y: Pixels, cx: &mut Context<Self>) {
        let (Some(held), Some(frame)) = (self.dragging, &self.frame) else {
            return;
        };
        if let Some(part) = frame.bar.as_ref().map(|bar| bar.part(y - held)) {
            self.go_to_part(part, frame.width, frame.bounds.size.height);
            cx.notify();
        }
    }

    /// Remembers a press on what leads somewhere.
    fn press(&mut self, from: Point<Pixels>, place: Place, target: Option<Target>) {
        self.pressed = target.map(|target| Pressed {
            from,
            place,
            target,
        });
    }

    /// Whether `position` is on words that are selected and can be carried.
    fn over_selected(&self, position: Point<Pixels>) -> bool {
        let Some(drawn) = self.seen().and_then(|frame| frame.at(position)) else {
            return false;
        };
        let mut boxes = self.selected_in(drawn).into_iter();
        self.editing.carries() && boxes.any(|area| area.contains(&position))
    }

    pub(super) fn mouse_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if event.pressed_button != Some(MouseButton::Left) {
            self.dragging = None;
        }
        // selecting over a link does not follow it
        self.pressed = self
            .pressed
            .take()
            .filter(|pressed| pressed.near(event.position));
        if self.dragging.is_some() {
            return self.drag_bar(event.position.y, cx);
        }
        if self.held.is_some() {
            return self.drag_held(event, cx);
        }
        if !self.selecting {
            return self.point_at(event.position, event.modifiers.alt, cx);
        }
        if event.pressed_button != Some(MouseButton::Left) {
            self.selecting = false;
            return;
        }
        let Some(frame) = self.seen() else {
            return;
        };
        let place = frame.place(event.position);
        self.follow_pointer(event.position.y);
        let anchor = self.editing.selection().anchor;
        self.editing.select(anchor, place);
        self.look_for_notes(cx);
        self.hold_caret(cx);
        cx.notify();
    }

    /// What was drawn last, when the note is still what it shows: after a
    /// change its rows are others until the next frame.
    pub(super) fn seen(&self) -> Option<&Frame> {
        let version = self.editing.version();
        self.frame.as_ref().filter(|frame| frame.version == version)
    }

    /// Past an edge, the note follows the pointer.
    pub(super) fn follow_pointer(&mut self, y: Pixels) {
        let Some(frame) = &self.frame else {
            return;
        };
        let over = y - frame.bounds.bottom();
        let above = y - frame.bounds.top();
        if over > px(0.) {
            self.scrolled += over.min(px(40.));
        } else if above < px(0.) {
            self.scrolled += above.max(px(-40.));
        }
    }

    pub(super) fn mouse_up(
        &mut self,
        event: &MouseUpEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pressed = self.pressed.take();
        let selected = std::mem::take(&mut self.selecting);
        self.dragging = None;
        self.drop_held(event, cx);
        let Some(click) = pressed.filter(|pressed| pressed.near(event.position)) else {
            return;
        };
        if selected {
            // a letter selected on the way is not what was meant
            let place = click.place;
            self.change_in_sight(cx, |editing| editing.select(place, place));
        }
        let at_once = event.modifiers.control;
        self.go_to(click.target, at_once, event.position, cx);
    }

    pub(super) fn scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let line = self.look.size * self.look.leading;
        let mut delta = event.delta.pixel_delta(line);
        if event.modifiers.shift && delta.x == px(0.) {
            delta = point(delta.y, px(0.));
        }
        // sideways it moves the block under the pointer
        if delta.x.abs() > delta.y.abs() {
            self.scroll_block(event.position, delta.x);
        } else {
            self.scrolled -= delta.y;
        }
        cx.notify();
    }

    fn scroll_block(&mut self, position: Point<Pixels>, by: Pixels) {
        let Some(frame) = self.seen() else {
            return;
        };
        let Some(drawn) = frame.at(position) else {
            return;
        };
        let (row, now, over) = match drawn.layout.row.kind {
            Kind::Code => {
                let left = frame.left + drawn.layout.inset;
                let seen = frame.width - drawn.layout.inset - drawn.layout.room.side;
                (drawn.index, left - drawn.words.x, drawn.layout.wide - seen)
            }
            Kind::Cell { .. } => {
                let table = frame.tables.iter().rev().find(|t| t.first <= drawn.index);
                let Some(table) = table else {
                    return;
                };
                let left = frame.left + table.layout.inset;
                let seen = frame.width - table.layout.inset;
                (
                    table.first,
                    left - table.origin.x,
                    table.layout.width - seen,
                )
            }
            _ => return,
        };
        self.set_shift(row, (now - by).clamp(px(0.), over.max(px(0.))));
    }

    /// What the link under the pointer leads to.
    pub(super) fn target_at(&self, position: Point<Pixels>) -> Option<Target> {
        let note = self.note_at(position).map(|(_, target)| target);
        note.or_else(|| self.link_at(position))
    }

    /// The link to a note under the pointer: where it is, and what it leads
    /// to.
    pub(super) fn note_at(&self, position: Point<Pixels>) -> Option<(Place, Target)> {
        let frame = self.seen()?;
        let (place, on_text) = frame.exact(position)?;
        let drawn = frame.row(place.row).filter(|_| on_text)?;
        let row = self.editing.document().row(place.row);
        let inside = position - drawn.words;
        // the caret may be past the sign when the pointer is on its half
        let ends = [Some(place.at), place.at.checked_sub(ATOM.len_utf8())];
        ends.into_iter().flatten().find_map(|at| {
            let mut stretches = row.rich.stretches();
            let (_, style) = stretches.find(|(range, _)| range.contains(&at))?;
            let Object::Note { title, heading, .. } = &style.atom.as_ref()?.object else {
                return None;
            };
            let boxes = drawn.layout.boxes(&(at..at + ATOM.len_utf8()), false);
            boxes
                .into_iter()
                .any(|(at, size)| Bounds::new(at, size).contains(&inside))
                .then(|| {
                    let target = Target::Note(title.clone(), heading.clone());
                    (Place { at, ..place }, target)
                })
        })
    }

    /// The address of the link under the pointer.
    fn link_at(&self, position: Point<Pixels>) -> Option<Target> {
        let (place, on_text) = self.seen()?.exact(position)?;
        let row = self.editing.document().row(place.row);
        on_text
            .then(|| row.rich.style_after(place.at).link)
            .flatten()
            .map(|link| Target::Link(link.url.clone()))
    }
}
