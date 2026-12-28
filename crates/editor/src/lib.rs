// SPDX-License-Identifier: AGPL-3.0-or-later

//! The rich text editor of the desktop app.
//!
//! A note is its Markdown, always: it is read into rows of styled words to
//! be shown, and an edit rewrites the piece of Markdown it touches and
//! nothing else, so opening a note never changes it.

mod clipboard;
mod document;
mod edit;
mod emoji;
mod find;
mod highlight;
mod parse;
mod patch;
mod rich;
mod row;
mod spring;
mod view;
mod write;

pub use clipboard::from_html;
pub use document::{Document, Place};
pub use edit::{Cells, Editing, Formats, List, Selection, Side, Step, Typing};
pub use highlight::LANGUAGES;
pub use rich::{ATOM, Atom, Image, Link, Mark, Object, Rich, Style, Wrap};
pub use row::{Align, Callout, Grid, Item, Kind, Level, Marker, Row};
pub use view::{
    Callouts, Clipboard, CodeColors, Copy, Cut, Editor, EditorEvent, Look, Measure, MenuOn, Notes,
    Paste, Picture, Pictures, ROOM, Spelling, Suggestion, Texts, bind_keys, bound, unbound,
};
