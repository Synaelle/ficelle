// SPDX-License-Identifier: AGPL-3.0-or-later
// Text as heavy on Linux as on Windows, where the look was made. WebKitGTK
// draws it lighter by an amount that depends on its version: 2.54 thins light
// text on dark, 2.50 dark text on light. So nothing is assumed: a sentence is
// drawn out of sight at startup, and each stroke made thicker by what it
// lacks (--stroke-light and --stroke-dark, used by app.css).

const SAMPLE = 'Games reco app with steam and check'
const SIZE = 16
/** Large enough for a letter's edges to weigh next to nothing. */
const LARGE = 128
/** What Windows gives light and dark text at 16 px, over the same letters
 * drawn large and scaled down. Measured in WebView2. */
const ON_WINDOWS = { light: 1.21, dark: 0.92 }
/** Pixels of stroke for each part of the weight missing. */
const STROKE = 1.1
const MOST = 0.4
/** A gap nobody sees is left alone. */
const LEAST = 0.05

/** The stroke that brings text of weight `drawn` to `wanted`, in pixels. */
export function strokeFor(drawn: number, wanted: number): number {
  const gap = wanted - drawn
  if (!(gap >= LEAST)) return 0
  return Math.min(MOST, Math.round(gap * STROKE * 100) / 100)
}

/** How much of the canvas the sample covers at `size`, scaled to 16 px. */
function ink(family: string, size: number, light: boolean): number {
  const scale = size / SIZE
  const canvas = document.createElement('canvas')
  canvas.width = 300 * scale
  canvas.height = 32 * scale
  const context = canvas.getContext('2d', { alpha: false, willReadFrequently: true })
  if (!context) return NaN
  context.fillStyle = light ? '#000' : '#fff'
  context.fillRect(0, 0, canvas.width, canvas.height)
  context.fillStyle = light ? '#fff' : '#000'
  context.font = `${size}px "${family}"`
  context.textBaseline = 'middle'
  context.fillText(SAMPLE, 4 * scale, canvas.height / 2)
  const { data } = context.getImageData(0, 0, canvas.width, canvas.height)
  let sum = 0
  for (let i = 1; i < data.length; i += 4) sum += data[i] as number
  const covered = light ? sum : (255 * data.length) / 4 - sum
  return covered / 255 / scale ** 2
}

/** Measures this system's text once and corrects what it lacks. */
export async function evenTextWeight() {
  const family = 'Atkinson Hyperlegible Next'
  await document.fonts.load(`${SIZE}px "${family}"`)
  const whole = ink(family, LARGE, true)
  const { style } = document.documentElement
  for (const [name, light] of [
    ['light', true],
    ['dark', false],
  ] as const) {
    const stroke = strokeFor(ink(family, SIZE, light) / whole, ON_WINDOWS[name])
    style.setProperty(`--stroke-${name}`, `${stroke}px`)
  }
}
