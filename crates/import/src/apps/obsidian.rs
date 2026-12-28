// SPDX-License-Identifier: AGPL-3.0-or-later

//! Obsidian, from the folder of the vault. Properties at the top of a note,
//! `#tags` in the text, links found by the shortest path and attached files
//! wherever the vault keeps them. Its trash and settings are left out.

use super::markdown::{Family, read_family};
use super::{Importer, has, paths};
use crate::export::is_hidden;
use crate::links::is_markdown;

pub(super) const IMPORTER: Importer = Importer {
    id: "obsidian",
    app: "Obsidian",
    folder: true,
    file: true,
    endings: &["zip"],
    path_keys: true,
    from_html: false,
    empty_folders: false,
    sure: |export| {
        let own = |path: &str| path.starts_with(".obsidian/") || path.contains("/.obsidian/");
        if has(export, own) { 0.95 } else { 0.0 }
    },
    read: |export, report| {
        let notes = paths(export, |path| is_markdown(path) && !is_hidden(path));
        let family = Family {
            inline_tags: true,
            file_titles: true,
            ..Family::new(notes, is_hidden)
        };
        read_family(export, family, report)
    },
};
