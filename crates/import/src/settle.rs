// SPDX-License-Identifier: AGPL-3.0-or-later

//! What an importer leaves open, settled once for all of them: titles made
//! unique so that `[[Title]]` finds the right note, links and addresses of
//! files written out, folders put in order, and what the notes are known by.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use app_core::blobs::sha256_hex;
use regex::Captures;

use crate::model::{
    Content, FILE_REF, File, Folder, Model, NOTE_REF, Note, Report, WarningKind, is_mark,
};
use crate::text::{free_name, group, one_line, re, start, trim, wide_len};

/// Letters of a note without a title that name it.
const TITLE: usize = 60;

/// A file name as an address in Markdown.
pub(crate) fn file_address(name: &str) -> String {
    let mut out = String::from("attachments/");
    for byte in name.bytes() {
        // brackets would end the address
        if byte.is_ascii_alphanumeric() || b"-_.!~*';/?:@&=+$,#".contains(&byte) {
            out.push(char::from(byte));
        } else {
            // writing to a string cannot fail
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// Whether `[[title]]` is read as a link to it.
fn linkable(title: &str) -> bool {
    !trim(title).is_empty() && !title.contains(['[', ']', '|', '#', '\n'])
}

fn clean_tags(tags: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let tags = tags
        .iter()
        .map(|tag| trim(trim(tag).trim_start_matches('#')));
    tags.filter(|tag| !tag.is_empty() && seen.insert(tag.to_lowercase()))
        .map(str::to_owned)
        .collect()
}

/// Titles, each one's own whatever the case.
fn titles(notes: &[Note]) -> HashMap<String, String> {
    let mut used = HashSet::new();
    let mut titles = HashMap::new();
    for note in notes {
        let title = if note.title.is_empty() {
            one_line(&snippet(&note.body, TITLE))
        } else {
            one_line(&note.title)
        };
        let mut own = title.clone();
        let mut n = 2;
        while !own.is_empty() && !used.insert(own.to_lowercase()) {
            own = format!("{title} {n}");
            n += 1;
        }
        titles.insert(note.key.clone(), own);
    }
    titles
}

/// The files of a note that are there, with names a file can have, and those
/// names by the ones the text uses.
fn files(
    note: &Note,
    title: &str,
    has: &dyn Fn(&str) -> bool,
    report: &mut Report,
) -> (Vec<File>, HashMap<String, String>) {
    let mut files: Vec<File> = Vec::new();
    let mut names = HashMap::new();
    for file in &note.files {
        if names.contains_key(&file.name) {
            continue;
        }
        if let Content::Entry(entry) = &file.content
            && !has(entry)
        {
            report.of(title, WarningKind::FileMissing, &file.name);
            continue;
        }
        let name = file.name.replace(['/', '\\'], "_");
        let name = match trim(&name) {
            "" => "file",
            name => name,
        };
        let name = free_name(name, |name| files.iter().any(|file| file.name == name));
        names.insert(file.name.clone(), name.clone());
        files.push(File {
            name,
            ..file.clone()
        });
    }
    (files, names)
}

/// Writes out the marks of a note's text.
fn written(
    note: &Note,
    title: &str,
    titles: &HashMap<String, String>,
    names: &HashMap<String, String>,
    report: &mut Report,
) -> String {
    let links = re!(&format!(
        r"\[\[{NOTE_REF}((?:#[^\]|\n]*)?)((?:\|[^\]\n]*)?)\]\]"
    ));
    let body = links.replace_all(&note.body, |found: &Captures| {
        let (fallback, heading, alias) = (group(found, 2), group(found, 3), group(found, 4));
        let label = alias.strip_prefix('|').unwrap_or_default();
        let said = |words: &str| if label.is_empty() { words } else { label }.to_owned();
        let Some(target) = titles.get(group(found, 1)) else {
            report.of(title, WarningKind::LinkMissing, fallback);
            return if linkable(fallback) {
                format!("[[{fallback}{heading}{alias}]]")
            } else {
                said(fallback)
            };
        };
        if !linkable(target) {
            report.of(title, WarningKind::Simplified, target);
            return said(target);
        }
        // a label that says the title again is left out
        let alias = if label == target { "" } else { alias };
        format!("[[{target}{heading}{alias}]]")
    });
    let body = re!(NOTE_REF).replace_all(&body, |found: &Captures| {
        let title = titles.get(group(found, 1)).map(String::as_str);
        title.unwrap_or(group(found, 2)).to_owned()
    });
    let body = re!(FILE_REF).replace_all(&body, |found: &Captures| {
        let name = group(found, 1);
        let own = names.get(name);
        if own.is_none() && !note.files.iter().any(|file| file.name == name) {
            report.of(title, WarningKind::FileMissing, name);
        }
        file_address(own.map_or(name, String::as_str))
    });
    body.into_owned()
}

/// Folders after the one they are in. One in a folder nobody knows, or in a
/// loop of them, is at the top.
fn in_order(folders: Vec<Folder>) -> Vec<Folder> {
    let keys: HashSet<String> = folders.iter().map(|folder| folder.key.clone()).collect();
    let mut left = folders;
    for folder in &mut left {
        folder.parent.take_if(|parent| !keys.contains(parent));
    }
    let mut placed = HashSet::new();
    let mut out: Vec<Folder> = Vec::with_capacity(left.len());
    while !left.is_empty() {
        let ready = |folder: &Folder, placed: &HashSet<String>| {
            folder
                .parent
                .as_ref()
                .is_none_or(|parent| placed.contains(parent))
        };
        if !left.iter().any(|folder| ready(folder, &placed)) {
            for folder in &mut left {
                folder.parent = None;
            }
        }
        let (next, rest): (Vec<Folder>, Vec<Folder>) =
            left.into_iter().partition(|folder| ready(folder, &placed));
        for folder in next {
            if placed.insert(folder.key.clone()) {
                out.push(folder);
            }
        }
        left = rest;
        left.retain(|folder| !placed.contains(&folder.key));
    }
    out
}

/// Settles a model. `has` tells which paths the export has.
pub(crate) fn settle(model: Model, has: &dyn Fn(&str) -> bool, report: &mut Report) -> Model {
    let titles = titles(&model.notes);
    let notes = model.notes.into_iter().map(|note| {
        let title = titles.get(&note.key).cloned().unwrap_or_default();
        let (files, names) = files(&note, &title, has, report);
        Note {
            body: written(&note, &title, &titles, &names, report),
            tags: clean_tags(&note.tags),
            files,
            title,
            ..note
        }
    });
    let notes = notes.collect();
    Model {
        folders: in_order(model.folders),
        notes,
    }
}

/// The key of a note that its path alone does not tell: another export can
/// have a note at the same path, so what it says is in it too. An id is
/// enough by itself.
pub(crate) fn key_with_text(note: &Note) -> String {
    if note.key.starts_with("id:") {
        return note.key.clone();
    }
    let hash = sha256_hex(format!("{}\n{}", note.title, note.body).as_bytes());
    format!("{}\n{}", note.key, &hash[..16])
}

/// The start of a note as plain text, `most` letters of it: links and marks
/// read as their words.
pub(crate) fn snippet(body: &str, most: usize) -> String {
    let text = re!(NOTE_REF).replace_all(body, "$2");
    let text = text.replace(is_mark, "");
    let text = re!(r"!\[[^\]]*\]\([^)]*\)(\{[^}]*\})?").replace_all(&text, "");
    let link = re!(r"\[\[([^\]|#]*)(#[^\]|]*)?(?:\|([^\]]*))?\]\]");
    let text = link.replace_all(&text, |found: &Captures| {
        let words = found.get(3).or(found.get(1));
        words.map_or("", |words| words.as_str()).to_owned()
    });
    let text = re!(r"\[([^\]]*)\]\([^)]*\)").replace_all(&text, "$1");
    let start_of_line = re!(r"(?m)^\s*(?:>\s*)*(?:#+\s|[-*+]\s(?:\[[ xX]\]\s)?|\d+[.)]\s)?");
    let text = start_of_line.replace_all(&text, "");
    // tables read as their cells
    let rule = re!(r"(?m)^\s*\|?(\s*:?-+:?\s*\|)+\s*:?-*:?\s*$");
    let text = rule.replace_all(&text, "").replace('|', " ");
    let flat = one_line(&text.replace(['*', '_', '~', '`'], ""));
    if wide_len(&flat) > most {
        format!("{}…", start(&flat, most))
    } else {
        flat
    }
}
