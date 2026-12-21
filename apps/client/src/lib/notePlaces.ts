// SPDX-License-Identifier: AGPL-3.0-or-later
// Where each long note was left, so it opens there again. Kept on this
// device only, for the notes read last.

const STORAGE_KEY = 'notePlaces'
const MOST = 100
/** Less than a few lines down is the top. */
const TOP = 80

function load(): Map<string, number> {
  try {
    const kept: unknown = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? '[]')
    return new Map(Array.isArray(kept) ? (kept as [string, number][]) : [])
  } catch {
    // written by hand or by another version: every note opens at its top
    return new Map()
  }
}

/** How far down note `id` was left, in pixels, 0 at its top. */
export const placeOf = (id: string): number => load().get(id) ?? 0

/** Note `id` is now `top` pixels down. Read again each time: another window
 * may have written since. */
export function keepPlace(id: string, top: number) {
  const places = load()
  places.delete(id)
  if (top >= TOP) places.set(id, Math.round(top))
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify([...places].slice(-MOST)))
  } catch {
    // a full storage: the place is forgotten, nothing else
  }
}
