// SPDX-License-Identifier: AGPL-3.0-or-later
// The folders a note can go to, opened from its menu, its folder line or a
// swipe, and drawn by workspace/MoveTo.svelte.

import type { Id } from './backend'
import { overlay, type MenuItem } from './overlay.svelte'
import { t } from './i18n.svelte'

interface Moving {
  id: Id
  /** The folders it is in now: one, or several for a note from before. */
  tags: string[]
  /** Where the list opens, in window coordinates: under this point. */
  x: number
  y: number
  /** Opened by a finger: a sheet along the bottom. */
  sheet: boolean
}

class MoveTo {
  note: Moving | null = $state(null)

  open(note: { id: Id; tags: string[] }, x = 0, y = 0) {
    this.note = { id: note.id, tags: [...note.tags], x, y, sheet: overlay.byTouch }
  }

  close() {
    this.note = null
  }
}

export const moveTo = new MoveTo()

/** The item of a note's menu, its list opening where the menu was. */
export function moveItem(note: { id: Id; tags: string[] }, x = 0, y = 0): MenuItem {
  return { label: t('note.moveTo'), icon: 'move', run: () => moveTo.open(note, x, y) }
}
