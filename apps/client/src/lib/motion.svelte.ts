// SPDX-License-Identifier: AGPL-3.0-or-later
// How things move on a computer: what opens arrives on a light spring from
// where it was asked for, what closes only fades, faster. Transforms and
// opacity, played by the browser itself. The Animations setting turns off all
// of it, every other animation of the app too (data-motion, styles/app.css),
// and so does the system's own "reduce motion". Phones keep what they had.

import { flip, type AnimationConfig } from 'svelte/animate'
import { cubicOut } from 'svelte/easing'
import { MediaQuery } from 'svelte/reactivity'
import { slide, type TransitionConfig } from 'svelte/transition'
import { TOUCH } from './platform'
import { prefs } from './prefs.svelte'

const reduced = new MediaQuery('(prefers-reduced-motion: reduce)')

/** Nothing moves: the setting is off, or the system asks for it. */
export const still = () => !prefs.animations || reduced.current
const lively = () => !still() && !TOUCH

const DAMPING = 0.78
/** How far the spring decays by the end: settled, no jump on the last frame. */
const DECAY = 6.2

/** A spring from 0 to 1 that passes its end by 2%. */
export function spring(t: number): number {
  const wave = (DECAY / DAMPING) * Math.sqrt(1 - DAMPING ** 2)
  return 1 - Math.exp(-DECAY * t) * (Math.cos(wave * t) + (DECAY / wave) * Math.sin(wave * t))
}

const STEPS = Array.from({ length: 21 }, (_, i) => spring(i / 20))

/** Keeps the page told of the setting. Call once from the root component. */
export function applyMotion() {
  $effect(() => {
    const root = document.documentElement
    if (still()) root.dataset.motion = 'off'
    else if (lively()) root.dataset.motion = 'on'
    else delete root.dataset.motion
    root.style.setProperty(
      '--ease-spring',
      `linear(${STEPS.map((step) => step.toFixed(4)).join(', ')})`,
    )
  })
}

function play(node: Element, duration: number, frame: (at: number) => Keyframe) {
  if (lively()) node.animate(STEPS.map(frame), { duration })
}

/** A menu grows out of the point it was opened from, `x` and `y` from its
 * corner. Called once it is placed: a scaled menu measures wrong. */
export function popFrom(node: HTMLElement, x: number, y: number) {
  node.style.transformOrigin = `${x}px ${y}px`
  play(node, 220, (at) => ({
    opacity: Math.min(1, at * 1.6),
    transform: `scale(${0.9 + at / 10})`,
  }))
}

/** A page takes the place of another one in the same window. */
export function turnTo(node: HTMLElement) {
  play(node, 240, (at) => ({ opacity: at, transform: `translateY(${(1 - at) * 8}px)` }))
}

/** A row goes from where it was, `from` px away, to its new place. */
export function glide(node: HTMLElement, from: number) {
  play(node, 300, (at) => ({ transform: `translateY(${(1 - at) * from}px)` }))
}

/** A row that was not there. */
export function appear(node: HTMLElement) {
  play(node, 260, (at) => ({ opacity: Math.min(1, at), transform: `scale(${0.96 + at * 0.04})` }))
}

/** A message comes in from the side it sits on. */
export const arrive: (node: Element) => TransitionConfig = () => ({
  duration: lively() ? 320 : 0,
  easing: spring,
  css: (t) => `opacity: ${Math.min(1, t * 1.5)}; transform: translateX(${(1 - t) * 32}px)`,
})

/** What closes only fades. */
export const leave: (node: Element) => TransitionConfig = () => ({
  duration: lively() ? 90 : 0,
  css: (t) => `opacity: ${t}`,
})

/** What a folder holds, opening and closing under it. */
export const unfold = (node: Element): TransitionConfig =>
  slide(node, { duration: lively() ? 180 : 0, easing: cubicOut })

/** The messages left close the gap of one that went. */
export const closeGap = (node: Element, moved: { from: DOMRect; to: DOMRect }): AnimationConfig =>
  flip(node, moved, { duration: lively() ? 240 : 0, easing: spring })
