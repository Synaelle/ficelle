// SPDX-License-Identifier: AGPL-3.0-or-later

//! Simplenote: `notes.json`, alone or in its zip, with the notes in use and
//! those in the trash. A note's first line is its title.

use regex::Captures;
use serde_json::Value;

use super::{Importer, date, is_true, items, json, said};
use crate::export::{Export, base_name, dir_name};
use crate::model::{Model, Note, Report, note_ref};
use crate::text::{re, trim, unix_lines};

pub(super) const IMPORTER: Importer = Importer {
    id: "simplenote",
    app: "Simplenote",
    folder: false,
    file: true,
    endings: &["zip", "json"],
    path_keys: false,
    from_html: false,
    empty_folders: false,
    sure: |export| match file(export) {
        Some(path) if base_name(dir_name(&path)) == "source" => 0.95,
        Some(_) => 0.6,
        None => 0.0,
    },
    read,
};

fn file(export: &Export) -> Option<String> {
    let mut paths = export.paths().iter();
    paths.find(|path| base_name(path) == "notes.json").cloned()
}

fn read(export: &mut Export, report: &mut Report) -> Model {
    let path = file(export);
    let json = path.and_then(|path| json(export, &path, report));
    let json = json.unwrap_or_default();
    let mut notes: Vec<Note> = Vec::new();
    for (list, trashed) in [("activeNotes", false), ("trashedNotes", true)] {
        for item in items(&json[list]) {
            let own = note(item, notes.len());
            notes.push(Note { trashed, ..own });
        }
    }
    Model {
        folders: Vec::new(),
        notes,
    }
}

fn note(item: &Value, index: usize) -> Note {
    let text = unix_lines(&said(&item["content"]));
    let (title, body) = text.split_once('\n').unwrap_or((&text, ""));
    let title = re!(r"^#+\s*").replace(title, "");
    // links between notes, by their id
    let link = re!(r"\[([^\]\n]*)\]\(simplenote://note/([\w-]+)\)");
    let body = link.replace_all(body.trim_start_matches('\n'), |found: &Captures| {
        format!("[[{}|{}]]", note_ref(&found[2], &found[1]), &found[1])
    });
    let id = &item["id"];
    let pinned = items(&item["systemTags"]).iter().any(|tag| tag == "pinned");
    Note {
        key: if id.is_null() {
            index.to_string()
        } else {
            said(id)
        },
        title: trim(&title).to_owned(),
        body: body.into_owned(),
        tags: items(&item["tags"]).iter().map(said).collect(),
        created: date(&item["creationDate"]),
        updated: date(&item["lastModified"]),
        pinned: pinned || is_true(&item["pinned"]),
        ..Note::default()
    }
}
