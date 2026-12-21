// SPDX-License-Identifier: AGPL-3.0-or-later
// Where long notes were left.

import { beforeEach, describe, expect, it } from 'vitest'
import { keepPlace, placeOf } from './notePlaces'

describe('note places', () => {
  beforeEach(() => localStorage.clear())

  it('gives back where a note was left', () => {
    keepPlace('a', 1200.4)
    expect(placeOf('a')).toBe(1200)
    expect(placeOf('b')).toBe(0)
  })
  it('forgets a note scrolled back to its top', () => {
    keepPlace('a', 1200)
    keepPlace('a', 10)
    expect(placeOf('a')).toBe(0)
  })
  it('keeps the notes read last', () => {
    for (let i = 0; i < 120; i++) keepPlace(`n${i}`, 500)
    keepPlace('n30', 600)
    expect(placeOf('n5')).toBe(0)
    expect(placeOf('n30')).toBe(600)
    expect(placeOf('n119')).toBe(500)
  })
  it('opens at the top when what was kept cannot be read', () => {
    localStorage.setItem('notePlaces', '{oops')
    expect(placeOf('a')).toBe(0)
  })
})
