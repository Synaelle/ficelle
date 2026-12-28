// SPDX-License-Identifier: AGPL-3.0-or-later

//! The note on screen: keys, mouse, input methods, scrolling.

mod caret;
mod copying;
mod draw;
mod element;
mod frame;
mod handles;
mod layout;
mod menu;
mod overlay;
mod pictures;
mod pointer;
mod room;
mod speech;
mod spelling;
mod table;
#[cfg(test)]
mod tests;

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    Action, App, Bounds, Context, EntityInputHandler, EventEmitter, FocusHandle, Focusable, Hsla,
    KeyBinding, Keystroke, MouseButton, Pixels, Point, SharedString, Task, TextRun, UTF16Selection,
    Window, actions, div, px,
};

use crate::document::Place;
use crate::edit::{Editing, List, Step, Typing};
use crate::find::Finder;
use crate::highlight::Token;
use crate::rich::Mark;
use crate::row::Kind;
pub use copying::Clipboard;
use element::{Flow, NoteElement};
use frame::Frame;
pub use layout::ROOM;
use layout::{Layouts, Marked};
pub use menu::MenuOn;
use overlay::{ListKey, Menu, Suggest};
pub use overlay::{Notes, Suggestion, Texts};
pub use pictures::{Picture, Pictures};
pub use spelling::Spelling;

actions!(
    editor,
    [
        Backspace,
        BackspaceWord,
        Bold,
        Bullets,
        Code,
        CodeBlock,
        /// Copies what is selected. The app takes it when that is a picture.
        Copy,
        /// The same, and takes it out.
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
        OpenMenu,
        Outdent,
        PageDown,
        PageUp,
        /// Puts in what is on the clipboard. The app takes it when it reads more
        /// than text from there.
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
        KeyBinding::new("menu", OpenMenu, at),
        KeyBinding::new("shift-f10", OpenMenu, at),
    ]);
}

/// Takes what `key` does away. `None` for one that is none.
#[must_use]
pub fn unbound(key: &str) -> Option<KeyBinding> {
    readable(key).map(|key| KeyBinding::new(key, gpui::NoAction {}, Some(CONTEXT)))
}

/// `key` when it is one. GPUI only takes a name that lasts, and ends the app
/// on one it cannot read. A few bytes for each key someone chooses.
fn readable(key: &str) -> Option<&'static str> {
    let key: &'static str = key.to_owned().leak();
    let mut strokes = key.split_whitespace().peekable();
    strokes.peek()?;
    strokes
        .all(|stroke| Keystroke::parse(stroke).is_ok())
        .then_some(key)
}

/// Another key for one of the actions a person can choose the key of: `bold`,
/// `italic`, `strike`, `code`, `link`, `checklist` or `deleteLine`. `None`
/// for any other, or a `key` that is none.
#[must_use]
pub fn bound(action: &str, key: &str) -> Option<KeyBinding> {
    fn bind(key: &'static str, action: impl Action) -> KeyBinding {
        KeyBinding::new(key, action, Some(CONTEXT))
    }
    let key = readable(key)?;
    Some(match action {
        "bold" => bind(key, Bold),
        "italic" => bind(key, Italic),
        "strike" => bind(key, Strike),
        "code" => bind(key, Code),
        "link" => bind(key, Link),
        "checklist" => bind(key, Tasks),
        "deleteLine" => bind(key, DeleteLine),
        _ => return None,
    })
}

/// How wide the lines of a note get in the room there is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Measure {
    /// No narrower than this, as long as there is room.
    pub least: Pixels,
    /// No wider than this.
    pub most: Pixels,
    /// The part of the room the lines take between the two.
    pub part: f32,
}

impl Measure {
    /// The width of the lines in `room`, `margin` left free on each side.
    fn width(&self, room: Pixels, margin: Pixels) -> Pixels {
        (room * self.part)
            .max(self.least)
            .min(self.most)
            .min(room - margin * 2.)
    }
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
    /// No more room between two paragraphs than between two lines. Copied and
    /// pasted, an empty line is then one of the note, else it is the room
    /// between two paragraphs.
    pub even: bool,
    /// How wide the lines get.
    pub measure: Measure,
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
#[derive(Debug, Clone, PartialEq)]
pub enum EditorEvent {
    /// The note's Markdown changed.
    Changed,
    /// A link was followed.
    OpenLink {
        /// Its address.
        url: String,
        /// With Ctrl held: it was meant, and need not be asked about.
        at_once: bool,
        /// Where in the window, for a menu.
        position: Point<Pixels>,
    },
    /// A link is wanted: ask for its address.
    AskLink {
        /// The address it has, empty for none.
        url: String,
        /// There are no words to link: ask for them too, and give both to
        /// [`Editor::put_link`]. Else the address is for
        /// [`Editor::set_link`].
        text_too: bool,
        /// Where in the window the words are, to leave them in sight.
        around: Bounds<Pixels>,
    },
    /// The menu was asked for, with the mouse or a key.
    Menu {
        /// Where in the window.
        position: Point<Pixels>,
        /// What it is about.
        on: MenuOn,
    },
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
    room: room::Room,
    tables: table::Tables,
    /// How high each row is about to be, for the note at a version and a width.
    guessed: RefCell<Option<element::Guesses>>,
    /// How far the blocks wider than the note are moved sideways, by row.
    shifts: Vec<(usize, Pixels)>,
    flows: HashMap<usize, Flow>,
    source_of_pictures: Option<Rc<dyn Pictures>>,
    pictures: HashMap<String, Picture>,
    /// The picture held, its handle, or the words selected.
    held: Option<handles::Held>,
    /// The button went down here, and may be let go as a click.
    pressed: Option<pointer::Pressed>,
    /// Where what the app carries over the note would land.
    dropping: Option<Place>,
    /// What the menu was last asked for.
    asked: Option<menu::Asked>,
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
    /// The caret was put somewhere since the note was opened.
    placed: bool,
    clipboard: Option<Rc<dyn Clipboard>>,
    /// What the buttons show for what is selected in the note at a version.
    lit: RefCell<Option<menu::Lit>>,
    spelled: spelling::Spelled,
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
            room: room::Room::default(),
            tables: table::Tables::default(),
            guessed: RefCell::default(),
            shifts: Vec::new(),
            flows: HashMap::new(),
            source_of_pictures: None,
            pictures: HashMap::new(),
            held: None,
            pressed: None,
            dropping: None,
            asked: None,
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
            placed: false,
            clipboard: None,
            lit: RefCell::default(),
            spelled: spelling::Spelled::default(),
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
        let typing = self.editing.typing;
        self.editing = Editing::new(source);
        self.editing.typing = typing;
        self.top = (0, px(0.));
        self.scrolled = px(0.);
        self.reveal = false;
        self.show = None;
        self.placed = false;
        self.lit.take();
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

    /// Changes what typing turns into something else.
    pub fn set_typing(&mut self, typing: Typing, cx: &mut Context<Self>) {
        self.editing.typing = typing;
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
        self.pressed = None;
        self.dropping = None;
        self.asked = None;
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
        self.show_heading_that(|heading| heading.trim().to_lowercase() == wanted, cx)
    }

    fn show_heading_that(&mut self, is: impl Fn(&str) -> bool, cx: &mut Context<Self>) -> bool {
        let row = self
            .editing
            .document()
            .rows()
            .position(|row| matches!(row.kind, Kind::Heading(_)) && is(&row.rich.said()));
        if let Some(row) = row {
            self.go_to_place((row, px(0.)), cx);
        }
        row.is_some()
    }

    /// Brings a row in sight.
    fn show_row(&mut self, row: usize) {
        self.show = Some(Place { row, at: 0 });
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
        self.placed = true;
        self.room.whole_head = false;
        if matches!(self.held, Some(handles::Held::Words(_))) {
            // others are selected now
            self.held = None;
        }
        self.look_for_notes(cx);
        self.reveal = true;
        self.hold_caret(cx);
        cx.notify();
    }

    fn go(&mut self, step: Step, extend: bool, cx: &mut Context<Self>) {
        self.change(cx, |editing| editing.go(step, extend));
        self.room.whole_head = step == Step::Start;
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
        self.room.whole_head = lines < 0 && self.on_first_line(window);
    }

    /// Whether nothing is above the caret's line.
    fn on_first_line(&mut self, window: &mut Window) -> bool {
        let head = self.editing.selection().head;
        let first = match self.editing.document().row(head.row).kind {
            Kind::Cell { line: 0, column } => column == head.row,
            _ => head.row == 0,
        };
        first
            && self
                .laid(head.row, window)
                .is_some_and(|(layout, _)| layout.line_at(head.at) == 0)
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
        // the note's own keys, name and mouse. What is drawn is beside it, not
        // in it: a field at the head of the note has other keys
        let element = div()
            .id("note")
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .absolute()
            .inset_0()
            .cursor(self.cursor())
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::right_down))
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
            Escape => (|this, _, cx| if !this.escape(cx) { cx.propagate(); }) as Run,
            DeleteLine => (|this, _, cx| this.change(cx, Editing::delete_line)) as Run,
            LineBreak => (|this, _, cx| this.change(cx, Editing::line_break)) as Run,
            Indent => (|this, _, cx| if !this.list_key(ListKey::Pick, cx) {
                this.change(cx, |e| if !e.next_cell(false) && !e.indent() { e.insert("\t"); });
            }) as Run,
            Outdent => (|this, _, cx| {
                let mut used = false;
                this.change(cx, |e| used = e.next_cell(true) || e.outdent());
                if !used { cx.propagate(); }
            }) as Run,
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
            Paste => (|this, _, cx| this.paste(false, cx)) as Run,
            PastePlain => (|this, _, cx| this.paste(true, cx)) as Run,
            Undo => (|this, _, cx| this.change(cx, |e| { e.undo(); })) as Run,
            Redo => (|this, _, cx| this.change(cx, |e| { e.redo(); })) as Run,
            Bold => (|this, _, cx| this.change(cx, |e| e.toggle(Mark::Bold))) as Run,
            Italic => (|this, _, cx| this.change(cx, |e| e.toggle(Mark::Italic))) as Run,
            Strike => (|this, _, cx| this.change(cx, |e| e.toggle(Mark::Strike))) as Run,
            Code => (|this, _, cx| this.change(cx, |e| e.toggle(Mark::Code))) as Run,
            Underline => (|this, _, cx| this.change(cx, |e| e.toggle(Mark::Underline))) as Run,
            CodeBlock => (|this, _, cx| this.change(cx, Editing::toggle_code_block)) as Run,
            Link => (|this, _, cx| if !this.asks_link(cx) { cx.propagate(); }) as Run,
            OpenMenu => (|this, _, cx| this.open_menu(cx)) as Run,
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
        div()
            .relative()
            .size_full()
            .child(element)
            .child(NoteElement {
                editor: cx.entity(),
            })
            .children(buttons)
            .children(self.overlays(window, cx))
    }
}
