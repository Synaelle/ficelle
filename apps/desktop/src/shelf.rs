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
use gpui_kit::{App, AsyncWindowContext, Entity, RenderImage, Task, Window};
use image::imageops::FilterType;
use image::{
    AnimationDecoder, DynamicImage, Frame, ImageDecoder, ImageFormat, ImageReader, RgbaImage,
    codecs::gif::GifDecoder, metadata::Orientation,
};

use crate::files::decoded;
use crate::workspace::{PICTURE_MAX, PREFIX, Workspace};

/// The widest a picture is kept, in pixels: more than a note is wide on a
/// large screen. A photo as it was taken needs fifty megabytes to be drawn.
const WIDEST: u32 = 2400;

enum Slot {
    /// Dropped, it stops.
    Loading(Task<()>),
    Shown(Arc<RenderImage>),
    /// The small preview of one that is not on this device, and what brings
    /// the picture itself, `None` once that failed.
    Small(Arc<RenderImage>, Option<Task<()>>),
    /// Not a picture that can be shown, or not on this device.
    Missing,
}

impl Slot {
    fn image(self) -> Option<Arc<RenderImage>> {
        match self {
            Self::Shown(image) | Self::Small(image, _) => Some(image),
            Self::Loading(_) | Self::Missing => None,
        }
    }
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

/// The widest one that moves is kept, and the most all its pictures may take
/// of the memory: a longer one stands still.
const WIDEST_MOVING: u32 = 1000;
const MOST_MOVING: usize = 128 << 20;

/// The order the screen has the colours in.
fn for_screen(pixels: &mut RgbaImage) {
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
}

/// The pictures of a GIF that moves. `None` for one that does not, or that is
/// too long.
fn moving(bytes: &[u8]) -> Option<RenderImage> {
    let decoder = GifDecoder::new(Cursor::new(bytes)).ok()?;
    let mut frames = Vec::new();
    let mut taken = 0;
    for frame in decoder.into_frames() {
        // what comes after a broken one is lost, not the whole
        let Ok(frame) = frame else { break };
        let delay = frame.delay();
        let mut pixels = frame.into_buffer();
        if pixels.width() > WIDEST_MOVING {
            let whole = DynamicImage::from(pixels);
            pixels = whole
                .resize(WIDEST_MOVING, u32::MAX, FilterType::Triangle)
                .into_rgba8();
        }
        taken += pixels.len();
        if taken > MOST_MOVING {
            return None;
        }
        for_screen(&mut pixels);
        frames.push(Frame::from_parts(pixels, 0, 0, delay));
    }
    (frames.len() > 1).then(|| RenderImage::new(frames))
}

/// Reads a picture the way it was taken, small enough for the screen.
fn read(bytes: Vec<u8>) -> image::ImageResult<RenderImage> {
    let gif = image::guess_format(&bytes).is_ok_and(|format| format == ImageFormat::Gif);
    if let Some(moving) = gif.then(|| moving(&bytes)).flatten() {
        return Ok(moving);
    }
    let reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut decoder = reader.into_decoder()?;
    let turned = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut picture = DynamicImage::from_decoder(decoder)?;
    picture.apply_orientation(turned);
    if picture.width() > WIDEST {
        picture = picture.resize(WIDEST, u32::MAX, FilterType::Triangle);
    }
    let mut pixels = picture.into_rgba8();
    for_screen(&mut pixels);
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
                matches!(slot, Slot::Missing | Slot::Small(_, None))
                    || !files.values().any(|file| file.sha256 == *sha)
            })
            .collect();
        kept.files = files;
        drop(kept);
        for image in gone.into_iter().filter_map(|(_, slot)| slot.image()) {
            cx.drop_image(image, Some(window));
        }
    }

    /// The file an address of the text leads to.
    pub fn file(&self, url: &str) -> Option<Attachment> {
        let name = decoded(url.strip_prefix(PREFIX)?);
        self.kept.borrow().files.get(&name).cloned()
    }

    /// Reads the picture `file`. One that is not on this device is brought,
    /// its preview shown meanwhile when that one is here.
    fn load(&self, file: &Attachment, window: &mut Window, cx: &mut App) -> Slot {
        let (kept, sha) = (self.kept.clone(), file.sha256.clone());
        let small = file.thumb_sha256.clone();
        let wanted = u64::try_from(file.size).is_ok_and(|size| size <= PICTURE_MAX);
        let workspace = self.workspace.clone();
        Slot::Loading(window.spawn(cx, async move |cx| {
            let mut image = shown(&workspace, &sha, cx).await;
            if image.is_none() && wanted {
                let here = workspace.update(cx, |workspace, cx| workspace.is_here(&sha, cx));
                if !here.await {
                    if let Some(small) = small
                        && let Some(image) = shown(&workspace, &small, cx).await
                    {
                        if let Some(slot) = kept.borrow_mut().pictures.get_mut(&sha)
                            && let Slot::Loading(task) = std::mem::replace(slot, Slot::Missing)
                        {
                            *slot = Slot::Small(image, Some(task));
                        }
                        let _ = cx.update(|window, _| window.refresh());
                    }
                    let brought = workspace.update(cx, |workspace, cx| workspace.bring(&sha, cx));
                    // a picture that does not come says so by not being there
                    if brought.await.is_ok() {
                        image = shown(&workspace, &sha, cx).await;
                    }
                }
            }
            let gone = if let Some(slot) = kept.borrow_mut().pictures.get_mut(&sha) {
                let before = std::mem::replace(slot, Slot::Missing);
                match (image, before) {
                    (Some(image), before) => {
                        *slot = Slot::Shown(image);
                        before.image()
                    }
                    (None, Slot::Small(image, _)) => {
                        *slot = Slot::Small(image, None);
                        None
                    }
                    (None, _) => None,
                }
            } else {
                None
            };
            let _ = cx.update(|window, cx| {
                if let Some(gone) = gone {
                    cx.drop_image(gone, Some(window));
                }
                window.refresh();
            });
        }))
    }
}

/// A picture that is on this device, as it is drawn.
async fn shown(
    workspace: &Entity<Workspace>,
    sha: &str,
    cx: &mut AsyncWindowContext,
) -> Option<Arc<RenderImage>> {
    let bytes = workspace.update(cx, |workspace, cx| workspace.picture(sha, cx));
    let bytes = bytes.await.ok()?;
    let read = cx.background_executor().spawn(async move { read(bytes) });
    read.await.ok().map(Arc::new)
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
            let slot = self.load(&file, window, cx);
            self.kept
                .borrow_mut()
                .pictures
                .insert(file.sha256.clone(), slot);
        }
        match self.kept.borrow().pictures.get(&file.sha256) {
            Some(Slot::Shown(image) | Slot::Small(image, _)) => Picture::Shown(image.clone()),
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

    #[test]
    fn a_gif_has_its_pictures_and_their_times() {
        let mut bytes = Vec::new();
        let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
        let frame = |red| {
            let pixels = RgbaImage::from_pixel(4, 2, image::Rgba([red, 0, 0, 255]));
            Frame::from_parts(pixels, 0, 0, image::Delay::from_numer_denom_ms(200, 1))
        };
        encoder.encode_frames([frame(0), frame(255)]).unwrap();
        drop(encoder);
        let shown = read(bytes).unwrap();
        assert_eq!(shown.frame_count(), 2);
        assert_eq!(shown.delay(1).numer_denom_ms(), (200, 1));
        // blue first, as the screen has them
        assert_eq!(shown.as_bytes(1).unwrap()[..4], [0, 0, 255, 255]);
    }
}
