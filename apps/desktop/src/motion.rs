// SPDX-License-Identifier: AGPL-3.0-or-later

//! How things move.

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_curve_is_read_by_its_time() {
        let ease_out = curve(0.2, 0.7, 0.2, 1.);
        assert!(ease_out(0.25) > 0.6);
        assert!((ease_out(1.) - 1.).abs() < f32::EPSILON);
        let pull = curve(0.3, 1.6, 0.5, 1.);
        assert!((0..100_u8).any(|step| pull(f32::from(step) / 100.) > 1.05));
    }
}
