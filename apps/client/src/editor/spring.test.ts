// SPDX-License-Identifier: AGPL-3.0-or-later
// The smooth caret's motion.

import { describe, expect, it } from 'vitest'
import { step, type Spring } from './spring'

/** Every place on the way to `target`, at `rate` frames a second. */
function run(from: Spring, target: number, rate: number): number[] {
  const places: number[] = []
  let spring = from
  while (spring.at !== target && places.length < 1000) {
    spring = step(spring, target, 1 / rate)
    places.push(spring.at)
  }
  return places
}

describe('the caret spring', () => {
  it('arrives without going past, at any refresh rate', () => {
    for (const rate of [30, 60, 144, 240]) {
      const places = run({ at: 0, speed: 0 }, 10, rate)
      expect(places.at(-1)).toBe(10)
      expect(places).toEqual([...places].sort((a, b) => a - b))
      expect(places.length / rate).toBeLessThan(0.2)
    }
  })
  it('keeps its speed when the next letter moves the target', () => {
    let spring: Spring = { at: 0, speed: 0 }
    for (let i = 0; i < 4; i++) spring = step(spring, 10, 1 / 144)
    const onward = step(spring, 20, 1 / 144)
    const fromRest = step({ at: spring.at, speed: 0 }, 20, 1 / 144)
    expect(onward.at).toBeGreaterThan(fromRest.at)
  })
  it('stays put when no time went by', () => {
    expect(step({ at: 0, speed: 5 }, 10, -1)).toEqual({ at: 0, speed: 5 })
  })
})
