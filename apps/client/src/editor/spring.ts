// SPDX-License-Identifier: AGPL-3.0-or-later
// The motion of the smooth caret: a critically damped spring. It keeps its
// speed when its target moves, so letters typed fast make one glide, not a
// start and a stop for each.

export interface Spring {
  at: number
  /** Pixels per second. */
  speed: number
}

/** Two over the seconds a move takes, about. */
const OMEGA = 2 / 0.03
/** A page held up for longer goes on from here, not in one leap. */
const LONGEST_STEP = 0.05
const NEAR = 0.2

/** Where `spring` is `seconds` later, on its way to `target`: there, with no
 * speed, once near it or past it. */
export function step({ at, speed }: Spring, target: number, seconds: number): Spring {
  const dt = Math.min(Math.max(seconds, 0), LONGEST_STEP)
  const x = OMEGA * dt
  const decay = 1 / (1 + x + 0.48 * x * x + 0.235 * x * x * x)
  const apart = at - target
  const pull = (speed + OMEGA * apart) * dt
  const next = target + (apart + pull) * decay
  const past = apart * (next - target) < 0
  if (past || Math.abs(next - target) < NEAR) return { at: target, speed: 0 }
  return { at: next, speed: (speed - OMEGA * pull) * decay }
}
