// SPDX-License-Identifier: AGPL-3.0-or-later

//! The motion of the smooth caret: a critically damped spring. It keeps its
//! speed when its target moves, so letters typed fast make one glide, not a
//! start and a stop for each.

/// Two over the seconds a move takes, about.
const OMEGA: f32 = 2.0 / 0.03;
/// In seconds. A window held up for longer goes on from here, not in one leap.
const LONGEST_STEP: f32 = 0.05;
/// In pixels, close enough to be there.
const NEAR: f32 = 0.2;

/// Something on its way along a line, in pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Spring {
    at: f32,
    /// Pixels per second.
    speed: f32,
    target: f32,
}

impl Spring {
    /// At rest at `at`.
    #[must_use]
    pub fn new(at: f32) -> Self {
        Self {
            at,
            speed: 0.0,
            target: at,
        }
    }

    /// Where it is now.
    #[must_use]
    pub fn at(&self) -> f32 {
        self.at
    }

    /// Whether it is where it goes.
    #[must_use]
    #[expect(clippy::float_cmp, reason = "it is set to its target on arriving")]
    pub fn at_rest(&self) -> bool {
        self.at == self.target
    }

    /// Sends it to `target` from where it is, at the speed it has.
    pub fn retarget(&mut self, target: f32) {
        self.target = target;
    }

    /// Moves it on by `seconds`. It arrives once near its target or past it.
    pub fn step(&mut self, seconds: f32) {
        let dt = seconds.clamp(0.0, LONGEST_STEP);
        let x = OMEGA * dt;
        let decay = 1.0 / (1.0 + x + 0.48 * x * x + 0.235 * x * x * x);
        let apart = self.at - self.target;
        let pull = (self.speed + OMEGA * apart) * dt;
        let left = (apart + pull) * decay;
        if apart * left < 0.0 || left.abs() < NEAR {
            *self = Self::new(self.target);
            return;
        }
        self.at = self.target + left;
        self.speed = (self.speed - OMEGA * pull) * decay;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn towards(target: f32) -> Spring {
        let mut spring = Spring::new(0.0);
        spring.retarget(target);
        spring
    }

    #[test]
    fn arrives_without_going_past_at_any_refresh_rate() {
        for rate in [30.0, 60.0, 144.0, 240.0] {
            let mut spring = towards(10.0);
            let mut seconds = 0.0;
            while !spring.at_rest() {
                let before = spring.at();
                spring.step(1.0 / rate);
                seconds += 1.0 / rate;
                assert!(before <= spring.at() && spring.at() <= 10.0);
                assert!(seconds < 0.2, "{rate}");
            }
        }
    }

    #[test]
    fn keeps_its_speed_when_the_next_letter_moves_the_target() {
        let mut onward = towards(10.0);
        for _ in 0..4 {
            onward.step(1.0 / 144.0);
        }
        let mut from_rest = Spring::new(onward.at());
        for spring in [&mut onward, &mut from_rest] {
            spring.retarget(20.0);
            spring.step(1.0 / 144.0);
        }
        assert!(onward.at() > from_rest.at());
    }

    #[test]
    fn stays_put_when_no_time_went_by() {
        let mut spring = towards(10.0);
        spring.step(1.0 / 144.0);
        let before = spring;
        spring.step(-1.0);
        assert!((spring.at() - before.at()).abs() < 0.001);
        assert!(!spring.at_rest());
    }
}
