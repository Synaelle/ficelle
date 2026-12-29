// SPDX-License-Identifier: AGPL-3.0-or-later

//! The system's clipboard with what GPUI leaves out: text with its looks,
//! from and for the other apps.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use app_editor::Editor;
use gpui_kit::{App, ClipboardEntry, ClipboardItem, Entity, Global, Image, ImageFormat};

use crate::files::decoded;
use crate::workspace::Source;

/// The longest a paste waits for the app it was copied in. Past it the text
/// is pasted without its looks.
const PATIENCE: Duration = Duration::from_millis(400);

/// What was copied in this app last, as Markdown: pasted in a note it is the
/// same again.
struct Copied {
    text: String,
    markdown: String,
}

#[derive(Default)]
struct Held {
    last: Option<Copied>,
    /// On Linux what was copied is there as long as this is.
    system: Option<arboard::Clipboard>,
}

#[derive(Default)]
struct Shared(Rc<RefCell<Held>>);

impl Global for Shared {}

/// What copies from a note go through.
struct Copies(Rc<RefCell<Held>>);

/// What a copy in this app leaves for the editor.
pub fn copies(cx: &mut App) -> Rc<dyn app_editor::Clipboard> {
    Rc::new(Copies(cx.default_global::<Shared>().0.clone()))
}

impl app_editor::Clipboard for Copies {
    fn write(&self, text: &str, html: &str, markdown: &str, cx: &mut App) {
        let mut held = self.0.borrow_mut();
        held.last = Some(Copied {
            text: lines(text),
            markdown: markdown.to_owned(),
        });
        if held.system.is_none() {
            held.system = arboard::Clipboard::new().ok();
        }
        let written = held
            .system
            .as_mut()
            .is_some_and(|system| system.set().html(html, Some(text)).is_ok());
        if !written {
            cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
        }
    }
}

/// The text with the line ends notes have.
fn lines(text: &str) -> String {
    text.replace("\r\n", "\n")
}

/// The pictures that a file manager copied as addresses, on Linux.
fn pictures_named(text: &str) -> Vec<PathBuf> {
    const PICTURES: [&str; 7] = ["png", "jpg", "jpeg", "gif", "webp", "avif", "bmp"];
    let mut found = Vec::new();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        let path = PathBuf::from(decoded(line.strip_prefix("file://").unwrap_or(line)));
        let end = path.extension().and_then(|end| end.to_str()).unwrap_or("");
        let picture = PICTURES.contains(&end.to_lowercase().as_str());
        if !picture || !path.is_absolute() || !path.is_file() {
            return Vec::new();
        }
        found.push(path);
    }
    found
}

fn source_of(image: &Image) -> Option<Source> {
    let (end, mime) = match image.format {
        ImageFormat::Png => ("png", "image/png"),
        ImageFormat::Jpeg => ("jpg", "image/jpeg"),
        ImageFormat::Webp => ("webp", "image/webp"),
        ImageFormat::Gif => ("gif", "image/gif"),
        ImageFormat::Svg => ("svg", "image/svg+xml"),
        ImageFormat::Bmp => return smaller(&image.bytes),
        ImageFormat::Tiff => ("tif", "image/tiff"),
        _ => return None,
    };
    Some(Source::Bytes {
        name: format!("image.{end}"),
        mime,
        bytes: image.bytes.clone(),
    })
}

/// A picture of the screen comes with no compression at all: it is kept as a
/// PNG, a tenth of the size.
fn smaller(bytes: &[u8]) -> Option<Source> {
    let picture = image::load_from_memory(bytes).ok()?;
    let mut png = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(Source::Bytes {
        name: "image.png".to_owned(),
        mime: "image/png",
        bytes: png.into_inner(),
    })
}

/// What a paste brings.
pub enum Pasted {
    /// Files and pictures, to attach.
    Sources(Vec<Source>),
    /// Copied in this app.
    Own(String),
    /// Text, which may have its looks too.
    Text(String),
    Nothing,
}

pub fn read(cx: &mut App) -> Pasted {
    let Some(item) = cx.read_from_clipboard() else {
        return Pasted::Nothing;
    };
    let text = item.text().map(|text| lines(&text));
    let held = cx.default_global::<Shared>().0.clone();
    let own = held.borrow().last.as_ref().and_then(|own| {
        // two pictures copied from a note say nothing, and are there still
        let same = text.as_ref() == Some(&own.text);
        (same && !own.markdown.is_empty()).then(|| own.markdown.clone())
    });
    let words = |entry: &ClipboardEntry| matches!(entry, ClipboardEntry::String(_));
    if let Some(own) = own.filter(|_| item.entries().iter().all(words)) {
        return Pasted::Own(own);
    }
    let text = text.unwrap_or_default();
    // Word puts a picture of the text beside it
    if text.trim().is_empty() {
        let mut sources = Vec::new();
        for entry in item.entries() {
            match entry {
                ClipboardEntry::ExternalPaths(paths) => {
                    sources.extend(paths.paths().iter().cloned().map(Source::Path));
                }
                ClipboardEntry::Image(image) => sources.extend(source_of(image)),
                ClipboardEntry::String(_) => {}
            }
        }
        return if sources.is_empty() {
            Pasted::Nothing
        } else {
            Pasted::Sources(sources)
        };
    }
    let named = pictures_named(&text);
    if named.is_empty() {
        Pasted::Text(text)
    } else {
        Pasted::Sources(named.into_iter().map(Source::Path).collect())
    }
}

/// Pastes `text` in the note, with its looks when the app it comes from gave
/// them. That app is asked from another thread: one that does not answer
/// holds nothing up for long.
pub fn paste_text(editor: &Entity<Editor>, text: &str, cx: &mut App) {
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let html = arboard::Clipboard::new().and_then(|mut system| system.get().html());
        // the paste may have gone on without it
        let _ = send.send(html.ok().filter(|html| !html.trim().is_empty()));
    });
    let html = receive.recv_timeout(PATIENCE).ok().flatten();
    editor.update(cx, |editor, cx| match html {
        Some(html) => editor.paste_html(&html, Some(text), cx),
        None => editor.paste(false, cx),
    });
}

/// Copies something other apps should not keep: Windows leaves it out of the
/// history of its clipboard, and sends it to no other computer.
pub fn copy_secret(secret: &str, cx: &mut App) {
    #[cfg(windows)]
    {
        use arboard::SetExtWindows;

        let alone = arboard::Clipboard::new()
            .and_then(|mut system| system.set().exclude_from_monitoring().text(secret));
        if alone.is_ok() {
            return;
        }
    }
    cx.write_to_clipboard(ClipboardItem::new_string(secret.to_owned()));
}

/// Takes a secret off the clipboard, unless something else was copied since.
pub fn forget_secret(secret: &str, cx: &mut App) {
    let now = cx.read_from_clipboard().and_then(|item| item.text());
    if now.as_deref() == Some(secret) {
        cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
    }
}

/// Copies a picture for other apps.
pub fn copy_picture(name: &str, bytes: Vec<u8>, cx: &mut App) -> bool {
    let end = name.rsplit('.').next().unwrap_or("").to_lowercase();
    let format = match end.as_str() {
        "png" => ImageFormat::Png,
        "jpg" | "jpeg" => ImageFormat::Jpeg,
        "webp" => ImageFormat::Webp,
        "gif" => ImageFormat::Gif,
        "bmp" => ImageFormat::Bmp,
        _ => return false,
    };
    let Ok(picture) = image::load_from_memory(&bytes) else {
        return false;
    };
    // every app reads a PNG
    let bytes = if format == ImageFormat::Png {
        bytes
    } else {
        let mut png = std::io::Cursor::new(Vec::new());
        if picture.write_to(&mut png, image::ImageFormat::Png).is_err() {
            return false;
        }
        png.into_inner()
    };
    let image = Image::from_bytes(ImageFormat::Png, bytes);
    cx.write_to_clipboard(ClipboardItem::new_image(&image));
    true
}
