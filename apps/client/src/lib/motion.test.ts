// SPDX-License-Identifier: AGPL-3.0-or-later

import { afterEach, expect, it, vi } from 'vitest'
import { arrive, glide, leave, spring } from './motion.svelte'
import { prefs } from './prefs.svelte'

afterEach(() => {
  prefs.animations = true
})

it('the spring starts at 0, passes its end by a little and settles on it', () => {
  const steps = Array.from({ length: 101 }, (_, i) => spring(i / 100))
  expect(steps[0]).toBeCloseTo(0)
  expect(Math.max(...steps)).toBeGreaterThan(1.01)
  expect(Math.max(...steps)).toBeLessThan(1.03)
  expect(steps[100]).toBeCloseTo(1, 2)
})

it('nothing plays with the setting off', () => {
  const node = document.createElement('div')
  node.animate = vi.fn()
  glide(node, 40)
  expect(node.animate).toHaveBeenCalledOnce()
  prefs.animations = false
  glide(node, 40)
  expect(node.animate).toHaveBeenCalledOnce()
  expect(arrive(node).duration).toBe(0)
  expect(leave(node).duration).toBe(0)
})
