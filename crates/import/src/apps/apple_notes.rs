// SPDX-License-Identifier: AGPL-3.0-or-later

//! Apple Notes: the Markdown that macOS and iOS 26 export, a file for each
//! note with its pictures in `Attachments`, or the copy of iCloud's data from
//! Apple's privacy page, a text file for each. Neither has dates or tags.

use super::markdown::{Family, Own, read_family};
use super::{Importer, has, paths};
use crate::export::{base_name, dirs_above, extension, is_hidden, stem};
use crate::links::is_markdown;
use crate::text::trim;

pub(super) const IMPORTER: Importer = Importer {
    id: "apple-notes",
    app: "Apple Notes",
    folder: true,
    file: true,
    endings: &["zip"],
    path_keys: true,
    from_html: false,
    empty_folders: false,
    sure: |export| {
        if has(export, |path| is_in(path, "iCloud Notes")) {
            0.8
        } else if has(export, |path| is_in(path, "Attachments")) && has(export, is_markdown) {
            0.4
        } else {
            0.0
        }
    },
    read: |export, report| {
        let notes = paths(export, |path| {
            let text = extension(path) == "txt" && !is_in(path, "Attachments");
            (is_markdown(path) || text) && !is_hidden(path)
        });
        let skip = |dir: &str| is_hidden(dir) || base_name(dir) == "Attachments";
        let family = Family {
            prepare: &|text, path, _| own(text, path),
            ..Family::new(notes, skip)
        };
        read_family(export, family, report)
    },
};

fn is_in(path: &str, folder: &str) -> bool {
    dirs_above(path).any(|dir| base_name(dir) == folder)
}

/// The text files of iCloud start with the title, which is the file's name.
fn own(text: &str, path: &str) -> Own {
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    let title = stem(path);
    if extension(path) != "txt" || trim(first) != title {
        return Own::default();
    }
    Own {
        text: Some(rest.trim_start_matches('\n').to_owned()),
        title: Some(title.to_owned()),
        ..Own::default()
    }
}
