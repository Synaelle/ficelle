// SPDX-License-Identifier: AGPL-3.0-or-later

//! HTML pages (Zoho Notebook, Nimbus, Trilium, saved pages), and what
//! Notion's HTML export shares with them. Links between pages become links
//! between notes, and the pictures and files beside a page or in it become
//! files of the note.

use std::collections::HashSet;

use super::markdown::{FolderOf, folder_of, folders_of, keys};
use super::notion::without_id;
use super::{Importer, has, paths};
use crate::dom::{self, Element, Node, data_url};
use crate::export::{Export, extension, is_hidden, resolve, stem};
use crate::links::NoteFiles;
use crate::model::{Folder, Model, Note, Report, WarningKind, file_ref, note_ref};
use crate::text::trim;

pub(super) const IMPORTER: Importer = Importer {
    id: "html",
    app: "HTML",
    folder: true,
    file: true,
    endings: &["zip", "html", "htm"],
    path_keys: true,
    from_html: true,
    empty_folders: false,
    sure: |export| {
        if has(export, |path| is_page(path) && !is_hidden(path)) {
            0.25
        } else {
            0.0
        }
    },
    read: |export, report| {
        let notes = paths(export, |path| is_page(path) && !is_hidden(path));
        let folders = folders_of(notes.iter().map(String::as_str), is_hidden);
        let kept = keys(&folders);
        let pages = Pages {
            notes,
            folders,
            key_of: str::to_owned,
            folder_of: &|path| folder_of(path, &kept),
            prepare: |body| Own {
                body,
                ..Own::default()
            },
        };
        read_pages(export, pages, report)
    },
};

pub(super) fn is_page(path: &str) -> bool {
    matches!(extension(path).as_str(), "html" | "htm")
}

/// What an app's own parts of a page say, taken out of it.
#[derive(Default)]
pub(super) struct Own {
    /// The element that holds the note.
    pub body: Element,
    pub title: Option<String>,
    pub tags: Vec<String>,
    pub created: Option<i64>,
    pub updated: Option<i64>,
}

/// How an app keeps its pages.
pub(super) struct Pages<'a> {
    pub notes: Vec<String>,
    pub folders: Vec<Folder>,
    /// The key of the note a page is.
    pub key_of: fn(&str) -> String,
    pub folder_of: &'a FolderOf<'a>,
    /// Reads what is the app's own, given all that the page shows.
    pub prepare: fn(Element) -> Own,
}

/// Reads the pages of an export as notes.
pub(super) fn read_pages(export: &mut Export, pages: Pages, report: &mut Report) -> Model {
    let entries: HashSet<String> = export.paths().iter().cloned().collect();
    let own: HashSet<&str> = pages.notes.iter().map(String::as_str).collect();
    let total = pages.notes.len();
    let mut notes = Vec::with_capacity(total);
    for (done, path) in pages.notes.iter().enumerate() {
        report.progress(done, total);
        let Ok(text) = export.text(path, Some(report)) else {
            report.add(WarningKind::Unreadable, path);
            continue;
        };
        let page = dom::page(&text);
        let own_parts = (pages.prepare)(page.body);
        let mut body = own_parts.body;
        let title = own_parts.title.unwrap_or(page.title);
        let title = title_of(trim(&title), &mut body, path);
        let mut links = Links {
            from: path,
            title: &title,
            key_of: &|path| own.contains(path).then(|| (pages.key_of)(path)),
            entries: &entries,
            files: NoteFiles::default(),
            report,
        };
        links.rewrite(&mut body);
        let files = links.files.files;
        let of_file = export.modified(path);
        let (created, updated) = (own_parts.created, own_parts.updated);
        notes.push(Note {
            key: (pages.key_of)(path),
            folder: (pages.folder_of)(path),
            body: dom::markdown(body, &title, report),
            title,
            tags: own_parts.tags,
            created: created.or(updated).or(of_file),
            updated: updated.or(of_file).or(created),
            files,
            ..Note::default()
        });
    }
    report.progress(total, total);
    Model {
        folders: pages.folders,
        notes,
    }
}

/// The title of a page: `said`, its first heading or the name of its file.
/// A heading that says it at the start is taken out, or it would be twice.
fn title_of(said: &str, body: &mut Element, path: &str) -> String {
    let is_heading = |element: &Element| element.name == "h1";
    let heading = body.find(is_heading).map(Element::text);
    let heading = heading.as_deref().map(trim);
    let title = if said.is_empty() {
        heading.unwrap_or_default().to_owned()
    } else {
        said.to_owned()
    };
    if heading == Some(&title) && body.elements().next().is_some_and(is_heading) {
        body.take(is_heading);
    }
    if title.is_empty() {
        without_id(stem(path)).to_owned()
    } else {
        title
    }
}

/// The ending of a picture written in a page.
fn ending(mime: &str) -> &'static str {
    match mime {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/svg+xml" => "svg",
        _ => "bin",
    }
}

/// Makes the links of a page lead to notes and files.
struct Links<'a, 'r> {
    from: &'a str,
    title: &'a str,
    /// The key of the note an entry is, `None` when it is none.
    key_of: &'a dyn Fn(&str) -> Option<String>,
    entries: &'a HashSet<String>,
    files: NoteFiles,
    report: &'a mut Report<'r>,
}

impl Links<'_, '_> {
    fn rewrite(&mut self, root: &mut Element) {
        root.replace(&mut |element| self.link(element));
        root.replace(&mut |element| self.picture(element));
        root.replace(&mut |element| self.media(element));
        root.replace(&mut unfolded);
        root.replace(&mut on_its_own_line);
    }

    fn link(&mut self, element: &mut Element) -> Option<Vec<Node>> {
        if element.name != "a" {
            return None;
        }
        let path = resolve(self.from, element.get("href")?)?;
        if let Some(key) = (self.key_of)(&path) {
            let name = without_id(stem(&path));
            let text = element.text();
            let label = trim(&text);
            let label = if label == name { "" } else { label };
            return Some(vec![dom::note_link(&note_ref(&key, name), label).into()]);
        }
        if self.entries.contains(&path) {
            element.set("href", &file_ref(&self.files.add(&path)));
            return None;
        }
        // a link to nothing in the export is kept as its words
        let kind = if is_page(&path) {
            WarningKind::LinkMissing
        } else {
            WarningKind::FileMissing
        };
        self.report.of(self.title, kind, path);
        Some(std::mem::take(&mut element.children))
    }

    fn picture(&mut self, element: &mut Element) -> Option<Vec<Node>> {
        if element.name != "img" {
            return None;
        }
        let source = element.get("src")?;
        let path = match data_url(source) {
            Some((mime, Some(bytes))) => {
                let name = format!("image.{}", ending(&mime));
                let name = self.files.add_bytes(&name, &mime, bytes);
                element.set("src", &file_ref(&name));
                return None;
            }
            Some((mime, None)) => {
                self.report.of(self.title, WarningKind::Unreadable, mime);
                return Some(Vec::new());
            }
            None => resolve(self.from, source)?,
        };
        if self.entries.contains(&path) {
            element.set("src", &file_ref(&self.files.add(&path)));
            return None;
        }
        self.report.of(self.title, WarningKind::FileMissing, path);
        Some(Vec::new())
    }

    /// Films and sounds do not play in a note: a link to their file.
    fn media(&mut self, element: &mut Element) -> Option<Vec<Node>> {
        if !element.is(&["video", "audio", "embed", "object"]) {
            return None;
        }
        let source = element
            .find(|e| e.name == "source")
            .and_then(|e| e.get("src"));
        let source = element.get("src").or(element.get("data")).or(source)?;
        let path = resolve(self.from, source).filter(|path| self.entries.contains(path))?;
        let name = self.files.add(&path);
        let link = Element::saying("a", &name).with("href", &file_ref(&name));
        Some(vec![Element::new("p", vec![link.into()]).into()])
    }
}

/// A folded section as a bold line and what is in it.
fn unfolded(element: &mut Element) -> Option<Vec<Node>> {
    if element.name != "details" {
        return None;
    }
    let summary = element.take(|e| e.name == "summary").unwrap_or_default();
    let line = Element::saying("strong", &summary.text());
    let mut nodes = vec![Element::new("p", vec![line.into()]).into()];
    nodes.append(&mut element.children);
    Some(nodes)
}

/// A figure on a line of its own, and its caption under it.
fn on_its_own_line(element: &mut Element) -> Option<Vec<Node>> {
    if element.name != "figure" {
        return None;
    }
    let caption = element.path_to(&|e| e.name == "figcaption");
    if let Some(caption) = caption.and_then(|path| element.at(&path)) {
        let words = std::mem::take(&mut caption.children);
        *caption = Element::new("p", words);
    }
    let children = std::mem::take(&mut element.children);
    let figure = Element::new("p", children);
    let blocks = |e: &Element| e.is(&["p", "div", "ul", "ol", "table"]);
    Some(if figure.find(blocks).is_some() {
        figure.children
    } else {
        vec![figure.into()]
    })
}
