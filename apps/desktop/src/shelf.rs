// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the editor finds around the open note: its pictures, and the notes a
//! link can lead to.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Cursor;
use std::rc::Rc;
use std::sync::Arc;

use app_core::model::Attachment;
use app_editor::{Notes, Picture, Pictures, Suggestion};
use gpui_kit::{App, Entity, RenderImage, Task, Window};
use image::imageops::FilterType;
use image::{DynamicImage, Frame, ImageDecoder, ImageReader, metadata::Orientation};

use crate::files::decoded;
use crate::workspace::{PREFIX, Workspace};

/// The widest a picture is kept, in pixels: more than a note is wide on a
/// large screen. A photo as it was taken needs fifty megabytes to be drawn.
const WIDEST: u32 = 2400;

enum Slot {
    Loading(#[expect(dead_code, reason = "dropped, it stops")] Task<()>),
    Shown(Arc<RenderImage>),
    /// Not a picture that can be shown, or not on this device.
    Missing,
}

#[derive(Default)]
struct Kept {
    /// The files of the note, by name.
    files: HashMap<String, Attachment>,
    /// The pictures, by what they hold.
    pictures: HashMap<String, Slot>,
}

pub struct Shelf {
    workspace: Entity<Workspace>,
    kept: Rc<RefCell<Kept>>,
}

/// Reads a picture the way it was taken, small enough for the screen.
fn read(bytes: Vec<u8>) -> image::ImageResult<RenderImage> {
    let mut decoder = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()?
        .into_decoder()?;
    let turned = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut picture = DynamicImage::from_decoder(decoder)?;
    picture.apply_orientation(turned);
    if picture.width() > WIDEST {
        picture = picture.resize(WIDEST, u32::MAX, FilterType::Triangle);
    }
    let mut pixels = picture.into_rgba8();
    // the order the screen has them in
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Ok(RenderImage::new(vec![Frame::new(pixels)]))
}

impl Shelf {
    pub fn new(workspace: Entity<Workspace>) -> Self {
        Self {
            workspace,
            kept: Rc::default(),
        }
    }

    /// The files of the note that is open now. The pictures it no longer has
    /// are let go.
    pub fn hold(&self, files: impl Iterator<Item = Attachment>, window: &mut Window, cx: &mut App) {
        let files: HashMap<_, _> = files.map(|file| (file.file_name.clone(), file)).collect();
        let mut kept = self.kept.borrow_mut();
        let gone: Vec<_> = kept
            .pictures
            .extract_if(|sha, slot| {
                // one that was not here yet may have come
                matches!(slot, Slot::Missing) || !files.values().any(|file| file.sha256 == *sha)
            })
            .collect();
        kept.files = files;
        drop(kept);
        for (_, slot) in gone {
            if let Slot::Shown(image) = slot {
                cx.drop_image(image, Some(window));
            }
        }
    }

    /// The file an address of the text leads to.
    pub fn file(&self, url: &str) -> Option<Attachment> {
        let name = decoded(url.strip_prefix(PREFIX)?);
        self.kept.borrow().files.get(&name).cloned()
    }

    fn load(&self, sha: &str, window: &mut Window, cx: &mut App) -> Slot {
        let bytes = self
            .workspace
            .update(cx, |workspace, cx| workspace.picture(sha, cx));
        let (kept, sha) = (self.kept.clone(), sha.to_owned());
        Slot::Loading(window.spawn(cx, async move |cx| {
            let read = match bytes.await {
                Ok(bytes) => {
                    cx.background_executor()
                        .spawn(async move { read(bytes) })
                        .await
                }
                Err(err) => Err(image::ImageError::IoError(std::io::Error::other(
                    err.detail,
                ))),
            };
            let slot = match read {
                Ok(image) => Slot::Shown(Arc::new(image)),
                Err(_) => Slot::Missing,
            };
            if let Some(own) = kept.borrow_mut().pictures.get_mut(&sha) {
                *own = slot;
            }
            let _ = cx.update(|window, _| window.refresh());
        }))
    }
}

impl Pictures for Shelf {
    fn picture(&self, url: &str, window: &mut Window, cx: &mut App) -> Picture {
        if url.contains("://") {
            return Picture::Web;
        }
        let Some(file) = self.file(url) else {
            return Picture::Missing;
        };
        if !self.kept.borrow().pictures.contains_key(&file.sha256) {
            let slot = self.load(&file.sha256, window, cx);
            self.kept
                .borrow_mut()
                .pictures
                .insert(file.sha256.clone(), slot);
        }
        match self.kept.borrow().pictures.get(&file.sha256) {
            Some(Slot::Shown(image)) => Picture::Shown(image.clone()),
            Some(Slot::Loading(_)) => Picture::Loading,
            _ => Picture::Missing,
        }
    }
}

impl Notes for Shelf {
    fn matching(&self, typed: &str, cx: &mut App) -> Vec<Suggestion> {
        self.workspace.read(cx).suggest(typed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_picture_is_made_to_fit_the_screen() {
        let mut bytes = Cursor::new(Vec::new());
        DynamicImage::new_rgb8(3000, 1500)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        let shown = read(bytes.into_inner()).unwrap();
        let size = shown.size(0);
        assert_eq!(
            (i32::from(size.width), i32::from(size.height)),
            (2400, 1200)
        );
        assert!(read(b"not a picture".to_vec()).is_err());
    }
}
