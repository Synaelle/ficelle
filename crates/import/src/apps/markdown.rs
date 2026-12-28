// SPDX-License-Identifier: AGPL-3.0-or-later

//! Any folder of Markdown files (Typora, iA Writer, an export of this
//! app…), and what every app that keeps Markdown shares: a note for each
//! file, folders as they are, front matter for the title, the tags and the
//! dates, else a first heading and the date of the file.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use super::{Importer, has, paths};
use crate::export::{Export, base_name, dir_name, dirs_above, is_hidden, stem};
use crate::front;
use crate::links::{Index, Linking, NoteFiles, is_markdown, rewrite};
use crate::model::{Content, Folder, Model, Note, Report, WarningKind, with_keys, without_marks};
use crate::text::{group, re, trim, trim_end, unix_lines};

pub(super) const IMPORTER: Importer = Importer {
    id: "markdown",
    app: "Markdown",
    folder: true,
    file: true,
    endings: &["zip", "md", "markdown", "tar"],
    path_keys: true,
    from_html: false,
    empty_folders: true,
    sure: |export| if has(export, is_markdown) { 0.3 } else { 0.0 },
    read,
};

/// What an app's own syntax and files say of a note, read before the steps
/// all share.
#[derive(Default)]
pub(super) struct Own {
    /// The text with that syntax as plain Markdown, `None` when it has none.
    pub text: Option<String>,
    pub title: Option<String>,
    pub tags: Vec<String>,
    pub created: Option<i64>,
    pub updated: Option<i64>,
    pub pinned: Option<bool>,
    pub trashed: bool,
    /// Steadier than the path: an id the app gives.
    pub key: Option<String>,
}

type Prepare<'a> = dyn Fn(&str, &str, &mut Report) -> Own + 'a;
/// Gives the folder of a path.
pub(super) type FolderOf<'a> = dyn Fn(&str) -> Option<String> + 'a;

/// How an app keeps its Markdown.
pub(super) struct Family<'a> {
    pub notes: Vec<String>,
    pub folders: Vec<Folder>,
    /// The folder of a note, the nearest of `folders` it is in by default.
    pub folder_of: Option<&'a FolderOf<'a>>,
    /// `#tags` in the text count.
    pub inline_tags: bool,
    /// A note is called as its file is, a first heading stays in the text.
    pub file_titles: bool,
    /// The title of a note that says none, its file's name by default.
    pub title_of: fn(&str) -> String,
    /// Other names notes are linked by, with their paths.
    pub aliases: Vec<(String, String)>,
    /// Reads what is the app's own, given the text and the path.
    pub prepare: &'a Prepare<'a>,
}

impl Family<'_> {
    /// Notes in folders as the paths say, those `skip` takes left out.
    pub fn new(notes: Vec<String>, skip: impl Fn(&str) -> bool) -> Self {
        Self {
            folders: folders_of(notes.iter().map(String::as_str), skip),
            notes,
            folder_of: None,
            inline_tags: false,
            file_titles: false,
            title_of: |path| stem(path).to_owned(),
            aliases: Vec::new(),
            prepare: &|_, _, _| Own::default(),
        }
    }
}

/// The folders `paths` are in, each one's path being its key.
pub(super) fn folders_of<'a>(
    paths: impl IntoIterator<Item = &'a str>,
    skip: impl Fn(&str) -> bool,
) -> Vec<Folder> {
    let above = paths.into_iter().flat_map(dirs_above);
    let folders = in_tree_order(above.filter(|dir| !skip(dir)));
    let folders = folders.into_iter().map(|dir| {
        let parent = dir_name(dir);
        Folder {
            key: dir.to_owned(),
            parent: (!parent.is_empty()).then(|| parent.to_owned()),
            name: base_name(dir).to_owned(),
        }
    });
    folders.collect()
}

/// Folders once each, those at the top first, by name.
pub(super) fn in_tree_order<'a>(dirs: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
    let dirs: HashSet<&str> = dirs.collect();
    let mut dirs: Vec<&str> = dirs.into_iter().collect();
    dirs.sort_by_cached_key(|dir| (dir.matches('/').count(), dir.to_lowercase(), Reverse(*dir)));
    dirs
}

/// The folder of `kept` nearest above a path.
pub(super) fn folder_of(path: &str, kept: &HashSet<String>) -> Option<String> {
    let mut above = dirs_above(path);
    above.find(|dir| kept.contains(*dir)).map(str::to_owned)
}

/// The keys of folders.
pub(super) fn keys(folders: &[Folder]) -> HashSet<String> {
    folders.iter().map(|folder| folder.key.clone()).collect()
}

/// The settings at the top of a file that are read, the rest is told.
const FIELDS: [&str; 16] = [
    "title",
    "tags",
    "tag",
    "keywords",
    "aliases",
    "alias",
    "created",
    "date",
    "date created",
    "creation_date",
    "updated",
    "modified",
    "date modified",
    "lastmod",
    "id",
    "pinned",
];

/// Reads the notes of an app that keeps Markdown.
pub(super) fn read_family(export: &mut Export, family: Family, report: &mut Report) -> Model {
    let mut index = Index::new(export.paths(), &family.notes);
    for (name, path) in &family.aliases {
        index.alias(name, path);
    }
    let kept = keys(&family.folders);
    let total = family.notes.len();
    let mut notes = Vec::with_capacity(total);
    // links name notes by their path, the app may know them by an id
    let mut key_of = HashMap::new();
    for (done, path) in family.notes.iter().enumerate() {
        report.progress(done, total);
        let Ok(text) = export.text(path, Some(report)) else {
            report.add(WarningKind::Unreadable, path);
            continue;
        };
        let text = without_marks(unix_lines(&text));
        let own = (family.prepare)(&text, path, report);
        let folder = match family.folder_of {
            Some(folder_of) => folder_of(path),
            None => folder_of(path, &kept),
        };
        let note = Note {
            folder,
            ..read_note(own, &text, path, &family, (&index, export), report)
        };
        if note.key != *path {
            key_of.insert(path.clone(), note.key.clone());
        }
        notes.push(note);
    }
    report.progress(total, total);
    if !key_of.is_empty() {
        for note in &mut notes {
            note.body = with_keys(&note.body, |key| key_of.get(key).cloned());
        }
    }
    Model {
        folders: family.folders,
        notes,
    }
}

fn read_note(
    own: Own,
    text: &str,
    path: &str,
    family: &Family,
    (index, export): (&Index, &Export),
    report: &mut Report,
) -> Note {
    let (front, mut body) = front::split(own.text.as_deref().unwrap_or(text));
    let title = own.title.unwrap_or_else(|| front.text("title"));
    let mut title = trim(&title).to_owned();
    if title.is_empty()
        && !family.file_titles
        && let (Some(heading), rest) = front::take_heading(body)
    {
        heading.clone_into(&mut title);
        body = rest;
    }
    if title.is_empty() {
        title = (family.title_of)(path);
    }
    let mut tags = own.tags;
    for name in ["tags", "tag", "keywords"] {
        tags.extend(front.list(name));
    }
    if family.inline_tags {
        tags.extend(inline_tags(body));
    }
    let aliases = [front.list("aliases"), front.list("alias")].concat();
    if !aliases.is_empty() {
        let aliases = format!("aliases: {}", aliases.join(", "));
        report.of(&title, WarningKind::Dropped, aliases);
    }
    for field in &front.fields {
        if !FIELDS.contains(&field.name.as_str()) {
            let lines = re!(r"\s*\n\s*").replace_all(&field.lines, " ");
            report.of(&title, WarningKind::Dropped, lines);
        }
    }
    let mut files = NoteFiles::default();
    let note = Linking {
        from: path,
        title: &title,
        index,
    };
    let body = rewrite(body, &note, &mut files, report);
    let of_file = export.modified(path);
    let created = ["created", "date", "date created", "creation_date"];
    let created = own.created.or_else(|| front.date(&created));
    let updated = ["updated", "modified", "date modified", "lastmod"];
    let updated = own.updated.or_else(|| front.date(&updated));
    // the id an export of this app writes outlives another name
    let id = front.text("id");
    let id = re!(r"(?i)^[0-9a-f-]{36}$")
        .is_match(&id)
        .then(|| format!("id:{id}"));
    Note {
        key: own.key.or(id).unwrap_or_else(|| path.to_owned()),
        folder: None,
        body: trim_end(body.trim_start_matches('\n')).to_owned(),
        title,
        tags,
        created: created.or(updated).or(of_file),
        updated: updated.or(of_file).or(created),
        pinned: own.pinned.unwrap_or_else(|| front.text("pinned") == "true"),
        trashed: own.trashed,
        files: files.files,
    }
}

/// The `#tag`s and `#a/b`s of a text, out of its code, its links and its
/// headings. `#123` is the number of an issue.
pub(super) fn inline_tags(text: &str) -> Vec<String> {
    let code = re!(r"(?:^|\n)(?:```[^\n]*\n[^]*?\n```|~~~[^\n]*\n[^]*?\n~~~)");
    let words = code.replace_all(text, "\n");
    let words = re!(r"`[^`\n]*`").replace_all(&words, "");
    let words = re!(r"\[[^\]\n]*\]\([^)\n]*\)").replace_all(&words, "");
    let tag = re!(r"(?:^|[\s(,;])#([\p{L}\p{N}_][\p{L}\p{N}_/-]*)");
    let tags = tag.captures_iter(&words).filter_map(|found| {
        let tag = group(&found, 1).trim_end_matches(['/', '-']);
        let number = tag.bytes().all(|byte| byte.is_ascii_digit());
        (!number).then(|| tag.to_owned())
    });
    tags.collect()
}

/// In a folder of attached files, as this app and others export them: never
/// a note, nor a folder.
fn in_attachments(path: &str) -> bool {
    dirs_above(path).any(|dir| base_name(dir) == "attachments")
}

fn read(export: &mut Export, report: &mut Report) -> Model {
    let notes = paths(export, |path| {
        is_markdown(path) && !is_hidden(path) && !in_attachments(path)
    });
    // folders with nothing in them are only in the list of folders. One that
    // has files and no note is where pictures are kept
    let filled: HashSet<&str> = export
        .paths()
        .iter()
        .flat_map(|path| dirs_above(path))
        .collect();
    let empty = export
        .dirs()
        .iter()
        .filter(|dir| !filled.contains(dir.as_str()));
    let empty: Vec<String> = empty.map(|dir| format!("{dir}/")).collect();
    let skip = |dir: &str| is_hidden(dir) || in_attachments(&format!("{dir}/"));
    let family = Family {
        folders: folders_of(notes.iter().chain(&empty).map(String::as_str), skip),
        ..Family::new(notes.clone(), skip)
    };
    let model = read_family(export, family, report);
    let mut taken: HashSet<&str> = notes.iter().map(String::as_str).collect();
    for file in model.notes.iter().flat_map(|note| &note.files) {
        if let Content::Entry(entry) = &file.content {
            taken.insert(entry);
        }
    }
    for path in export.paths() {
        if !taken.contains(path.as_str()) && !is_hidden(path) {
            report.add(WarningKind::FileLeftOut, path);
        }
    }
    model
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_tags_are_no_headings_code_numbers_or_addresses() {
        let text = "# Heading\nsome #idea and #a/b, (#paren)\n`#code` see #123 and \
            https://x.org/#frag\n```\n#nope\n```";
        assert_eq!(inline_tags(text), ["idea", "a/b", "paren"]);
    }
}
