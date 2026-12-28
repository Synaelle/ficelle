// SPDX-License-Identifier: AGPL-3.0-or-later

//! Reads the exports of other notes apps and brings them in as notes.
//!
//! An importer knows the export of one app and nothing else: it reads it
//! into folders and notes, and what comes after is the same for all of them.
//! Titles, links and file names are settled, notes that an earlier import
//! brought in are left out, and the rest is written a batch at a time.
//!
//! ```no_run
//! # use std::sync::atomic::AtomicBool;
//! # fn import<N: app_import::Notes>(notes: &N) -> Result<(), N::Error> {
//! let export = app_import::Export::open("Export.zip".as_ref())?;
//! if let Some(importer) = app_import::detect(&export) {
//!     let mut preview =
//!         app_import::Preview::read(export, importer, "Tags: {tags}", notes, &mut |_, _| {})?;
//!     let stop = AtomicBool::new(false);
//!     preview.write("Notion, Dec 28, 2026", None, notes, &mut |_, _| {}, &stop)?;
//! }
//! # Ok(())
//! # }
//! ```

mod apps;
mod dates;
mod dom;
mod export;
mod front;
mod links;
mod model;
mod preview;
mod settle;
mod single;
#[cfg(test)]
mod tests;
mod text;
mod xml;

pub use apps::{IMPORTERS, Importer, detect, importer_for};
pub use export::Export;
pub use model::{Warning, WarningKind};
pub use preview::{Counts, FirstNote, Notes, Preview, Written, count_warnings};
pub use single::{FileNote, Placed, is_markdown_file, markdown_note, place, text_note};
