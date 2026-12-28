// SPDX-License-Identifier: AGPL-3.0-or-later

//! The note on screen: keys, mouse, input methods, scrolling.

mod element;
mod layout;
mod speech;

use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, EntityInputHandler, EventEmitter,
    FocusHandle, Focusable, Hsla, KeyBinding, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, ScrollEvent, SharedString, Task, UTF16Selection, Window, actions,
    div, point, px,
};

use crate::document::Place;
use crate::edit::{Editing, List, Step};
use crate::rich::Mark;
use element::{Frame, NoteElement};
use layout::Layouts;

actions!(
    editor,
    [
        Backspace,
        BackspaceWord,
        Bold,
        Bullets,
        Code,
        Copy,
        Cut,
        Delete,
        DeleteWord,
        Down,
        End,
        Enter,
        Heading1,
        Heading2,
        Heading3,
        Home,
        Indent,
        Italic,
        Left,
        LineBreak,
        Link,
        NoteEnd,
        NoteStart,
        Numbers,
        Outdent,
        PageDown,
        PageUp,
        Paste,
        Quote,
        Redo,
        Right,
        SelectAll,
        SelectDown,
        SelectEnd,
        SelectHome,
        SelectLeft,
        SelectNoteEnd,
        SelectNoteStart,
        SelectPageDown,
        SelectPageUp,
        SelectRight,
        SelectUp,
        SelectWordLeft,
        SelectWordRight,
        Strike,
        Tasks,
        Undo,
        Up,
        WordLeft,
        WordRight,
    ]
);

/// Where the keys below work.
const CONTEXT: &str = "NoteEditor";

/// Binds the editor's keys. Call once, when the app starts.
pub fn bind_keys(cx: &mut App) {
    let at = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, at),
        KeyBinding::new("shift-backspace", Backspace, at),
        KeyBinding::new("ctrl-backspace", BackspaceWord, at),
        KeyBinding::new("delete", Delete, at),
        KeyBinding::new("ctrl-delete", DeleteWord, at),
        KeyBinding::new("enter", Enter, at),
        KeyBinding::new("shift-enter", LineBreak, at),
        KeyBinding::new("tab", Indent, at),
        KeyBinding::new("shift-tab", Outdent, at),
        KeyBinding::new("left", Left, at),
        KeyBinding::new("right", Right, at),
        KeyBinding::new("up", Up, at),
        KeyBinding::new("down", Down, at),
        KeyBinding::new("home", Home, at),
        KeyBinding::new("end", End, at),
        KeyBinding::new("pageup", PageUp, at),
        KeyBinding::new("pagedown", PageDown, at),
        KeyBinding::new("ctrl-left", WordLeft, at),
        KeyBinding::new("ctrl-right", WordRight, at),
        KeyBinding::new("ctrl-home", NoteStart, at),
        KeyBinding::new("ctrl-end", NoteEnd, at),
        KeyBinding::new("shift-left", SelectLeft, at),
        KeyBinding::new("shift-right", SelectRight, at),
        KeyBinding::new("shift-up", SelectUp, at),
        KeyBinding::new("shift-down", SelectDown, at),
        KeyBinding::new("shift-home", SelectHome, at),
        KeyBinding::new("shift-end", SelectEnd, at),
        KeyBinding::new("shift-pageup", SelectPageUp, at),
        KeyBinding::new("shift-pagedown", SelectPageDown, at),
        KeyBinding::new("ctrl-shift-left", SelectWordLeft, at),
        KeyBinding::new("ctrl-shift-right", SelectWordRight, at),
        KeyBinding::new("ctrl-shift-home", SelectNoteStart, at),
        KeyBinding::new("ctrl-shift-end", SelectNoteEnd, at),
        KeyBinding::new("ctrl-a", SelectAll, at),
        KeyBinding::new("ctrl-c", Copy, at),
        KeyBinding::new("ctrl-insert", Copy, at),
        KeyBinding::new("ctrl-x", Cut, at),
        KeyBinding::new("shift-delete", Cut, at),
        KeyBinding::new("ctrl-v", Paste, at),
        KeyBinding::new("shift-insert", Paste, at),
        KeyBinding::new("ctrl-z", Undo, at),
        KeyBinding::new("ctrl-y", Redo, at),
        KeyBinding::new("ctrl-shift-z", Redo, at),
        KeyBinding::new("ctrl-b", Bold, at),
        KeyBinding::new("ctrl-i", Italic, at),
        KeyBinding::new("ctrl-shift-x", Strike, at),
        KeyBinding::new("ctrl-e", Code, at),
        KeyBinding::new("ctrl-k", Link, at),
        KeyBinding::new("ctrl-shift-7", Numbers, at),
        KeyBinding::new("ctrl-shift-8", Bullets, at),
        KeyBinding::new("ctrl-shift-9", Tasks, at),
        KeyBinding::new("ctrl-shift-b", Quote, at),
        KeyBinding::new("ctrl-alt-1", Heading1, at),
        KeyBinding::new("ctrl-alt-2", Heading2, at),
        KeyBinding::new("ctrl-alt-3", Heading3, at),
    ]);
}

/// The colours and fonts of a note.
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    /// The words' font.
    pub font: SharedString,
    /// The font of code and of what is shown as written.
    pub code_font: SharedString,
    /// The size of the words. Everything else goes by it.
    pub size: Pixels,
    /// The height of a line, in sizes of the words.
    pub leading: f32,
    /// The widest the lines get.
    pub measure: Pixels,
    /// Said in an empty note.
    pub placeholder: SharedString,
    /// The words.
    pub text: Hsla,
    /// Quotes, done tasks and hints.
    pub muted: Hsla,
    /// A ticked checkbox.
    pub accent: Hsla,
    /// The tick.
    pub on_accent: Hsla,
    /// Links.
    pub link: Hsla,
    /// Behind what is selected.
    pub selection: Hsla,
    /// Behind code.
    pub code: Hsla,
    /// Behind a block shown as written.
    pub block: Hsla,
    /// Around that block.
    pub border: Hsla,
    /// Checkboxes, quote bars and lines across.
    pub line: Hsla,
}

/// What the app around the editor may want to know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditorEvent {
    /// The note's Markdown changed.
    Changed,
    /// A link was followed.
    OpenLink(String),
    /// The keys for a link were pressed: ask for its address and give it to
    /// [`Editor::set_link`]. The address it has, empty for none.
    AskLink(String),
}

const BLINK: Duration = Duration::from_millis(530);

/// A note to read and write.
pub struct Editor {
    editing: Editing,
    look: Look,
    focus: FocusHandle,
    layouts: Layouts,
    /// What was drawn last, to tell what is under the pointer.
    frame: Option<Frame>,
    /// The row at the top and how much of it is above the edge.
    top: (usize, Pixels),
    /// Scrolled since the last frame.
    scrolled: Pixels,
    /// The caret must be in sight in the next frame.
    reveal: bool,
    /// How far right Up and Down aim, kept while they go on.
    aim: Option<Pixels>,
    /// The button is down and selecting.
    selecting: bool,
    /// The scroll bar is held, this far from its top.
    dragging: Option<Pixels>,
    /// What an input method is still composing, in the caret's row.
    marked: Option<Range<usize>>,
    caret_shown: bool,
    blink: Task<()>,
}

impl EventEmitter<EditorEvent> for Editor {}

impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Editor {
    /// Opens `source`.
    pub fn new(source: impl Into<String>, look: Look, cx: &mut Context<Self>) -> Self {
        let mut editor = Self {
            editing: Editing::new(source),
            look,
            focus: cx.focus_handle(),
            layouts: Layouts::default(),
            frame: None,
            top: (0, px(0.)),
            scrolled: px(0.),
            reveal: false,
            aim: None,
            selecting: false,
            dragging: None,
            marked: None,
            caret_shown: true,
            blink: Task::ready(()),
        };
        editor.hold_caret(cx);
        editor
    }

    /// The note's Markdown.
    #[must_use]
    pub fn source(&self) -> &str {
        self.editing.document().source()
    }

    /// The note and what is selected in it.
    #[must_use]
    pub fn editing(&self) -> &Editing {
        &self.editing
    }

    /// Opens another note.
    pub fn open(&mut self, source: impl Into<String>, cx: &mut Context<Self>) {
        self.editing = Editing::new(source);
        self.top = (0, px(0.));
        self.marked = None;
        cx.notify();
    }

    /// Changes the colours and fonts.
    pub fn set_look(&mut self, look: Look, cx: &mut Context<Self>) {
        self.look = look;
        self.layouts.clear();
        cx.notify();
    }

    /// Links what is selected, or changes the link at the caret.
    pub fn set_link(&mut self, url: &str, cx: &mut Context<Self>) {
        self.change(cx, |editing| editing.set_link(url));
    }

    /// Shows the caret, and starts its blinking over.
    fn hold_caret(&mut self, cx: &mut Context<Self>) {
        self.caret_shown = true;
        self.blink = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(BLINK).await;
                let kept = this.update(cx, |this, cx| {
                    this.caret_shown = !this.caret_shown;
                    cx.notify();
                });
                if kept.is_err() {
                    return;
                }
            }
        });
    }

    /// Does something to the note.
    fn change(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Editing)) {
        let changes = self.editing.version();
        change(&mut self.editing);
        self.aim = None;
        self.moved(cx);
        if self.editing.version() != changes {
            cx.emit(EditorEvent::Changed);
        }
    }

    /// The caret is somewhere else.
    fn moved(&mut self, cx: &mut Context<Self>) {
        self.reveal = true;
        self.hold_caret(cx);
        cx.notify();
    }

    fn go(&mut self, step: Step, extend: bool, cx: &mut Context<Self>) {
        self.change(cx, |editing| editing.go(step, extend));
    }

    /// Up and Down, by what is seen: a wrapped row has several lines.
    fn go_lines(
        &mut self,
        lines: isize,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selection = self.editing.selection();
        let range = selection.range();
        let mut place = match (extend || selection.is_caret(), lines < 0) {
            (true, _) => selection.head,
            (false, true) => range.start,
            (false, false) => range.end,
        };
        let mut aim = self.aim;
        for _ in 0..lines.unsigned_abs() {
            let Some((next, x)) = self.line_beside(place, lines > 0, aim, window) else {
                // past the first or the last line, to its very end
                let step = if lines < 0 {
                    Step::RowStart
                } else {
                    Step::RowEnd
                };
                place = self.editing.step(place, step);
                break;
            };
            place = next;
            aim = Some(x);
        }
        let anchor = if extend { selection.anchor } else { place };
        self.editing.select(anchor, place);
        self.aim = aim;
        self.moved(cx);
    }

    /// The place on the line under or above `place`, and where it aims.
    fn line_beside(
        &mut self,
        place: Place,
        down: bool,
        aim: Option<Pixels>,
        window: &mut Window,
    ) -> Option<(Place, Pixels)> {
        let width = self.frame.as_ref()?.width;
        let here = self.layout(place.row, width, window);
        let at = here.caret(place.at);
        let x = aim.unwrap_or(at.x + here.inset);
        let line = here.line_height;
        let y = at.y + line / 2. + if down { line } else { -line };
        if y > px(0.) && y < line * here.lines() {
            return Some((
                Place {
                    row: place.row,
                    at: here.closest(point(x - here.inset, y)),
                },
                x,
            ));
        }
        let row = if down {
            place.row + 1
        } else {
            place.row.checked_sub(1)?
        };
        if row >= self.editing.document().len() {
            return None;
        }
        let next = self.layout(row, width, window);
        let y = if down {
            next.line_height / 2.
        } else {
            next.line_height * (next.lines() - 0.5)
        };
        Some((
            Place {
                row,
                at: next.closest(point(x - next.inset, y)),
            },
            x,
        ))
    }

    /// Home and End, by what is seen.
    fn go_edge(&mut self, end: bool, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        let head = self.editing.selection().head;
        let Some(width) = self.frame.as_ref().map(|frame| frame.width) else {
            return;
        };
        let layout = self.layout(head.row, width, window);
        let y = layout.caret(head.at).y + layout.line_height / 2.;
        let x = if end { width * 2. } else { px(-1.) };
        let place = Place {
            row: head.row,
            at: layout.closest(point(x, y)),
        };
        self.change(cx, |editing| {
            editing.select(
                if extend {
                    editing.selection().anchor
                } else {
                    place
                },
                place,
            );
        });
    }

    fn page(&self) -> isize {
        let line = self.look.size * self.look.leading;
        let height = self
            .frame
            .as_ref()
            .map_or(line, |frame| frame.bounds.size.height);
        #[expect(clippy::cast_possible_truncation, reason = "a screen has few lines")]
        let lines = (height / line) as isize;
        (lines - 1).max(1)
    }

    fn layout(&mut self, row: usize, width: Pixels, window: &mut Window) -> Rc<layout::RowLayout> {
        let document = self.editing.document();
        let marked = self
            .marked
            .clone()
            .filter(|_| self.editing.selection().head.row == row);
        self.layouts
            .get(document, row, width, &self.look, marked.as_ref(), window)
    }

    // --- the pointer

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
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
        if let Some(row) = frame.checkbox(event.position) {
            return self.change(cx, |editing| editing.tick(row));
        }
        let under = frame.under(event.position);
        let place = frame.place(event.position);
        if event.modifiers.control
            && let Some(url) = self.link_at(event.position)
        {
            cx.emit(EditorEvent::OpenLink(url));
            return;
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
            self.go_to_part(part, frame.width);
            cx.notify();
        }
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if event.pressed_button != Some(MouseButton::Left) {
            self.dragging = None;
        }
        if self.dragging.is_some() {
            return self.drag_bar(event.position.y, cx);
        }
        if !self.selecting {
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            self.selecting = false;
            return;
        }
        let Some(frame) = &self.frame else {
            return;
        };
        let place = frame.place(event.position);
        // past an edge, the note follows
        let over = event.position.y - frame.bounds.bottom();
        let above = event.position.y - frame.bounds.top();
        if over > px(0.) {
            self.scrolled += over.min(px(40.));
        } else if above < px(0.) {
            self.scrolled += above.max(px(-40.));
        }
        let anchor = self.editing.selection().anchor;
        self.editing.select(anchor, place);
        self.hold_caret(cx);
        cx.notify();
    }

    fn mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.selecting = false;
        self.dragging = None;
    }

    fn scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let line = self.look.size * self.look.leading;
        self.scrolled -= event.delta.pixel_delta(line).y;
        cx.notify();
    }

    /// The address of the link under the pointer.
    fn link_at(&self, position: Point<Pixels>) -> Option<String> {
        let (place, on_text) = self.frame.as_ref()?.exact(position)?;
        let row = self.editing.document().row(place.row);
        on_text
            .then(|| row.rich.style_after(place.at).link)
            .flatten()
            .map(|link| link.url.clone())
    }

    // --- the clipboard

    fn copy(&mut self, cx: &mut Context<Self>) {
        if !self.editing.selection().is_caret() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.editing.selected_text()));
        }
    }

    fn cut(&mut self, cx: &mut Context<Self>) {
        if !self.editing.selection().is_caret() {
            self.copy(cx);
            self.change(cx, |editing| drop(editing.cut()));
        }
    }

    fn paste_text(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.change(cx, |editing| editing.paste(&text));
        }
    }

    fn ask_link(&mut self, cx: &mut Context<Self>) {
        let url = self.editing.link().map(|(link, _)| link.url.clone());
        cx.emit(EditorEvent::AskLink(url.unwrap_or_default()));
    }

    // --- the caret's row in UTF-16, as input methods count

    fn row_text(&self) -> &str {
        let row = self.editing.selection().head.row;
        self.editing.document().row(row).rich.text()
    }

    fn to_utf16(&self, at: usize) -> usize {
        self.row_text()[..at].encode_utf16().count()
    }

    fn at_utf16(&self, wanted: usize) -> usize {
        let mut count = 0;
        for (at, sign) in self.row_text().char_indices() {
            if count >= wanted {
                return at;
            }
            count += sign.len_utf16();
        }
        self.row_text().len()
    }

    fn range_at_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.at_utf16(range.start)..self.at_utf16(range.end)
    }

    fn select_in_row(&mut self, range: &Range<usize>) {
        let row = self.editing.selection().head.row;
        self.editing.select(
            Place {
                row,
                at: range.start,
            },
            Place { row, at: range.end },
        );
    }
}

impl EntityInputHandler for Editor {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_at_utf16(&range);
        *adjusted = Some(self.to_utf16(range.start)..self.to_utf16(range.end));
        Some(self.row_text()[range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let selection = self.editing.selection();
        let head = self.to_utf16(selection.head.at);
        let anchor = if selection.anchor.row == selection.head.row {
            self.to_utf16(selection.anchor.at)
        } else {
            head
        };
        Some(UTF16Selection {
            range: anchor.min(head)..anchor.max(head),
            reversed: head < anchor,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let marked = self.marked.as_ref()?;
        Some(self.to_utf16(marked.start)..self.to_utf16(marked.end))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let composing = self.marked.take();
        let over = range
            .map(|range| self.range_at_utf16(&range))
            .or(composing.clone());
        self.change(cx, |editing| {
            if over.is_some() || text.is_empty() {
                editing.compose(over, text, composing.is_some());
            } else {
                editing.insert(text);
            }
        });
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let composing = self.marked.take();
        let over = range
            .map(|range| self.range_at_utf16(&range))
            .or(composing.clone());
        self.change(cx, |editing| {
            editing.compose(over, text, composing.is_some());
        });
        let end = self.editing.selection().head.at;
        let start = end.saturating_sub(text.len());
        self.marked = (!text.is_empty()).then_some(start..end);
        if let Some(selected) = selected {
            let from = self.to_utf16(start);
            let range = self.range_at_utf16(&(from + selected.start..from + selected.end));
            self.select_in_row(&range);
        }
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.range_at_utf16(&range);
        let row = self.editing.selection().head.row;
        self.frame.as_ref()?.caret(Place {
            row,
            at: range.start,
        })
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let place = self.frame.as_ref()?.place(point);
        (place.row == self.editing.selection().head.row).then(|| self.to_utf16(place.at))
    }
}

/// `on(Action, |this, window, cx| ...)` for each key.
macro_rules! keys {
    ($element:expr, $cx:expr, $($action:ident => $run:expr),* $(,)?) => {
        $element$(.on_action($cx.listener(|this: &mut Editor, _: &$action, window, cx| {
            ($run)(this, window, cx);
        })))*
    };
}

type Run = fn(&mut Editor, &mut Window, &mut Context<Editor>);

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let speech = speech::Speech::of(&self.editing, window);
        let element = div()
            .id("note")
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .size_full()
            .cursor(CursorStyle::IBeam)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_scroll(cx.listener(Self::scroll));
        let element = speech::role(element, speech);
        let element = keys!(element, cx,
            Backspace => (|this, _, cx| this.change(cx, |e| e.backspace(false))) as Run,
            BackspaceWord => (|this, _, cx| this.change(cx, |e| e.backspace(true))) as Run,
            Delete => (|this, _, cx| this.change(cx, |e| e.delete(false))) as Run,
            DeleteWord => (|this, _, cx| this.change(cx, |e| e.delete(true))) as Run,
            Enter => (|this, _, cx| this.change(cx, Editing::enter)) as Run,
            LineBreak => (|this, _, cx| this.change(cx, Editing::line_break)) as Run,
            Indent => (|this, _, cx| this.change(cx, |e| if !e.indent() { e.insert("\t"); })) as Run,
            Outdent => (|this, _, cx| this.change(cx, |e| { e.outdent(); })) as Run,
            Left => (|this, _, cx| this.go(Step::Left, false, cx)) as Run,
            Right => (|this, _, cx| this.go(Step::Right, false, cx)) as Run,
            WordLeft => (|this, _, cx| this.go(Step::WordLeft, false, cx)) as Run,
            WordRight => (|this, _, cx| this.go(Step::WordRight, false, cx)) as Run,
            NoteStart => (|this, _, cx| this.go(Step::Start, false, cx)) as Run,
            NoteEnd => (|this, _, cx| this.go(Step::End, false, cx)) as Run,
            SelectLeft => (|this, _, cx| this.go(Step::Left, true, cx)) as Run,
            SelectRight => (|this, _, cx| this.go(Step::Right, true, cx)) as Run,
            SelectWordLeft => (|this, _, cx| this.go(Step::WordLeft, true, cx)) as Run,
            SelectWordRight => (|this, _, cx| this.go(Step::WordRight, true, cx)) as Run,
            SelectNoteStart => (|this, _, cx| this.go(Step::Start, true, cx)) as Run,
            SelectNoteEnd => (|this, _, cx| this.go(Step::End, true, cx)) as Run,
            Up => (|this, window, cx| this.go_lines(-1, false, window, cx)) as Run,
            Down => (|this, window, cx| this.go_lines(1, false, window, cx)) as Run,
            SelectUp => (|this, window, cx| this.go_lines(-1, true, window, cx)) as Run,
            SelectDown => (|this, window, cx| this.go_lines(1, true, window, cx)) as Run,
            PageUp => (|this, window, cx| this.go_lines(-this.page(), false, window, cx)) as Run,
            PageDown => (|this, window, cx| this.go_lines(this.page(), false, window, cx)) as Run,
            SelectPageUp => (|this, window, cx| this.go_lines(-this.page(), true, window, cx)) as Run,
            SelectPageDown => (|this, window, cx| this.go_lines(this.page(), true, window, cx)) as Run,
            Home => (|this, window, cx| this.go_edge(false, false, window, cx)) as Run,
            End => (|this, window, cx| this.go_edge(true, false, window, cx)) as Run,
            SelectHome => (|this, window, cx| this.go_edge(false, true, window, cx)) as Run,
            SelectEnd => (|this, window, cx| this.go_edge(true, true, window, cx)) as Run,
            SelectAll => (|this, _, cx| this.change(cx, Editing::select_all)) as Run,
            Copy => (|this, _, cx| this.copy(cx)) as Run,
            Cut => (|this, _, cx| this.cut(cx)) as Run,
            Paste => (|this, _, cx| this.paste_text(cx)) as Run,
            Undo => (|this, _, cx| this.change(cx, |e| { e.undo(); })) as Run,
            Redo => (|this, _, cx| this.change(cx, |e| { e.redo(); })) as Run,
            Bold => (|this, _, cx| this.change(cx, |e| e.toggle(Mark::Bold))) as Run,
            Italic => (|this, _, cx| this.change(cx, |e| e.toggle(Mark::Italic))) as Run,
            Strike => (|this, _, cx| this.change(cx, |e| e.toggle(Mark::Strike))) as Run,
            Code => (|this, _, cx| this.change(cx, |e| e.toggle(Mark::Code))) as Run,
            Link => (|this, _, cx| this.ask_link(cx)) as Run,
            Bullets => (|this, _, cx| this.change(cx, |e| e.toggle_list(List::Bullets))) as Run,
            Numbers => (|this, _, cx| this.change(cx, |e| e.toggle_list(List::Numbers))) as Run,
            Tasks => (|this, _, cx| this.change(cx, |e| e.toggle_list(List::Tasks))) as Run,
            Quote => (|this, _, cx| this.change(cx, Editing::toggle_quote)) as Run,
            Heading1 => (|this, _, cx| this.change(cx, |e| e.toggle_heading(1))) as Run,
            Heading2 => (|this, _, cx| this.change(cx, |e| e.toggle_heading(2))) as Run,
            Heading3 => (|this, _, cx| this.change(cx, |e| e.toggle_heading(3))) as Run,
        );
        element.child(NoteElement {
            editor: cx.entity(),
        })
    }
}
