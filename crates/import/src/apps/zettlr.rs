// SPDX-License-Identifier: AGPL-3.0-or-later

//! Zettlr's folders: a title and keywords at the top of a note, `#tags` in
//! the text, and notes linked by their id as often as by their name.

use super::markdown::{Family, Own, read_family};
use super::{Importer, has, paths};
use crate::dates::Moment;
use crate::export::{Export, base_name, is_hidden};
use crate::links::is_markdown;

pub(super) const IMPORTER: Importer = Importer {
    id: "zettlr",
    app: "Zettlr",
    folder: true,
    file: true,
    endings: &["zip"],
    path_keys: true,
    from_html: false,
    empty_folders: false,
    sure: |export| {
        if has(export, |path| base_name(path) == ".ztr-directory") {
            return 0.9;
        }
        let notes = notes(export);
        let named = notes.iter().filter(|path| id(path).is_some()).count();
        if !notes.is_empty() && named * 2 >= notes.len() {
            0.5
        } else {
            0.0
        }
    },
    read: |export, report| {
        let notes = notes(export);
        let ids = notes
            .iter()
            .filter_map(|path| Some((id(path)?.to_owned(), path.clone())));
        let family = Family {
            inline_tags: true,
            aliases: ids.collect(),
            prepare: &|_, path, _| Own {
                created: id(path).and_then(made),
                ..Own::default()
            },
            ..Family::new(notes, is_hidden)
        };
        read_family(export, family, report)
    },
};

fn notes(export: &Export) -> Vec<String> {
    paths(export, |path| is_markdown(path) && !is_hidden(path))
}

/// The id a file name starts with: when the note was made, to the second.
fn id(path: &str) -> Option<&str> {
    let name = base_name(path);
    let digits = name.bytes().take_while(u8::is_ascii_digit).count();
    (digits == 14).then(|| &name[..digits])
}

fn made(id: &str) -> Option<i64> {
    let ends = [0, 4, 6, 8, 10, 12, 14];
    let numbers = ends
        .windows(2)
        .filter_map(|part| id[part[0]..part[1]].parse().ok());
    Moment::of(&numbers.collect::<Vec<_>>()).local()
}
