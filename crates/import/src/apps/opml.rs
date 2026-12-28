// SPDX-License-Identifier: AGPL-3.0-or-later

//! Outlines in OPML, from Workflowy, Dynalist and others: a note for each
//! file, its outline as nested lists.

use roxmltree::Node as Xml;

use super::{Importer, has, paths};
use crate::dom::{self, Node};
use crate::export::{Export, extension, stem};
use crate::model::{Model, Note, Report, WarningKind};
use crate::text::trim;
use crate::xml;

pub(super) const IMPORTER: Importer = Importer {
    id: "opml",
    app: "Workflowy, Dynalist (OPML)",
    folder: true,
    file: true,
    endings: &["opml", "xml", "zip"],
    path_keys: true,
    from_html: false,
    empty_folders: false,
    sure: |export| if has(export, is_outline) { 0.9 } else { 0.0 },
    read,
};

fn is_outline(path: &str) -> bool {
    extension(path) == "opml"
}

fn read(export: &mut Export, report: &mut Report) -> Model {
    let mut notes = Vec::new();
    for path in paths(export, is_outline) {
        let text = export.text(&path, Some(report)).unwrap_or_default();
        let Some(document) = xml::parse(&text) else {
            report.add(WarningKind::Unreadable, path);
            continue;
        };
        let root = document.root();
        let head = xml::named(root, "head").next();
        let title = head.map_or_else(String::new, |head| xml::child_text(head, "title"));
        let mut lines = Vec::new();
        if let Some(body) = xml::named(root, "body").next() {
            list(body, 0, &mut lines);
        }
        let modified = export.modified(&path);
        notes.push(Note {
            title: if title.is_empty() {
                stem(&path).to_owned()
            } else {
                title
            },
            body: lines.join("\n"),
            created: modified,
            updated: modified,
            key: path,
            ..Note::default()
        });
    }
    Model {
        folders: Vec::new(),
        notes,
    }
}

/// The outlines right in a node as the items of a list, those done ticked.
fn list(node: Xml, depth: usize, lines: &mut Vec<String>) {
    let indent = "  ".repeat(depth);
    let outlines = node
        .children()
        .filter(|node| node.tag_name().name() == "outline");
    for outline in outlines {
        let done = outline.attribute("_complete") == Some("true");
        let text = marked(outline.attribute("text").unwrap_or_default());
        lines.push(format!(
            "{indent}- {}{text}",
            if done { "[x] " } else { "" }
        ));
        if let Some(more) = outline.attribute("_note").filter(|more| !more.is_empty()) {
            lines.extend(more.split('\n').map(|line| format!("{indent}  {line}")));
        }
        list(outline, depth + 1, lines);
    }
}

/// The text of an outline, HTML with bold and italic at most.
fn marked(html: &str) -> String {
    fn words(node: &Node) -> String {
        let element = match node {
            Node::Text(text) => return text.clone(),
            Node::Element(element) => element,
        };
        let inside: String = element.children.iter().map(words).collect();
        match element.name.as_str() {
            _ if trim(&inside).is_empty() => inside,
            "b" | "strong" => format!("**{inside}**"),
            "i" | "em" => format!("*{inside}*"),
            _ => inside,
        }
    }
    if !html.contains(['<', '&']) {
        return trim(html).to_owned();
    }
    trim(&words(&dom::body(html).into())).to_owned()
}
