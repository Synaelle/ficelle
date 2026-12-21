// SPDX-License-Identifier: AGPL-3.0-or-later
// Smooth typing: the browser's caret is hidden and one drawn in its place
// glides along the line. Letters typed ahead of it stay covered until it
// reaches them, or it would trail behind the text. The browser's own caret
// comes back wherever this one has no place: with the setting off, while an
// input method composes, and when the system asks for less motion.

import { Extension } from '@tiptap/core'
import { Plugin, TextSelection } from '@tiptap/pm/state'
import type { EditorView } from '@tiptap/pm/view'
import { prefs } from '../../lib/prefs.svelte'
import { pageZoom } from '../../lib/uiSize'
import { step, type Spring } from '../spring'

const BLINK_MS = 530
/** A move longer than this part of the note's width is a jump. */
const FAR = 1 / 3

interface Place {
  x: number
  top: number
  height: number
}

class SmoothCaret {
  private readonly host: HTMLElement
  private readonly caret = document.createElement('div')
  private readonly cover = document.createElement('div')
  private readonly still = matchMedia('(prefers-reduced-motion: reduce)')
  private readonly resized = new ResizeObserver(() => this.follow(false))
  private readonly stops = new AbortController()
  private spring: Spring = { at: 0, speed: 0 }
  /** The place last drawn, null while the browser's caret shows. */
  private place: Place | null = null
  /** The colour behind the caret, null when it is no flat one. */
  private behind: string | null = null
  /** The box that scrolls the caret's line sideways, a table or code. */
  private scroller: HTMLElement | null = null
  private covering = false
  private frame = 0
  private last = 0
  private blink = 0
  private composing = false
  /** A letter is on its way into the text. */
  typed = false
  /** Which line the caret is on where one wraps: the end of the first (-1)
   * or the start of the second (1), the same place in the text. */
  private side: -1 | 1 = 1

  constructor(private readonly view: EditorView) {
    this.host = view.dom.parentElement as HTMLElement
    this.caret.className = 'smooth-caret'
    this.cover.className = 'smooth-caret-cover'
    for (const part of [this.cover, this.caret]) {
      part.hidden = true
      part.setAttribute('aria-hidden', 'true')
      this.host.append(part)
    }
    this.resized.observe(view.dom)

    const { signal } = this.stops
    const again = () => this.follow(false)
    const on = (target: EventTarget, names: string[], run: (event: Event) => void) => {
      for (const name of names) target.addEventListener(name, run, { signal, capture: true })
    }
    on(window, ['focus', 'blur'], again)
    on(document.fonts, ['loadingdone'], again)
    on(this.still, ['change'], again)
    on(this.host, ['scroll'], again)
    // the focus settles after its event
    on(view.dom, ['focus', 'blur'], () => queueMicrotask(again))
    on(view.dom, ['compositionstart'], () => {
      this.composing = true
      again()
    })
    on(view.dom, ['compositionend'], () => {
      this.composing = false
      again()
    })
    on(view.dom, ['keydown'], (event) => {
      this.side = (event as KeyboardEvent).key === 'End' ? -1 : 1
    })
    on(view.dom, ['mousedown', 'mouseup'], (event) => {
      this.side = this.sideAt((event as MouseEvent).clientY)
    })
  }

  update() {
    const typed = this.typed
    this.typed = false
    this.follow(true, typed)
  }

  destroy() {
    this.stops.abort()
    this.resized.disconnect()
    cancelAnimationFrame(this.frame)
    clearInterval(this.blink)
    this.host.classList.remove('smooth-typing')
    this.caret.remove()
    this.cover.remove()
  }

  /** The line of a wrapped place a click at `y` meant. */
  private sideAt(y: number): -1 | 1 {
    const { head } = this.view.state.selection
    return y < this.view.coordsAtPos(head, 1).top ? -1 : 1
  }

  /** Whether the note has a caret, and this one can stand in for it. */
  private stands(): boolean {
    const { selection } = this.view.state
    return (
      prefs.smoothTyping &&
      selection instanceof TextSelection &&
      selection.empty &&
      !this.composing &&
      !this.still.matches &&
      document.hasFocus() &&
      this.view.hasFocus()
    )
  }

  /** Where the caret goes, from the host's corner, null out of sight. */
  private measure(): Place | null {
    const { head } = this.view.state.selection
    const at = this.view.coordsAtPos(head, this.side)
    const clip = this.scroller?.getBoundingClientRect()
    if (clip && (at.left < clip.left - 1 || at.left > clip.right + 1)) return null
    const frame = this.host.getBoundingClientRect()
    // WebKit gives its boxes before the page's zoom, Chromium after it
    const zoomed = Math.abs(frame.width / this.host.offsetWidth - 1) > 0.01
    const zoom = zoomed ? pageZoom() : 1
    return {
      x: (at.left - frame.left) / zoom,
      top: (at.top - frame.top) / zoom,
      height: (at.bottom - at.top) / zoom,
    }
  }

  /** Finds what is around the caret: its scroller and the colour behind it. */
  private lookAround() {
    this.scroller = null
    this.behind = null
    const { node } = this.view.domAtPos(this.view.state.selection.head)
    let above: Element | null = node instanceof Element ? node : node.parentElement
    let colored = false
    for (; above; above = above.parentElement) {
      const style = getComputedStyle(above)
      if (
        !this.scroller &&
        above instanceof HTMLElement &&
        this.view.dom.contains(above) &&
        style.overflowX !== 'visible'
      )
        this.scroller = above
      const color = style.backgroundColor
      if (!colored && (color !== 'rgba(0, 0, 0, 0)' || style.backgroundImage !== 'none')) {
        colored = true
        // a see-through colour is mixed with what is under it: no cover
        const flat = /^rgb\(/.test(color) && style.backgroundImage === 'none'
        this.behind = flat ? color : null
      }
    }
  }

  /** Goes to the caret's place: along the line when it `glides`, letters just
   * `typed` covered on the way, at once when the page moved under it. */
  private follow(glides: boolean, typed = false) {
    if (this.view.isDestroyed) return
    if (!this.stands()) return this.leave()
    this.lookAround()
    const to = this.measure()
    if (!to) {
      this.leave()
      // out of sight in its scroller: the browser clips its own caret
      return
    }
    const from = this.place
    const gliding = this.frame !== 0
    // a resize or a scroll while it glides: the next frame measures again
    if (!glides && gliding) return
    const sameLine = !!from && Math.abs(from.top - to.top) < to.height / 2
    const far = Math.abs(this.spring.at - to.x) > this.host.clientWidth * FAR
    if (!glides || !sameLine || far) this.rest(to)
    else if (this.spring.at !== to.x) {
      this.covering = typed && to.x > this.spring.at && this.behind !== null
      if (!gliding) {
        this.last = performance.now()
        this.frame = requestAnimationFrame(this.tick)
      }
      this.draw(to)
    } else this.draw(to)
    if (glides || !from) this.show()
  }

  private readonly tick = (now: number) => {
    this.frame = 0
    // measured on every frame: marks shown or hidden and pictures loading
    // move the line while the caret is on its way
    const to = this.stands() ? this.measure() : null
    if (!to) return this.leave()
    if (this.place && Math.abs(this.place.top - to.top) >= to.height / 2) return this.rest(to)
    this.spring = step(this.spring, to.x, (now - this.last) / 1000)
    this.last = Math.max(now, this.last)
    if (this.spring.at === to.x) return this.rest(to)
    this.draw(to)
    this.frame = requestAnimationFrame(this.tick)
  }

  /** At its place, moving no more. */
  private rest(to: Place) {
    cancelAnimationFrame(this.frame)
    this.frame = 0
    this.covering = false
    this.spring = { at: to.x, speed: 0 }
    this.draw(to)
  }

  private draw(to: Place) {
    this.place = to
    this.host.classList.add('smooth-typing')
    this.caret.hidden = false
    this.caret.style.height = `${to.height}px`
    this.caret.style.transform = `translate(${this.spring.at}px, ${to.top}px)`
    this.cover.hidden = !this.covering
    if (!this.covering || !this.behind) return
    this.cover.style.background = this.behind
    this.cover.style.height = `${to.height}px`
    this.cover.style.width = `${Math.max(0, to.x - this.spring.at)}px`
    this.cover.style.transform = `translate(${this.spring.at}px, ${to.top}px)`
  }

  /** Shows the caret and starts its blink over. A timer, not an animation:
   * WebKitGTK would draw the page at every frame for one. */
  private show() {
    clearInterval(this.blink)
    this.caret.style.visibility = ''
    this.blink = window.setInterval(() => {
      this.caret.style.visibility = this.caret.style.visibility ? '' : 'hidden'
    }, BLINK_MS)
  }

  /** Hands over to the browser's caret. */
  private leave() {
    cancelAnimationFrame(this.frame)
    this.frame = 0
    clearInterval(this.blink)
    this.place = null
    this.covering = false
    this.host.classList.remove('smooth-typing')
    this.caret.hidden = true
    this.cover.hidden = true
  }
}

export const SmoothTyping = Extension.create({
  name: 'smoothTyping',
  addProseMirrorPlugins() {
    let caret: SmoothCaret | null = null
    return [
      new Plugin({
        view: (view) => (caret = new SmoothCaret(view)),
        props: {
          handleTextInput: () => {
            if (caret) caret.typed = true
            return false
          },
        },
      }),
    ]
  },
})
