// SPDX-License-Identifier: AGPL-3.0-or-later

//! The app's knot, drawn as a thread, so that it can tie itself: the thread
//! draws itself over and under, then a pull. Letting go, it loosens and
//! fades. The gap where it crosses itself is a real one, so the knot is right
//! on any background.

use std::fmt::Write as _;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use gpui_kit::{
    Animation, AnimationExt, App, ElementId, IntoElement, RenderOnce, Svg, Transformation, Window,
    prelude::*, radians, size, svg,
};

use crate::look::{s, skin};
use crate::motion::curve;

/// How long the thread draws itself, and the pull after it.
const DRAW: Duration = Duration::from_millis(676);
const PULL: Duration = Duration::from_millis(312);

/// How long the knot takes to let go.
pub const UNTIE: Duration = Duration::from_millis(442);

/// The pictures of the thread drawing itself. The screen keeps each.
const STEPS: f32 = 40.;

/// The curves of the thread, as the app icon has it.
const START: (f32, f32) = (72., 340.);
const CURVES: [[(f32, f32); 3]; 5] = [
    [(153., 340.), (212., 316.), (260., 250.)],
    [(300., 195.), (320., 130.), (280., 110.)],
    [(240., 90.), (195., 120.), (205., 175.)],
    [(215., 230.), (280., 300.), (340., 325.)],
    [(382., 342.), (411., 340.), (440., 340.)],
];

/// Where the second pass begins, from the bottom of the loop on: it is drawn
/// again over the thread that was cut for it.
const SECOND: f32 = 0.6181;
/// Where it crosses the first pass.
const CROSSING: (f32, f32) = (0.6531, 0.7998);

/// The thread as points, each with how far along the thread it is, from 0 to
/// 1.
static THREAD: LazyLock<Vec<(f32, f32, f32)>> = LazyLock::new(|| {
    const PIECES: u8 = 32;
    let mut points = vec![(0., START.0, START.1)];
    let mut from = START;
    for [a, b, to] in CURVES {
        for piece in 1..=PIECES {
            let t = f32::from(piece) / f32::from(PIECES);
            let left = 1. - t;
            let (p, q, r, last) = (
                left * left * left,
                3. * left * left * t,
                3. * left * t * t,
                t * t * t,
            );
            let x = p * from.0 + q * a.0 + r * b.0 + last * to.0;
            let y = p * from.1 + q * a.1 + r * b.1 + last * to.1;
            let (gone, before_x, before_y) = points[points.len() - 1];
            points.push((gone + (x - before_x).hypot(y - before_y), x, y));
        }
        from = to;
    }
    let whole = points[points.len() - 1].0;
    for point in &mut points {
        point.0 /= whole;
    }
    points
});

/// Where the thread is `at` of its length.
fn place(at: f32) -> (f32, f32) {
    let after = THREAD.partition_point(|point| point.0 < at);
    let Some(next) = THREAD.get(after) else {
        let last = THREAD[THREAD.len() - 1];
        return (last.1, last.2);
    };
    let Some(before) = after.checked_sub(1).map(|own| THREAD[own]) else {
        return (next.1, next.2);
    };
    let part = (at - before.0) / (next.0 - before.0).max(f32::EPSILON);
    (
        before.1 + (next.1 - before.1) * part,
        before.2 + (next.2 - before.2) * part,
    )
}

/// The part of the thread between two places, as an SVG path.
fn part(from: f32, to: f32) -> String {
    let (x, y) = place(from);
    let mut path = format!("M{x:.1} {y:.1}");
    for (at, x, y) in &*THREAD {
        if *at > from && *at < to {
            let _ = write!(path, "L{x:.1} {y:.1}");
        }
    }
    let (x, y) = place(to);
    let _ = write!(path, "L{x:.1} {y:.1}");
    path
}

/// The thread drawn up to `head`, with its start let go up to `tail`.
fn picture(tail: f32, head: f32) -> String {
    let mut cut = String::new();
    let crossed = head.min(CROSSING.1);
    if crossed > CROSSING.0 {
        let _ = write!(
            cut,
            r#"<path d="{}" stroke="black" stroke-width="100" stroke-linecap="butt"/>"#,
            part(CROSSING.0, crossed)
        );
        // a round end around the tip as it crosses, so that the gap opens
        // as an even margin
        if head < CROSSING.1 {
            let (x, y) = place(head);
            let _ = write!(
                cut,
                r#"<circle cx="{x:.1}" cy="{y:.1}" r="50" fill="black"/>"#
            );
        }
    }
    let mut thread = String::new();
    if tail < head {
        let _ = write!(
            thread,
            r#"<g mask="url(#gap)"><path d="{}" stroke="black"/></g>"#,
            part(tail, head)
        );
    }
    let second = tail.max(SECOND);
    if second < head {
        let _ = write!(
            thread,
            r#"<path d="{}" stroke="black"/>"#,
            part(second, head)
        );
    }
    format!(
        concat!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="27 -4 458 458" fill="none" "#,
            r#"stroke-width="52" stroke-linecap="round" stroke-linejoin="round">"#,
            r#"<mask id="gap" maskUnits="userSpaceOnUse" x="-40" y="-70" width="592" height="592">"#,
            r#"<rect x="-40" y="-70" width="592" height="592" fill="white"/>{}</mask>{}</svg>"#
        ),
        cut, thread
    )
}

static WHOLE: LazyLock<Arc<str>> = LazyLock::new(|| picture(0., 1.).into());

fn drawn(tail: f32, head: f32) -> Svg {
    // few pictures and not one for each frame: they are kept
    let near = |at: f32| (at * STEPS).round() / STEPS;
    let (tail, head) = (near(tail), near(head));
    if tail <= 0. && head >= 1. {
        svg().data(WHOLE.as_bytes())
    } else {
        svg().data(picture(tail, head).as_bytes())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Moves {
    Still,
    Ties,
    Unties,
}

#[derive(IntoElement)]
pub struct Knot {
    id: ElementId,
    side: f32,
    moves: Moves,
}

/// The knot, `side` pixels wide before the size of the interface is counted.
pub fn knot(id: impl Into<ElementId>, side: f32) -> Knot {
    Knot {
        id: id.into(),
        side,
        moves: Moves::Still,
    }
}

#[allow(dead_code, reason = "for the lock screen and the update card")]
impl Knot {
    /// Ties itself once, as it is first shown.
    pub fn ties(mut self) -> Self {
        self.moves = Moves::Ties;
        self
    }

    /// Lets go once, in [`UNTIE`], and is gone. With another name than the
    /// knot that was tied.
    pub fn unties(mut self) -> Self {
        self.moves = Moves::Unties;
        self
    }
}

impl RenderOnce for Knot {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (accent, side) = (skin(cx).accent, s(self.side));
        let dressed = move |svg: Svg| svg.flex_none().size(side).text_color(accent);
        let scaled = |by: f32| Transformation::scale(size(by, by));
        let holder = gpui_kit::div().flex_none().size(side);
        match self.moves {
            Moves::Still => dressed(drawn(0., 1.)).into_any_element(),
            Moves::Ties => {
                let draw = Animation::new(DRAW).with_easing(curve(0.55, 0.05, 0.3, 1.));
                let pull = Animation::new(PULL).with_easing(curve(0.3, 1.6, 0.5, 1.));
                holder
                    .with_animations(self.id, vec![draw, pull], move |holder, step, at| {
                        holder.child(if step == 0 {
                            dressed(drawn(0., at))
                        } else {
                            let pulled = scaled(1.06 - 0.06 * at);
                            dressed(drawn(0., 1.)).with_transformation(pulled)
                        })
                    })
                    .into_any_element()
            }
            Moves::Unties => holder
                .with_animation(self.id, Animation::new(UNTIE), move |holder, at| {
                    let ease = curve(0.4, 0., 0.6, 1.);
                    // it loosens for a while, then goes
                    let (by, turned, seen) = if at < 0.4 {
                        let part = ease(at / 0.4);
                        (1. + 0.08 * part, -4. * part, 1.)
                    } else {
                        let part = ease((at - 0.4) / 0.6);
                        (1.08 - 0.18 * part, -4. + 10. * part, 1. - part)
                    };
                    let moved = scaled(by)
                        .with_rotation(radians(turned.to_radians()))
                        .with_alpha(seen);
                    let gone = curve(0.42, 0., 1., 1.)(at);
                    holder.child(dressed(drawn(gone, 1.)).with_transformation(moved))
                })
                .into_any_element(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_second_pass_starts_at_the_bottom_of_the_loop() {
        let (x, y) = place(SECOND);
        assert!((x - 205.).abs() < 2. && (y - 175.).abs() < 2., "{x} {y}");
        let (x, y) = place(CROSSING.0);
        assert!((x - 213.6).abs() < 2. && (y - 202.).abs() < 2., "{x} {y}");
        let (x, y) = place(CROSSING.1);
        assert!((x - 288.3).abs() < 2. && (y - 293.6).abs() < 2., "{x} {y}");
        assert_eq!(place(0.), START);
    }

    #[test]
    fn the_gap_opens_as_the_thread_crosses() {
        assert!(!picture(0., 0.5).contains("stroke-width=\"100\""));
        let crossing = picture(0., 0.7);
        assert!(crossing.contains("stroke-width=\"100\"") && crossing.contains("<circle"));
        assert!(!picture(0., 1.).contains("<circle"));
        // all of it let go leaves nothing
        assert!(!picture(1., 1.).contains("<g "));
    }
}
