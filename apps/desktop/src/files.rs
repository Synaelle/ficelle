// SPDX-License-Identifier: AGPL-3.0-or-later

//! What is around a note opened as a file: the pictures and the other notes
//! of its folder.

use std::path::{Component, Path, PathBuf};

use app_editor::{Document, Kind, Notes, Picture, Pictures, Suggestion};
use gpui_kit::{App, ImgResourceLoader, Resource, Window};

/// The folder of a note.
pub struct Folder(pub PathBuf);

/// `%20` and the like as the letters they are.
pub fn decoded(address: &str) -> String {
    let mut out = Vec::with_capacity(address.len());
    let mut bytes = address.bytes();
    while let Some(byte) = bytes.next() {
        let mut ahead = bytes.clone();
        let pair = (byte == b'%').then(|| (ahead.next(), ahead.next()));
        let code = match pair {
            Some((Some(a), Some(b))) => char::from(a)
                .to_digit(16)
                .zip(char::from(b).to_digit(16))
                .and_then(|(a, b)| u8::try_from(a * 16 + b).ok()),
            _ => None,
        };
        if code.is_some() {
            bytes = ahead;
        }
        out.push(code.unwrap_or(byte));
    }
    String::from_utf8(out).unwrap_or_else(|_| address.to_owned())
}

/// Whether `path` stays in the folder it is joined to. What a note says could
/// lead anywhere else, to another computer too.
pub fn stays_inside(path: &Path) -> bool {
    path.components()
        .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
}

impl Pictures for Folder {
    fn picture(&self, url: &str, window: &mut Window, cx: &mut App) -> Picture {
        if url.contains("://") {
            return Picture::Web;
        }
        let url = decoded(url);
        let path = self.0.join(&url);
        if !stays_inside(Path::new(&url)) || !path.is_file() {
            return Picture::Missing;
        }
        let file = Resource::Path(Path::new(&path).into());
        match window.use_asset::<ImgResourceLoader>(&file, cx) {
            Some(Ok(image)) => Picture::Shown(image),
            Some(Err(_)) => Picture::Missing,
            None => Picture::Loading,
        }
    }
}

impl Notes for Folder {
    fn matching(&self, typed: &str, _: &mut App) -> Vec<Suggestion> {
        let (title, heading) = match typed.split_once('#') {
            Some((title, heading)) => (title, Some(heading.trim().to_lowercase())),
            None => (typed, None),
        };
        let wanted = title.trim().to_lowercase();
        let mut found: Vec<_> = std::fs::read_dir(&self.0)
            .into_iter()
            .flatten()
            .filter_map(|entry| {
                let path = entry.ok()?.path();
                let markdown = path.extension().is_some_and(|end| end == "md");
                markdown.then(|| path.file_stem()?.to_str().map(str::to_owned))?
            })
            .filter(|title| title.to_lowercase().contains(&wanted))
            .collect();
        found.sort_by_key(|title| (!title.to_lowercase().starts_with(&wanted), title.clone()));
        let Some(heading) = heading else {
            found.truncate(8);
            let alone = |title| Suggestion {
                title,
                heading: String::new(),
            };
            return found.into_iter().map(alone).collect();
        };
        let Some(title) = found.into_iter().find(|own| own.to_lowercase() == wanted) else {
            return Vec::new();
        };
        let note = std::fs::read_to_string(self.0.join(format!("{title}.md"))).unwrap_or_default();
        Document::new(note)
            .rows()
            .filter(|row| matches!(row.kind, Kind::Heading(_)))
            .map(|row| row.rich.said())
            .filter(|own| own.to_lowercase().contains(&heading))
            .map(|heading| Suggestion {
                title: title.clone(),
                heading,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_stay_in_the_folder() {
        for path in ["photo.png", "attachments/a b.png", "./a.png", "One. Two"] {
            assert!(stays_inside(Path::new(path)), "{path}");
        }
        for path in [
            "../a.png",
            "a/../../b.png",
            "/a.png",
            "//server/share/a.png",
        ] {
            assert!(!stays_inside(Path::new(path)), "{path}");
        }
        if cfg!(windows) {
            for path in ["C:/a.png", "C:a.png", "\\\\server\\share\\a.png"] {
                assert!(!stays_inside(Path::new(path)), "{path}");
            }
        }
    }
}
