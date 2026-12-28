// SPDX-License-Identifier: AGPL-3.0-or-later

//! The rich text editor of the desktop app.
//!
//! A note is its Markdown, always: it is read into rows of styled words to
//! be shown, and an edit rewrites the piece of Markdown it touches and
//! nothing else, so opening a note never changes it.

mod document;
mod edit;
mod parse;
mod rich;
mod row;
mod view;
mod write;

pub use document::{Document, Place};
pub use edit::{Editing, List, Selection, Step};
pub use rich::{Link, Mark, Rich, Style};
pub use row::{Item, Kind, Level, Marker, Row};
pub use view::{Editor, EditorEvent, Look, bind_keys};
