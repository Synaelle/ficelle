// SPDX-License-Identifier: AGPL-3.0-or-later

//! The apps notes can come from.

mod apple_notes;
mod bear;
mod day_one;
mod evernote;
mod html;
mod joplin;
mod keep;
mod lexical;
mod logseq;
mod markdown;
mod notion;
mod notion_html;
mod obsidian;
mod opml;
mod roam;
mod simplenote;
mod standard_notes;
mod tomboy;
mod zettlr;

use serde_json::Value;

use crate::export::Export;
use crate::model::{Model, Report, WarningKind};

/// Reads the export of one app.
#[expect(clippy::struct_excessive_bools, reason = "each is on or off by itself")]
pub struct Importer {
    /// Its name in the language files and with each note it brought in.
    pub id: &'static str,
    /// The app's own name.
    pub app: &'static str,
    /// Whether an export of it can be a folder.
    pub folder: bool,
    /// Whether it can be a file, an archive most of the time.
    pub file: bool,
    /// The endings of those files, for the file picker.
    pub endings: &'static [&'static str],
    /// Notes are known by their path in the export, which another export
    /// can share: their text tells them apart then.
    pub(crate) path_keys: bool,
    /// The text is made from HTML, and what is made of it can change from a
    /// version of the app to the next, and with it the keys of the notes.
    pub(crate) from_html: bool,
    /// The folders without a note are made too.
    pub(crate) empty_folders: bool,
    /// How sure it is that an export is one of its app, 0 to 1.
    pub(crate) sure: fn(&Export) -> f32,
    pub(crate) read: fn(&mut Export, &mut Report) -> Model,
}

impl std::fmt::Debug for Importer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Importer").field(&self.id).finish()
    }
}

impl PartialEq for Importer {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for Importer {}

/// The importers in the order they are shown, the apps most people come
/// from first.
pub static IMPORTERS: [Importer; 17] = [
    notion::IMPORTER,
    evernote::IMPORTER,
    keep::IMPORTER,
    apple_notes::IMPORTER,
    obsidian::IMPORTER,
    joplin::IMPORTER,
    simplenote::IMPORTER,
    bear::IMPORTER,
    standard_notes::IMPORTER,
    logseq::IMPORTER,
    day_one::IMPORTER,
    roam::IMPORTER,
    zettlr::IMPORTER,
    opml::IMPORTER,
    tomboy::IMPORTER,
    html::IMPORTER,
    markdown::IMPORTER,
];

/// The importer that is surest an export is its app's, `None` when none is
/// at all.
pub fn detect(export: &Export) -> Option<&'static Importer> {
    let mut best = None;
    let mut most = 0.0;
    for importer in &IMPORTERS {
        let sure = (importer.sure)(export);
        if sure > most {
            best = Some(importer);
            most = sure;
        }
    }
    best
}

/// The importer to read an export with when `picked` was chosen for it: that
/// one unless the export is not its app's at all, then the surest.
pub fn importer_for(export: &Export, picked: &'static Importer) -> Option<&'static Importer> {
    if (picked.sure)(export) > 0.0 {
        Some(picked)
    } else {
        detect(export)
    }
}

/// The paths of an export that `wanted` takes, in their order.
fn paths(export: &Export, wanted: impl Fn(&str) -> bool) -> Vec<String> {
    let paths = export.paths().iter().filter(|path| wanted(path));
    paths.cloned().collect()
}

/// Whether an export has a path that `wanted` takes.
fn has(export: &Export, wanted: impl Fn(&str) -> bool) -> bool {
    export.paths().iter().any(|path| wanted(path))
}

/// An entry read as JSON. One that is none is told, and `None`.
fn json(export: &mut Export, path: &str, report: &mut Report) -> Option<Value> {
    let text = export.text(path, Some(report)).ok();
    let value = text.and_then(|text| serde_json::from_str(&text).ok());
    if value.is_none() {
        report.add(WarningKind::Unreadable, path);
    }
    value
}

/// The text of a value, or a number written out, empty for all else.
fn said(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(_) | Value::Bool(_) => value.to_string(),
        _ => String::new(),
    }
}

/// The items of a list, none when it is no list.
fn items(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

/// A date written as text.
fn date(value: &Value) -> Option<i64> {
    crate::dates::any(value.as_str()?)
}

/// Whether a value is `true`.
fn is_true(value: &Value) -> bool {
    *value == Value::Bool(true)
}

/// A number rounded as a browser does, halves up. `None` past what a date
/// can be.
fn rounded(number: f64) -> Option<i64> {
    const MOST: f64 = 8.64e15;
    let whole = (number + 0.5).floor();
    #[expect(
        clippy::cast_possible_truncation,
        reason = "whole and in range by then"
    )]
    (whole.abs() <= MOST).then_some(whole as i64)
}
