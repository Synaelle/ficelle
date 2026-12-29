// SPDX-License-Identifier: AGPL-3.0-or-later

//! How things move. What opens arrives on a light spring from where it was
//! asked for, what closes only fades, faster. All of it is off with the
//! Animations setting and with the system's own "reduce motion", which
//! GPUI's animations look at themselves. Nothing here draws a frame once a
//! movement is over.

use std::cell::Cell;
use std::f32::consts::FRAC_PI_2;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::base::motion::{Easing, LinearStop, Transition, transition};
use gpui_kit::{
    Animation, AnimationElement, AnimationExt, App, ElementId, Hsla, IntoElement, MouseButton,
    Pixels, Rgba, Styled, Svg, Transformation, Window, prelude::*, px, radians, size,
};

use crate::look::skin;
use crate::ui::Seen;

const fn ms(length: u64) -> Duration {
    Duration::from_millis(length)
}

/// How something arrives: in how long, and from where, in the design's
/// pixels.
#[derive(Debug, Clone, Copy)]
pub struct Arrival {
    time: Duration,
    /// How fast it is seen, 1 for as fast as it moves.
    seen: f32,
    right: f32,
    down: f32,
}

const fn arrival(time: u64, seen: f32, right: f32, down: f32) -> Arrival {
    Arrival {
        time: ms(time),
        seen,
        right,
        down,
    }
}

// every length of time in one table
pub const MENU: Arrival = arrival(220, 1.6, 0., 0.);
/// A page that takes the place of another one.
pub const PAGE: Arrival = arrival(240, 1., 0., 8.);
pub const NEW_ROW: Arrival = arrival(260, 1., 0., 0.);
pub const MESSAGE: Arrival = arrival(320, 1.5, 32., 0.);
/// The card of the lock screen.
pub const LOCKED: Arrival = arrival(260, 1., 0., 6.);
/// The last frame of a dialog's spring.
pub const DIALOG: Duration = ms(300);
/// What closes.
pub const LEAVES: Duration = ms(90);
pub const LOCKS: Duration = ms(220);
pub const MOVED_ROW: Duration = ms(300);
const GAP: Duration = ms(240);
pub const FOLDS: Duration = ms(180);
const COLOUR: Duration = ms(140);
const TURNS: Duration = ms(140);
const PRESSED: Duration = ms(60);
const RELEASED: Duration = ms(320);
pub const CHECKED: Duration = ms(360);

/// How much the spring is held back, and how far it has settled at its end:
/// no jump on the last frame.
const DAMPING: f32 = 0.78;
const DECAY: f32 = 6.2;

/// A spring from 0 to 1 that passes its end by 2%.
pub fn spring(at: f32) -> f32 {
    if at >= 1. {
        return 1.;
    }
    let wave = (DECAY / DAMPING) * (1. - DAMPING * DAMPING).sqrt();
    let turned = wave * at;
    1. - (-DECAY * at).exp() * (turned.cos() + (DECAY / wave) * turned.sin())
}

/// The spring for the ready-made dialogs, which do not go past their place.
pub fn easing() -> Easing {
    let stops = (0..=20_u8).map(|step| {
        let at = f32::from(step) / 20.;
        LinearStop {
            output: spring(at).min(1.),
            input: Some(at),
        }
    });
    Easing::linear_stops(stops).expect("the steps of the spring go forward")
}

/// The curve CSS calls `cubic-bezier`. It may pass 1 on its way.
pub fn curve(x1: f32, y1: f32, x2: f32, y2: f32) -> impl Fn(f32) -> f32 + Copy + 'static {
    let along = |a: f32, b: f32, t: f32| {
        let left = 1. - t;
        3. * left * left * t * a + 3. * left * t * t * b + t * t * t
    };
    move |at| {
        if at <= 0. || at >= 1. {
            return at.clamp(0., 1.);
        }
        // the curve is a function of time, not of its own parameter
        let (mut low, mut high) = (0., 1.);
        for _ in 0..20 {
            let middle = f32::midpoint(low, high);
            if along(x1, x2, middle) < at {
                low = middle;
            } else {
                high = middle;
            }
        }
        along(y1, y2, f32::midpoint(low, high))
    }
}

/// Fast at first, as most colours and turns go.
fn out(at: f32) -> f32 {
    curve(0.2, 0.7, 0.2, 1.)(at)
}

fn sprung(time: Duration) -> Animation {
    Animation::new(time).with_easing(spring)
}

/// `length` of the design's pixels for the size of the interface.
fn scaled(length: f32, cx: &App) -> f32 {
    length * skin(cx).scale
}

/// The knob of a switch on its way to the other side.
pub fn flips() -> Animation {
    sprung(RELEASED)
}

/// Has an element arrive as it is first shown under the name `id`.
pub fn arrives<E: IntoElement + Styled + 'static>(
    element: E,
    id: impl Into<ElementId>,
    how: Arrival,
    cx: &App,
) -> AnimationElement<E> {
    let (right, down) = (scaled(how.right, cx), scaled(how.down, cx));
    element.with_animation(id, sprung(how.time), move |element, at| {
        let element = element.opacity((at * how.seen).min(1.));
        if right == 0. && down == 0. {
            return element;
        }
        let left = 1. - at;
        element
            .relative()
            .left(px(right * left))
            .top(px(down * left))
    })
}

/// Has an element fade as it closes for a while, slowly at first.
pub fn locks<E: IntoElement + Styled + 'static>(
    element: E,
    id: impl Into<ElementId>,
) -> AnimationElement<E> {
    let fade = Animation::new(LOCKS).with_easing(curve(0.42, 0., 1., 1.));
    element.with_animation(id, fade, |element, at| element.opacity(1. - at))
}

/// Has an element fade, for `time`. Whoever shows it takes it away then.
pub fn fades<E: IntoElement + Styled + 'static>(
    element: E,
    id: impl Into<ElementId>,
    time: Duration,
) -> AnimationElement<E> {
    element.with_animation(id, Animation::new(time), |element, at| {
        element.opacity(1. - at)
    })
}

/// Has an element go to its place from `from` pixels under it.
fn glides<E: IntoElement + Styled + 'static>(
    element: E,
    id: impl Into<ElementId>,
    from: Pixels,
    time: Duration,
) -> AnimationElement<E> {
    element.with_animation(id, sprung(time), move |element, at| {
        element.relative().top(from * (1. - at))
    })
}

/// A row of a list that was elsewhere.
pub fn moved_row<E: IntoElement + Styled + 'static>(
    row: E,
    id: impl Into<ElementId>,
    from: Pixels,
) -> AnimationElement<E> {
    glides(row, id, from, MOVED_ROW)
}

/// What closes the gap that another one left.
pub fn closes_gap<E: IntoElement + Styled + 'static>(
    element: E,
    id: impl Into<ElementId>,
    from: Pixels,
) -> AnimationElement<E> {
    glides(element, id, from, GAP)
}

/// Opens or closes what is `high` pixels high.
pub fn folds<E: IntoElement + Styled + 'static>(
    element: E,
    id: impl Into<ElementId>,
    high: Pixels,
    opens: bool,
) -> AnimationElement<E> {
    let ease = |at: f32| 1. - (1. - at).powi(3);
    let fold = Animation::new(FOLDS).with_easing(ease);
    element.with_animation(id, fold, move |element, at| {
        let part = if opens { at } else { 1. - at };
        element.h(high * part)
    })
}

/// A value from 0 to 1 that goes to where `on` says, and starts there.
fn toward(
    id: (ElementId, &'static str),
    on: bool,
    time: Duration,
    ease: fn(f32) -> f32,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    let target = if on { 1. } else { 0. };
    transition(id, target, Transition::new(time).ease(ease), window, cx)
}

/// `part` of the way from one colour to another.
pub fn between(from: Hsla, to: Hsla, part: f32) -> Hsla {
    // what is see-through has no colour to go through
    let from = if from.a == 0. { to.opacity(0.) } else { from };
    let to = if to.a == 0. { from.opacity(0.) } else { to };
    let (from, to) = (Rgba::from(from), Rgba::from(to));
    let mix = |from: f32, to: f32| from + (to - from) * part.clamp(0., 1.);
    Rgba {
        r: mix(from.r, to.r),
        g: mix(from.g, to.g),
        b: mix(from.b, to.b),
        a: mix(from.a, to.a),
    }
    .into()
}

/// The arrow of something that folds, which points right and turns down as it
/// opens.
pub fn turned(
    arrow: Svg,
    id: impl Into<ElementId>,
    open: bool,
    window: &mut Window,
    cx: &mut App,
) -> Svg {
    let part = toward((id.into(), "turn"), open, TURNS, out, window, cx);
    arrow.with_transformation(Transformation::rotate(radians(part * FRAC_PI_2)))
}

/// A check that comes and stays.
pub fn checked(check: Svg, id: impl Into<ElementId>) -> impl IntoElement {
    check.with_animation(id, sprung(CHECKED), |check, at| {
        let by = 0.6 + 0.4 * at;
        let grown = Transformation::scale(size(by, by)).with_alpha(at.min(1.));
        check.with_transformation(grown)
    })
}

/// How a button looks between its states, from 0 to 1.
#[derive(Debug, Clone, Copy, Default)]
pub struct Touch {
    /// The pointer is over it.
    pub over: f32,
    /// It is held. Let go of, it passes 0 a little.
    pub held: f32,
}

/// Follows the pointer over a button and tells how it looks. The button gets
/// what it needs for that through the second value.
pub fn touch(
    id: &ElementId,
    window: &mut Window,
    cx: &mut App,
) -> (Touch, impl FnOnce(Seen) -> Seen + use<>) {
    let own = (id.clone(), "touched");
    let state = window.use_keyed_state(
        ElementId::NamedChild(own.0.into(), own.1.into()),
        cx,
        |_, _| (false, false),
    );
    let (over, held) = *state.read(cx);
    let (time, ease): (_, fn(f32) -> f32) = if held {
        (PRESSED, out)
    } else {
        (RELEASED, spring)
    };
    let look = Touch {
        over: toward((id.clone(), "over"), over, COLOUR, out, window, cx),
        held: toward((id.clone(), "held"), held, time, ease, window, cx),
    };
    let change = move |cx: &mut App, change: &dyn Fn(&mut (bool, bool))| {
        state.update(cx, |state, cx| {
            let before = *state;
            change(state);
            if *state != before {
                cx.notify();
            }
        });
    };
    let change = Rc::new(change);
    let watched = move |element: Seen| {
        let (hover, down, up, away) = (change.clone(), change.clone(), change.clone(), change);
        element
            .on_hover(move |over, _, cx| {
                let over = *over;
                hover(cx, &|state| state.0 = over);
            })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                down(cx, &|state| state.1 = true);
            })
            .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                up(cx, &|state| state.1 = false);
            })
            .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
                away(cx, &|state| state.1 = false);
            })
    };
    (look, watched)
}

/// A number that is another one each time something moves, for the names of
/// what moves: the same name would not move again.
pub fn turn() -> usize {
    thread_local!(static TURN: Cell<usize> = const { Cell::new(0) });
    TURN.with(|turn| {
        turn.set(turn.get() + 1);
        turn.get()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_spring_passes_its_end_a_little_and_settles() {
        let steps = (0..=100_u8).map(|step| spring(f32::from(step) / 100.));
        let most = steps.fold(0., f32::max);
        assert!((1.015..1.03).contains(&most), "{most}");
        assert!(spring(0.).abs() < 0.001);
        assert!((spring(0.999) - 1.).abs() < 0.005);
    }

    #[test]
    fn a_curve_is_read_by_its_time() {
        let ease_out = curve(0.2, 0.7, 0.2, 1.);
        assert!(ease_out(0.25) > 0.6);
        assert!((ease_out(1.) - 1.).abs() < f32::EPSILON);
        let pull = curve(0.3, 1.6, 0.5, 1.);
        assert!((0..100_u8).any(|step| pull(f32::from(step) / 100.) > 1.05));
    }

    #[test]
    fn a_colour_fades_in_as_itself() {
        let red = gpui_kit::red();
        let half = between(gpui_kit::transparent_black(), red, 0.5);
        assert!((half.a - 0.5).abs() < 0.01 && (half.h - red.h).abs() < 0.01);
        assert!((Rgba::from(half).r - 1.).abs() < 0.01);
        let grey = between(gpui_kit::black(), gpui_kit::white(), 0.5);
        assert!((Rgba::from(grey).g - 0.5).abs() < 0.01);
    }
}
