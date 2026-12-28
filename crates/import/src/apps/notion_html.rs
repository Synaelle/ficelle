// SPDX-License-Identifier: AGPL-3.0-or-later

//! Notion's export as HTML: the same pages, folders and ids as in Markdown
//! ([`super::notion`]), with the properties of a page in a table over it.

use super::html::{Own, Pages, is_page, read_pages};
use super::markdown::keys;
use super::notion::{date, folder_of_page, folders, id};
use crate::dom::{self, Element, Task};
use crate::export::Export;
use crate::model::{Model, Report};
use crate::text::{one_line, trim};

/// The pages of the export.
pub(super) fn notes(export: &Export) -> impl Iterator<Item = &String> {
    let paths = export.paths().iter();
    paths.filter(|path| is_page(path) && id(path).is_some())
}

pub(super) fn read(export: &mut Export, report: &mut Report) -> Model {
    let notes: Vec<String> = notes(export).cloned().collect();
    let folders = folders(&notes);
    let kept = keys(&folders);
    let pages = Pages {
        notes,
        folders,
        key_of: |path| id(path).unwrap_or_else(|| path.to_owned()),
        folder_of: &|path| folder_of_page(path, &kept),
        prepare: own,
    };
    read_pages(export, pages, report)
}

fn own(mut page: Element) -> Own {
    let title = page.find(|e| e.has_class("page-title"));
    let title = title.map(|title| trim(&title.text()).to_owned());
    let table = page.find(|e| e.name == "table" && e.has_class("properties"));
    let rows = table.map(|table| table.all(&|e| e.name == "tr"));
    let mut own = Own {
        title,
        ..Own::default()
    };
    let mut lines = Vec::new();
    for row in rows.unwrap_or_default() {
        let Some((name, value)) = property(row) else {
            continue;
        };
        match name.to_lowercase().as_str() {
            "created" | "created time" => own.created = date(&value),
            "last edited time" | "updated" => own.updated = date(&value),
            "tag" | "tags" => own.tags = value.split(',').map(str::to_owned).collect(),
            _ => {}
        }
        lines.push(Element::saying("li", &format!("{name}: {value}")).into());
    }
    let body = page.take(|e| e.has_class("page-body"));
    let body = body.or_else(|| page.take(|e| e.name == "article"));
    own.body = match body {
        Some(mut body) => {
            tasks(&mut body);
            if !lines.is_empty() {
                body.children.insert(0, Element::new("ul", lines).into());
            }
            body
        }
        None => page,
    };
    own
}

/// The name and the value of a property, `None` when it has none.
fn property(row: &Element) -> Option<(String, String)> {
    let name = trim(&row.find(|e| e.name == "th")?.text()).to_owned();
    let cell = row.find(|e| e.name == "td")?;
    let chosen = cell.all(&|e| e.has_class("selected-value"));
    let value = if chosen.is_empty() {
        // dates are written `@March 3, 2024`
        let text = one_line(&cell.text());
        text.strip_prefix('@').unwrap_or(&text).to_owned()
    } else {
        let names = chosen.iter().map(|chosen| trim(&chosen.text()).to_owned());
        names.collect::<Vec<_>>().join(", ")
    };
    (!name.is_empty() && !value.is_empty()).then_some((name, value))
}

/// Notion's to-do lists as task lists.
fn tasks(body: &mut Element) {
    body.replace(&mut |list| {
        if list.name != "ul" || !list.has_class("to-do-list") {
            return None;
        }
        let items = std::mem::take(&mut list.children).into_iter();
        let items = items.filter_map(|node| match node {
            dom::Node::Element(mut item) => {
                let done = item.find(|e| e.has_class("checkbox-on")).is_some();
                item.take(|e| e.has_class("checkbox"));
                Some(Task {
                    done,
                    content: item.children,
                })
            }
            dom::Node::Text(_) => None,
        });
        Some(vec![dom::task_list(items).into()])
    });
}
