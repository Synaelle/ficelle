// SPDX-License-Identifier: AGPL-3.0-or-later
// The stroke added to Linux text, for weights measured on three engines.

import { describe, expect, it } from 'vitest'
import { strokeFor } from './textWeight'

describe('strokeFor', () => {
  it('thickens what is thinner than on Windows', () => {
    expect(strokeFor(0.97, 1.21)).toBeCloseTo(0.26) // WebKitGTK 2.54, light on dark
    expect(strokeFor(0.76, 0.92)).toBeCloseTo(0.18) // WebKitGTK 2.50, dark on light
  })
  it('leaves text that is right or heavier alone', () => {
    expect(strokeFor(1.2, 1.21)).toBe(0)
    expect(strokeFor(0.97, 0.92)).toBe(0)
  })
  it('never doubles a letter, nor breaks when nothing could be measured', () => {
    expect(strokeFor(0, 1.21)).toBe(0.4)
    expect(strokeFor(NaN, 1.21)).toBe(0)
  })
})
