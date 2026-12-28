// SPDX-License-Identifier: AGPL-3.0-or-later

//! The note on screen: keys, mouse, input methods, scrolling.

mod caret;
mod draw;
mod element;
mod frame;
mod handles;
mod layout;
mod overlay;
mod pictures;
mod speech;
mod table;

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    App, Bounds, ClipboardItem, Context, EntityInputHandler, EventEmitter, FocusHandle, Focusable,
    Hsla, KeyBinding, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    ScrollEvent, SharedString, Task, TextRun, UTF16Selection, Window, actions, div, point, px,
};

use crate::clipboard;
use crate::document::Place;
use crate::edit::{Editing, List, Step};
use crate::find::Finder;
use crate::highlight::Token;
use crate::rich::{ATOM, Mark, Object};
use crate::row::Kind;
use element::{Flow, NoteElement};
use frame::Frame;
pub use layout::ROOM;
use layout::{Layouts, Marked};
use overlay::{ListKey, Menu, Suggest};
pub use overlay::{Notes, Suggestion, Texts};
pub use pictures::{Picture, Pictures};

actions!(
    editor,
    [
        Backspace,
        BackspaceWord,
        Bold,
        Bullets,
        Code,
        CodeBlock,
        Copy,
        Cut,
        Delete,
        DeleteLine,
        DeleteWord,
        Down,
        End,
        Enter,
        Escape,
        Heading1,
        Heading2,
        Heading3,
        Heading4,
        Heading5,
        Heading6,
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
        PastePlain,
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
        Text,
        Underline,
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
        KeyBinding::new("ctrl-enter", LineBreak, at),
        KeyBinding::new("escape", Escape, at),
        KeyBinding::new("ctrl-shift-k", DeleteLine, at),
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
        KeyBinding::new("ctrl-shift-v", PastePlain, at),
        KeyBinding::new("ctrl-z", Undo, at),
        KeyBinding::new("ctrl-y", Redo, at),
        KeyBinding::new("ctrl-shift-z", Redo, at),
        KeyBinding::new("ctrl-b", Bold, at),
        KeyBinding::new("ctrl-i", Italic, at),
        KeyBinding::new("ctrl-shift-x", Strike, at),
        KeyBinding::new("ctrl-u", Underline, at),
        KeyBinding::new("ctrl-e", Code, at),
        KeyBinding::new("ctrl-alt-c", CodeBlock, at),
        KeyBinding::new("ctrl-k", Link, at),
        KeyBinding::new("ctrl-shift-7", Numbers, at),
        KeyBinding::new("ctrl-shift-8", Bullets, at),
        KeyBinding::new("ctrl-shift-9", Tasks, at),
        KeyBinding::new("ctrl-shift-b", Quote, at),
        KeyBinding::new("ctrl-alt-1", Heading1, at),
        KeyBinding::new("ctrl-alt-2", Heading2, at),
        KeyBinding::new("ctrl-alt-3", Heading3, at),
        KeyBinding::new("ctrl-alt-4", Heading4, at),
        KeyBinding::new("ctrl-alt-5", Heading5, at),
        KeyBinding::new("ctrl-alt-6", Heading6, at),
        KeyBinding::new("ctrl-alt-0", Text, at),
    ]);
}

/// The colours and fonts of a note.
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    /// The words' font.
    pub font: SharedString,
    /// The font of code and of what is shown as written.
    pub code_font: SharedString,
    /// The font of what is said around the words, as the name of a language.
    pub ui_font: SharedString,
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
    /// Behind the note.
    pub page: Hsla,
    /// Behind the matches of a search.
    pub found: Hsla,
    /// The colours of the kinds of callouts.
    pub callouts: Callouts,
    /// The colours in blocks of code.
    pub code_colors: CodeColors,
}

/// The colour of each kind of callout. Any other is muted.
#[derive(Debug, Clone, PartialEq)]
pub struct Callouts {
    /// `note`
    pub note: Hsla,
    /// `tip`
    pub tip: Hsla,
    /// `important`
    pub important: Hsla,
    /// `warning`
    pub warning: Hsla,
    /// `caution` and `danger`
    pub danger: Hsla,
}

/// The colours in blocks of code.
#[derive(Debug, Clone, PartialEq)]
pub struct CodeColors {
    /// Words of the language.
    pub keyword: Hsla,
    /// Texts between quotes.
    pub text: Hsla,
    /// Numbers and names of attributes.
    pub number: Hsla,
    /// Comments.
    pub comment: Hsla,
    /// Names of functions and types.
    pub title: Hsla,
    /// Lines taken out, in a list of changes.
    pub deletion: Hsla,
}

impl Look {
    fn callout(&self, kind: &str) -> Hsla {
        match kind {
            "note" => self.callouts.note,
            "tip" => self.callouts.tip,
            "important" => self.callouts.important,
            "warning" => self.callouts.warning,
            "caution" | "danger" => self.callouts.danger,
            _ => self.muted,
        }
    }
}

impl CodeColors {
    fn dress(&self, token: Token, run: &mut TextRun) {
        run.color = match token {
            Token::Keyword => self.keyword,
            Token::Text => self.text,
            Token::Number => self.number,
            Token::Comment => self.comment,
            Token::Title => self.title,
            Token::Deletion => self.deletion,
            Token::Emphasis | Token::Strong => run.color,
        };
        match token {
            Token::Comment | Token::Emphasis => run.font = run.font.clone().italic(),
            Token::Strong => run.font = run.font.clone().bold(),
            _ => {}
        }
    }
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
    /// A link to a note was followed: its title, empty for this one, and the
    /// heading in it.
    OpenNote(String, String),
}

const BLINK: Duration = Duration::from_millis(530);

/// A note to read and write.
#[expect(clippy::struct_excessive_bools, reason = "each is on or off by itself")]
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
    /// This place must be in sight in the next frame, in the middle.
    show: Option<Place>,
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
    /// The caret can blink: the note has the keyboard, in the window in use.
    awake: bool,
    /// The caret glides along its line.
    smooth: bool,
    /// The last change was something typed.
    typed: bool,
    gliding: caret::Gliding,
    tables: table::Tables,
    /// How high each row is about to be, for the note at a version and a width.
    guessed: RefCell<Option<element::Guesses>>,
    /// How far the blocks wider than the note are moved sideways, by row.
    shifts: Vec<(usize, Pixels)>,
    flows: HashMap<usize, Flow>,
    source_of_pictures: Option<Rc<dyn Pictures>>,
    pictures: HashMap<String, Picture>,
    /// The picture held, or its handle.
    held: Option<handles::Held>,
    /// What of a picture is under the pointer.
    under: handles::Under,
    /// What is searched, and its matches: the row and where in it.
    finder: Option<Finder>,
    found: Vec<(usize, Range<usize>)>,
    current: Option<usize>,
    texts: Texts,
    notes: Option<Rc<dyn Notes>>,
    menu: Option<Menu>,
    suggest: Option<Suggest>,
    /// The `[[` whose list was closed.
    dismissed: Option<Place>,
    /// A link was just put in with a space after it, the caret here.
    spaced: Option<Place>,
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
            show: None,
            aim: None,
            selecting: false,
            dragging: None,
            marked: None,
            caret_shown: true,
            blink: Task::ready(()),
            awake: false,
            smooth: true,
            typed: false,
            gliding: caret::Gliding::default(),
            tables: table::Tables::default(),
            guessed: RefCell::default(),
            shifts: Vec::new(),
            flows: HashMap::new(),
            source_of_pictures: None,
            pictures: HashMap::new(),
            held: None,
            under: handles::Under::default(),
            finder: None,
            found: Vec::new(),
            current: None,
            texts: Texts::default(),
            notes: None,
            menu: None,
            suggest: None,
            dismissed: None,
            spaced: None,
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
        self.frame = None;
        self.selecting = false;
        self.marked = None;
        self.shifts.clear();
        self.pictures.clear();
        self.tables.clear();
        self.guessed.take();
        self.let_all_go();
        self.find_again();
        cx.notify();
    }

    /// Changes the colours and fonts.
    pub fn set_look(&mut self, look: Look, cx: &mut Context<Self>) {
        self.look = look;
        self.layouts.clear();
        self.tables.clear();
        self.guessed.take();
        cx.notify();
    }

    /// Links what is selected, or changes the link at the caret.
    pub fn set_link(&mut self, url: &str, cx: &mut Context<Self>) {
        self.change(cx, |editing| editing.set_link(url));
    }

    /// Says where the pictures of the note come from.
    pub fn set_pictures(&mut self, source: Rc<dyn Pictures>, cx: &mut Context<Self>) {
        self.source_of_pictures = Some(source);
        self.pictures.clear();
        cx.notify();
    }

    /// Whether the caret glides along its line.
    pub fn set_smooth(&mut self, smooth: bool, cx: &mut Context<Self>) {
        self.smooth = smooth;
        cx.notify();
    }

    /// Changes the language of the block of code in `row`.
    pub fn set_language(&mut self, row: usize, language: &str, cx: &mut Context<Self>) {
        self.change(cx, |editing| editing.set_language(row, language));
    }

    /// Does something to the note, for the buttons around it.
    pub fn edit(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Editing)) {
        self.change(cx, change);
    }

    /// Takes in the note as another device left it: the caret stays in its
    /// words, and undo leaves what came from there.
    pub fn take_in(&mut self, source: &str, cx: &mut Context<Self>) {
        let rows = self.editing.document().len();
        let composing = self.composing();
        self.editing.take_in(source);
        self.keep_shifts(rows);
        // what is being composed goes on where it is now
        self.marked = composing.and_then(|(text, back)| {
            let end = self.editing.selection().head.at + back;
            let start = end.checked_sub(text.len())?;
            (self.row_text().get(start..end) == Some(&*text)).then_some(start..end)
        });
        self.let_all_go();
        self.find_again();
        cx.notify();
    }

    /// What an input method is composing, and how far past the caret it goes.
    fn composing(&self) -> Option<(String, usize)> {
        let marked = self.marked.clone()?;
        let back = marked.end.checked_sub(self.editing.selection().head.at)?;
        Some((self.row_text().get(marked)?.to_owned(), back))
    }

    /// Closes the lists and drops what is held: the rows they are for may be
    /// others now.
    fn let_all_go(&mut self) {
        self.held = None;
        self.menu = None;
        self.suggest = None;
        self.dismissed = None;
        self.spaced = None;
        self.aim = None;
    }

    /// Whether the note's Markdown is shown, not what it reads as.
    #[must_use]
    pub fn raw(&self) -> bool {
        self.editing.document().raw()
    }

    /// Shows the note's Markdown, or what it reads as. The caret stays at its
    /// words and in sight.
    pub fn set_raw(&mut self, raw: bool, cx: &mut Context<Self>) {
        self.editing.set_raw(raw);
        self.shifts.clear();
        self.marked = None;
        self.let_all_go();
        self.find_again();
        self.show = Some(self.editing.selection().head);
        cx.notify();
    }

    // --- find

    /// Marks what matches `wanted`, and goes to the first match after the
    /// caret. Nothing is looked for when it is empty.
    pub fn find(&mut self, wanted: &str, cx: &mut Context<Self>) {
        let head = self.current.and_then(|index| self.found.get(index)).map_or(
            self.editing.selection().head,
            |(row, range)| Place {
                row: *row,
                at: range.start,
            },
        );
        self.finder = (!wanted.is_empty()).then(|| Finder::new(wanted));
        self.current = None;
        self.find_again();
        let next = self
            .found
            .iter()
            .position(|(row, range)| (*row, range.end) > (head.row, head.at));
        self.current = next.or_else(|| (!self.found.is_empty()).then_some(0));
        self.go_to_found(cx);
    }

    /// The match one is at, from 1, and how many there are.
    #[must_use]
    pub fn matches(&self) -> (usize, usize) {
        (self.current.map_or(0, |index| index + 1), self.found.len())
    }

    /// Goes to the next match, or the one before, round the ends.
    pub fn find_next(&mut self, back: bool, cx: &mut Context<Self>) {
        let count = self.found.len();
        if count == 0 {
            return;
        }
        let at = self.current.unwrap_or(0);
        self.current = Some(if back {
            (at + count - 1) % count
        } else {
            (at + 1) % count
        });
        self.go_to_found(cx);
    }

    /// Stops looking, the match one is at selected.
    pub fn end_find(&mut self, cx: &mut Context<Self>) {
        if let Some((row, range)) = self
            .current
            .and_then(|index| self.found.get(index))
            .cloned()
        {
            let place = |at| Place { row, at };
            self.editing.select(place(range.start), place(range.end));
            self.moved(cx);
        }
        self.finder = None;
        self.find_again();
        cx.notify();
    }

    /// Looks for it in the note as it is now. The match one is at stays the
    /// closest one.
    fn find_again(&mut self) {
        let was = self
            .current
            .and_then(|index| self.found.get(index))
            .cloned();
        self.found.clear();
        self.current = None;
        let Some(finder) = &self.finder else {
            return;
        };
        for (index, row) in self.editing.document().rows().enumerate() {
            let matches = finder.in_row(row.rich.text());
            self.found
                .extend(matches.into_iter().map(|range| (index, range)));
        }
        if let Some((row, range)) = was {
            let after = self
                .found
                .partition_point(|(own, place)| (*own, place.start) < (row, range.start));
            self.current = (!self.found.is_empty()).then(|| after.min(self.found.len() - 1));
        }
    }

    fn go_to_found(&mut self, cx: &mut Context<Self>) {
        if let Some((row, range)) = self.current.and_then(|index| self.found.get(index)) {
            self.show = Some(Place {
                row: *row,
                at: range.start,
            });
        }
        cx.notify();
    }

    /// Scrolls to the heading `named`, case aside. False when there is none.
    pub fn show_heading(&mut self, named: &str, cx: &mut Context<Self>) -> bool {
        let wanted = named.trim().to_lowercase();
        let row = self.editing.document().rows().position(|row| {
            matches!(row.kind, Kind::Heading(_)) && row.rich.said().trim().to_lowercase() == wanted
        });
        if let Some(row) = row {
            self.top = (row, px(0.));
            cx.notify();
        }
        row.is_some()
    }

    /// The part of a row that is drawn otherwise for now.
    fn marked_in(&self, row: usize) -> Option<Marked> {
        let here = self.editing.selection().head.row == row;
        if let Some(range) = self.marked.clone().filter(|_| here) {
            return Some(Marked::Composing(range));
        }
        let (own, range) = self.current.and_then(|index| self.found.get(index))?;
        (*own == row).then(|| Marked::Found(range.clone()))
    }

    /// Shows the caret, and starts its blinking over.
    fn hold_caret(&mut self, cx: &mut Context<Self>) {
        self.caret_shown = true;
        if !self.awake {
            self.blink = Task::ready(());
            return;
        }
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

    /// The note got the keyboard or lost it. The caret stays shown, and only
    /// blinks while it is of use: each blink draws the window again.
    fn wake(&mut self, focused: bool, active: bool, cx: &mut Context<Self>) {
        if !focused {
            // the input method went with the keyboard
            self.marked = None;
        }
        let awake = focused && active;
        if self.awake != awake {
            self.awake = awake;
            self.hold_caret(cx);
        }
    }

    /// Does something to the note.
    fn change(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Editing)) {
        let changes = self.editing.version();
        let rows = self.editing.document().len();
        change(&mut self.editing);
        self.aim = None;
        self.typed = false;
        self.spaced = None;
        self.moved(cx);
        if self.editing.version() != changes {
            self.menu = None;
            self.held = None;
            self.keep_shifts(rows);
            self.find_again();
            cx.emit(EditorEvent::Changed);
        }
    }

    /// The blocks moved sideways are further down or up when rows were added
    /// or taken away above them.
    fn keep_shifts(&mut self, rows: usize) {
        let now = self.editing.document().len();
        let head = self.editing.selection().head.row;
        for (row, _) in &mut self.shifts {
            if *row + rows > head + now {
                *row = (*row + now).saturating_sub(rows);
            }
        }
    }

    /// The caret is somewhere else.
    fn moved(&mut self, cx: &mut Context<Self>) {
        self.marked = None;
        self.look_for_notes(cx);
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
        let (here, left) = self.laid(place.row, window)?;
        let line = here.line_at(place.at);
        let x = aim.unwrap_or(here.caret(place.at).0.x + left);
        let next = if down {
            Some(line + 1).filter(|line| *line < here.lines())
        } else {
            line.checked_sub(1)
        };
        if let Some(line) = next {
            let at = here.on_line(line, x - left);
            return Some((Place { row: place.row, at }, x));
        }
        let row = self.row_beside(place.row, down, x)?;
        let (layout, left) = self.laid(row, window)?;
        let line = if down { 0 } else { layout.lines() - 1 };
        let at = layout.on_line(line, x - left);
        Some((Place { row, at }, x))
    }

    /// The row under or above `row`: in a table the cell in the same column,
    /// and into one the cell at `x`.
    fn row_beside(&self, row: usize, down: bool, x: Pixels) -> Option<usize> {
        let document = self.editing.document();
        let columns = |row: usize| {
            let grid = document.row(row).grid.as_ref();
            grid.map_or(1, |grid| grid.columns.len())
        };
        if let (Kind::Cell { line, column }, Some(table)) =
            (document.row(row).kind, document.table(row))
        {
            let wide = columns(row);
            let inside = if down {
                (row + wide < table.end).then_some(row + wide)
            } else {
                (line > 0).then(|| row - wide)
            };
            if inside.is_some() {
                return inside;
            }
            return if down {
                Some(table.end).filter(|row| *row < document.len())
            } else {
                (row - column).checked_sub(1)
            };
        }
        let next = if down {
            Some(row + 1).filter(|row| *row < document.len())?
        } else {
            row.checked_sub(1)?
        };
        if !document.row(next).kind.cell() {
            return Some(next);
        }
        let first = if down { next } else { next + 1 - columns(next) };
        let table = document.table(next)?.start;
        let laid = self.tables.laid(table);
        let column = laid.map_or(0, |laid| {
            let past = laid
                .columns
                .partition_point(|(left, _)| *left + laid.inset <= x);
            past.saturating_sub(1)
        });
        Some(first + column)
    }

    /// A row laid out where it is, and how far its words are from the left of
    /// the note.
    fn laid(&mut self, row: usize, window: &mut Window) -> Option<(Rc<layout::RowLayout>, Pixels)> {
        let width = self.frame.as_ref()?.width;
        let document = self.editing.document();
        let table = document.table(row);
        if let (Kind::Cell { column, .. }, Some(cells)) = (document.row(row).kind, table) {
            let table = self.table(cells.start, width, window);
            let (left, wide) = table.columns[column];
            let layout = self.layout(row, wide, window);
            let left = table.inset + left + layout.inset;
            return Some((layout, left));
        }
        let layout = self.layout(row, width, window);
        let left = layout.inset;
        Some((layout, left))
    }

    /// Home and End, by what is seen.
    fn go_edge(&mut self, end: bool, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        let head = self.editing.selection().head;
        let Some((layout, _)) = self.laid(head.row, window) else {
            return;
        };
        let x = if end { px(1_000_000.) } else { px(-1.) };
        let place = Place {
            row: head.row,
            at: layout.on_line(layout.line_at(head.at), x),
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
        // an input method goes on composing where it is, whatever is clicked
        if self.marked.is_some() {
            return;
        }
        // it is over all the rest
        if self.press_picture(event, cx) {
            return;
        }
        let Some(frame) = self.seen() else {
            return;
        };
        if let Some(row) = frame.checkbox(event.position) {
            return self.change(cx, |editing| editing.tick(row));
        }
        if let Some(code) = frame.language_at(event.position) {
            let row = code.index;
            return self.ask_language(row, cx);
        }
        let under = frame.under(event.position);
        let place = frame.place(event.position);
        if !event.modifiers.shift
            && event.click_count == 1
            && let Some((title, heading)) = self.note_at(event.position)
        {
            cx.emit(EditorEvent::OpenNote(title, heading));
            return;
        }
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
        if self.held.is_some() {
            return self.drag_picture(event, cx);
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
        self.follow(event.position.y);
        let anchor = self.editing.selection().anchor;
        self.editing.select(anchor, place);
        self.look_for_notes(cx);
        self.hold_caret(cx);
        cx.notify();
    }

    /// What was drawn last, when the note is still what it shows: after a
    /// change its rows are others until the next frame.
    fn seen(&self) -> Option<&Frame> {
        let version = self.editing.version();
        self.frame.as_ref().filter(|frame| frame.version == version)
    }

    /// Past an edge, the note follows the pointer.
    fn follow(&mut self, y: Pixels) {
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

    fn mouse_up(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.selecting = false;
        self.dragging = None;
        self.drop_picture(event, cx);
    }

    fn scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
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

    /// The note that the link under the pointer leads to, and the heading.
    fn note_at(&self, position: Point<Pixels>) -> Option<(String, String)> {
        let (place, on_text) = self.seen()?.exact(position)?;
        let row = self.editing.document().row(place.row);
        // the caret may be past the sign when the pointer is on its half
        let sign = |at: usize| {
            row.rich
                .stretches()
                .find(|(range, _)| range.contains(&at))
                .and_then(|(_, style)| style.atom.clone())
        };
        let before = place.at.checked_sub(ATOM.len_utf8());
        let atoms = [sign(place.at), before.and_then(sign)];
        let over = atoms
            .into_iter()
            .flatten()
            .find_map(|atom| match &atom.object {
                Object::Note { title, heading, .. } => Some((title.clone(), heading.clone())),
                _ => None,
            });
        let boxes = over.is_some() && on_text && self.over_note(position, place);
        over.filter(|_| boxes)
    }

    fn over_note(&self, position: Point<Pixels>, place: Place) -> bool {
        let Some(drawn) = self.frame.as_ref().and_then(|frame| frame.row(place.row)) else {
            return false;
        };
        let inside = position - drawn.words;
        let size = ATOM.len_utf8();
        [Some(place.at), place.at.checked_sub(size)]
            .into_iter()
            .flatten()
            .filter(|at| {
                let rest = drawn.layout.row.rich.text().get(*at..);
                rest.is_some_and(|rest| rest.starts_with(ATOM))
            })
            .any(|at| {
                let boxes = drawn.layout.boxes(&(at..at + size), false);
                boxes
                    .into_iter()
                    .any(|(at, size)| Bounds::new(at, size).contains(&inside))
            })
    }

    /// The address of the link under the pointer.
    fn link_at(&self, position: Point<Pixels>) -> Option<String> {
        let (place, on_text) = self.seen()?.exact(position)?;
        let row = self.editing.document().row(place.row);
        on_text
            .then(|| row.rich.style_after(place.at).link)
            .flatten()
            .map(|link| link.url.clone())
    }

    // --- the clipboard

    fn copy(&mut self, cx: &mut Context<Self>) {
        if !self.editing.selection().is_caret() {
            // what it is in Markdown goes with it, for a paste in a note
            let text = self.editing.selected_text();
            let markdown = self.editing.selected_markdown();
            let item = ClipboardItem::new_string_with_metadata(text, markdown);
            cx.write_to_clipboard(item);
        }
    }

    fn cut(&mut self, cx: &mut Context<Self>) {
        if !self.editing.selection().is_caret() {
            self.copy(cx);
            self.change(cx, |editing| drop(editing.cut()));
        }
    }

    fn paste_text(&mut self, plain: bool, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let own = item.metadata().cloned();
        let Some(text) = item.text() else {
            return;
        };
        let text = text.replace("\r\n", "\n").replace(['\u{c}', '\u{b}'], "\n");
        self.change(cx, |editing| match own {
            // code takes it as it is
            _ if !editing.takes_markdown() => editing.paste(&text),
            Some(markdown) if !plain => editing.paste_markdown(&markdown),
            _ if !plain && clipboard::looks_like_markdown(&text) => editing.paste_markdown(&text),
            _ if text.contains('\n') => editing.paste_markdown(&clipboard::from_plain(&text)),
            _ => editing.paste(&text),
        });
    }

    /// Puts in what was copied from a page or a document. `plain` is the text
    /// that came with it.
    pub fn paste_html(&mut self, html: &str, plain: Option<&str>, cx: &mut Context<Self>) {
        self.change(cx, |editing| match plain {
            Some(plain) if !editing.takes_markdown() => editing.paste(plain),
            _ => editing.paste_markdown(&clipboard::from_html(html, plain)),
        });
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
        if text == " " && self.spaced.take() == Some(self.editing.selection().head) {
            return;
        }
        let composing = self.marked.take();
        let over = range
            .map(|range| self.range_at_utf16(&range))
            .or(composing.clone());
        self.change(cx, |editing| {
            if over.is_some() || text.is_empty() {
                editing.compose(over, text, composing.is_some());
                if composing.is_some() && !text.is_empty() {
                    editing.composed();
                }
            } else {
                editing.insert(text);
            }
        });
        self.typed = true;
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
        let place = self.seen()?.place(point);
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
            .relative()
            .size_full()
            .cursor(self.cursor())
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_scroll(cx.listener(Self::scroll))
            .on_modifiers_changed(cx.listener(Self::keys_held));
        let element = speech::role(element, self.texts.note.clone(), speech);
        let element = keys!(element, cx,
            Backspace => (|this, _, cx| this.change(cx, |e| e.backspace(false))) as Run,
            BackspaceWord => (|this, _, cx| this.change(cx, |e| e.backspace(true))) as Run,
            Delete => (|this, _, cx| this.change(cx, |e| e.delete(false))) as Run,
            DeleteWord => (|this, _, cx| this.change(cx, |e| e.delete(true))) as Run,
            Enter => (|this, _, cx| if !this.list_key(ListKey::Pick, cx) { this.change(cx, Editing::enter); }) as Run,
            Escape => (|this, _, cx| { this.list_key(ListKey::Close, cx); }) as Run,
            DeleteLine => (|this, _, cx| this.change(cx, Editing::delete_line)) as Run,
            LineBreak => (|this, _, cx| this.change(cx, Editing::line_break)) as Run,
            Indent => (|this, _, cx| if !this.list_key(ListKey::Pick, cx) {
                this.change(cx, |e| if !e.next_cell(false) && !e.indent() { e.insert("\t"); });
            }) as Run,
            Outdent => (|this, _, cx| this.change(cx, |e| if !e.next_cell(true) { e.outdent(); })) as Run,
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
            Up => (|this, window, cx| if !this.list_key(ListKey::Up, cx) {
                this.go_lines(-1, false, window, cx);
            }) as Run,
            Down => (|this, window, cx| if !this.list_key(ListKey::Down, cx) {
                this.go_lines(1, false, window, cx);
            }) as Run,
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
            Paste => (|this, _, cx| this.paste_text(false, cx)) as Run,
            PastePlain => (|this, _, cx| this.paste_text(true, cx)) as Run,
            Undo => (|this, _, cx| this.change(cx, |e| { e.undo(); })) as Run,
            Redo => (|this, _, cx| this.change(cx, |e| { e.redo(); })) as Run,
            Bold => (|this, _, cx| this.change(cx, |e| e.toggle(Mark::Bold))) as Run,
            Italic => (|this, _, cx| this.change(cx, |e| e.toggle(Mark::Italic))) as Run,
            Strike => (|this, _, cx| this.change(cx, |e| e.toggle(Mark::Strike))) as Run,
            Code => (|this, _, cx| this.change(cx, |e| e.toggle(Mark::Code))) as Run,
            Underline => (|this, _, cx| this.change(cx, |e| e.toggle(Mark::Underline))) as Run,
            CodeBlock => (|this, _, cx| this.change(cx, Editing::toggle_code_block)) as Run,
            Link => (|this, _, cx| this.ask_link(cx)) as Run,
            Bullets => (|this, _, cx| this.change(cx, |e| e.toggle_list(List::Bullets))) as Run,
            Numbers => (|this, _, cx| this.change(cx, |e| e.toggle_list(List::Numbers))) as Run,
            Tasks => (|this, _, cx| this.change(cx, |e| e.toggle_list(List::Tasks))) as Run,
            Quote => (|this, _, cx| this.change(cx, Editing::toggle_quote)) as Run,
            Heading1 => (|this, _, cx| this.change(cx, |e| e.toggle_heading(1))) as Run,
            Heading2 => (|this, _, cx| this.change(cx, |e| e.toggle_heading(2))) as Run,
            Heading3 => (|this, _, cx| this.change(cx, |e| e.toggle_heading(3))) as Run,
            Heading4 => (|this, _, cx| this.change(cx, |e| e.toggle_heading(4))) as Run,
            Heading5 => (|this, _, cx| this.change(cx, |e| e.toggle_heading(5))) as Run,
            Heading6 => (|this, _, cx| this.change(cx, |e| e.toggle_heading(6))) as Run,
            Text => (|this, _, cx| this.change(cx, Editing::make_text)) as Run,
        );
        let buttons = self.named_buttons(cx);
        element
            .child(NoteElement {
                editor: cx.entity(),
            })
            .children(buttons)
            .children(self.overlays(window, cx))
    }
}
