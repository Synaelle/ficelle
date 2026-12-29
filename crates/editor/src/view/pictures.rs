// SPDX-License-Identifier: AGPL-3.0-or-later

//! Pictures in the text: how large each is shown, and what stands in for one
//! that is not there.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    App, BorderStyle, Bounds, Corners, Edges, EntityId, ImageId, Pixels, RenderImage, SharedString,
    Size, Task, TextRun, Window, font, point, px, quad, size,
};

use super::Look;
use crate::rich::{Image, Wrap};

/// A picture as it can be shown now.
#[derive(Clone)]
pub enum Picture {
    /// It is there.
    Shown(Arc<RenderImage>),
    /// It is being read or fetched.
    Loading,
    /// There is no such file, or none that can be shown.
    Missing,
    /// It is on the web, and stays there: the site would learn when the note
    /// is opened.
    Web,
}

/// Where the editor gets its pictures from.
pub trait Pictures {
    /// The picture at `url`, the address as the note has it. Asked for again
    /// at each frame; when one has come in, the editor has to be drawn again.
    fn picture(&self, url: &str, window: &mut Window, cx: &mut App) -> Picture;
}

/// How large a picture is by itself.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Natural {
    Known(Size<Pixels>),
    Unknown,
    Web,
    /// Its handle is held: it is shown like this, whatever the note says.
    Held(Place),
}

impl Natural {
    pub fn of(picture: &Picture) -> Self {
        match picture {
            Picture::Shown(image) => {
                let size = image.size(0);
                Self::Known(size.map(|side| {
                    #[expect(clippy::cast_precision_loss, reason = "no picture is that large")]
                    let wide = i32::from(side) as f32;
                    px(wide.max(1.))
                }))
            }
            Picture::Loading | Picture::Missing => Self::Unknown,
            Picture::Web => Self::Web,
        }
    }
}

/// The sizes of the pictures of a row, in order.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Sizes(Rc<[Natural]>);

impl Sizes {
    pub fn new(sizes: Vec<Natural>) -> Self {
        Self(sizes.into())
    }

    pub fn get(&self, index: usize) -> Natural {
        self.0.get(index).copied().unwrap_or(Natural::Unknown)
    }
}

/// How a picture is shown.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Place {
    /// The part of it that is seen.
    pub size: Size<Pixels>,
    /// All of it, the parts cut off with it.
    pub whole: Size<Pixels>,
    /// How far the part seen is from the top left of the whole.
    pub cut: gpui::Point<Pixels>,
}

/// The parts cut from the top, right, bottom and left.
pub(super) fn cuts(image: &Image) -> [f32; 4] {
    if image.wrap == Wrap::Full {
        return [0.; 4];
    }
    image.crop.map(|side| f32::from(side) / 1000.)
}

/// How `image` is shown where there is `room` across.
pub(super) fn stand(image: &Image, natural: Natural, room: Pixels, look: &Look) -> Place {
    let unit = look.size;
    let plain = |size: Size<Pixels>| Place {
        size,
        whole: size,
        cut: point(px(0.), px(0.)),
    };
    let natural = match natural {
        Natural::Known(size) => size,
        Natural::Held(place) => return place,
        Natural::Web => return plain(size((unit * 28.).min(room), unit * 5.)),
        Natural::Unknown => {
            let wide = image.width.map_or(unit * 14., asked);
            let high = image.height.map_or(unit * 4., asked);
            return plain(size(wide.min(room), high));
        }
    };
    let [top, right, bottom, left] = cuts(image);
    let (across, down) = (1. - left - right, 1. - top - bottom);
    let wide = match (image.wrap, image.width) {
        (Wrap::Full, _) => room,
        (_, Some(width)) => asked(width),
        (_, None) => natural.width * across,
    };
    let shown = wide.min(room);
    let whole_wide = shown / across;
    let whole_high = match image.height.filter(|_| image.wrap != Wrap::Full) {
        // no wider than there is room for, and as much less high
        Some(height) => asked(height) * (shown / wide) / down,
        None => whole_wide * (natural.height / natural.width),
    };
    Place {
        size: size(shown, whole_high * down),
        whole: size(whole_wide, whole_high),
        cut: point(whole_wide * left, whole_high * top),
    }
}

/// A size as the note has it.
#[expect(clippy::cast_precision_loss, reason = "a size on screen")]
fn asked(size: u32) -> Pixels {
    px(size as f32)
}

/// The picture of one that moves to show after `gone`, and how long it stays.
/// `None` when it has only one.
fn frame_at(delays: &[Duration], gone: Duration) -> Option<(usize, Duration)> {
    let whole: Duration = delays.iter().sum();
    if delays.len() < 2 || whole.is_zero() {
        return None;
    }
    let mut left =
        Duration::from_nanos(u64::try_from(gone.as_nanos() % whole.as_nanos()).unwrap_or_default());
    for (at, delay) in delays.iter().enumerate() {
        if left < *delay {
            return Some((at, delay.saturating_sub(left)));
        }
        left = left.saturating_sub(*delay);
    }
    None
}

/// The next time a view is drawn again for a picture that moves.
type Wakes = HashMap<(EntityId, ImageId), (Instant, Task<()>)>;

/// The picture of one that moves to show now. The view is drawn again when
/// the next is due, and only as long as the picture is in sight. With less
/// motion asked for it stands still.
fn moment(data: &RenderImage, window: &Window, cx: &App) -> usize {
    thread_local! {
        static START: Cell<Option<Instant>> = const { Cell::new(None) };
        static WAKES: RefCell<Wakes> = RefCell::default();
    }
    /// What browsers make of a picture that asks for no wait at all.
    const LEAST: Duration = Duration::from_millis(20);
    if data.frame_count() < 2 || cx.reduce_motion() {
        return 0;
    }
    let now = cx.background_executor().now();
    let start = START.get().unwrap_or(now);
    START.set(Some(start));
    let delays: Vec<_> = (0..data.frame_count())
        .map(|at| match Duration::from(data.delay(at)) {
            short if short < LEAST => Duration::from_millis(100),
            delay => delay,
        })
        .collect();
    let Some((frame, left)) = frame_at(&delays, now.saturating_duration_since(start)) else {
        return 0;
    };
    let (view, due) = (window.current_view(), now + left);
    let own = (view, data.id);
    WAKES.with_borrow_mut(|wakes| {
        // the caret blinks and draws too: one wait is enough
        let waits = wakes
            .get(&own)
            .is_some_and(|(at, _)| *at > now && *at <= due);
        if !waits {
            let wake = window.spawn(cx, async move |cx| {
                cx.background_executor().timer(left).await;
                let _ = cx.update(|_, cx| cx.notify(view));
            });
            wakes.retain(|_, (at, _)| *at > now);
            wakes.insert(own, (due, wake));
        }
    });
    frame
}

/// Draws a picture in `bounds`, or a box that says what it is.
pub(super) fn paint(
    image: &Image,
    picture: &Picture,
    place: &Place,
    bounds: Bounds<Pixels>,
    (look, on_the_web): (&Look, &SharedString),
    window: &mut Window,
    cx: &mut App,
) {
    if let Picture::Shown(data) = picture {
        let whole = Bounds::new(bounds.origin - place.cut, place.whole);
        // one the graphics card cannot take is left out, as its text is there
        let frame = moment(data, window, cx);
        let _ = window.paint_image(
            bounds,
            whole,
            Corners::default(),
            data.clone(),
            frame,
            false,
        );
        return;
    }
    let unit = look.size;
    window.paint_quad(quad(
        bounds,
        Corners::all(unit / 4.),
        look.code,
        Edges::all(px(1.)),
        look.line,
        BorderStyle::Dashed,
    ));
    let title = if image.alt.trim().is_empty() {
        &image.url
    } else {
        &image.alt
    };
    let inside = Bounds::new(
        bounds.origin + point(unit * 0.75, unit * 0.5),
        bounds.size - size(unit * 1.5, unit),
    );
    let line = unit * 1.25;
    let mut texts = vec![(title.clone(), look.text, unit * 0.875, Some(1))];
    if matches!(picture, Picture::Web) {
        texts.push((on_the_web.to_string(), look.muted, unit * 0.75, Some(2)));
    }
    let mut y = inside.top();
    for (text, color, size, most) in texts {
        let run = TextRun {
            len: text.len(),
            font: font(look.ui_font.clone()),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let text = SharedString::from(text.replace('\n', " "));
        let shaped =
            window
                .text_system()
                .shape_text(text, size, &[run], Some(inside.size.width), most);
        for text in shaped.into_iter().flatten() {
            let at = point(inside.left(), y);
            let _ = text.paint(at, line, gpui::TextAlign::Left, None, window, cx);
            #[expect(clippy::cast_precision_loss, reason = "a text has few lines")]
            let lines = (text.wrap_boundaries().len() + 1).min(most.unwrap_or(1)) as f32;
            y += line * lines;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_that_moves_goes_round() {
        let ms = Duration::from_millis;
        let delays = [ms(100), ms(50), ms(200)];
        assert_eq!(frame_at(&delays, ms(0)), Some((0, ms(100))));
        assert_eq!(frame_at(&delays, ms(120)), Some((1, ms(30))));
        assert_eq!(frame_at(&delays, ms(350 * 4 + 160)), Some((2, ms(190))));
        assert_eq!(frame_at(&delays[..1], ms(10)), None);
    }
}
