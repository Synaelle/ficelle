// SPDX-License-Identifier: AGPL-3.0-or-later
// What a note's row says, shared by the note list and the Simple mode's.

import { MATCH_END, MATCH_START } from './backend'
import { hour12 } from './clock.svelte'
import { currentLocale } from './i18n.svelte'

/** When a note changed: the hour today, the day this week, the date before. */
export function when(at: number): string {
  const date = new Date(at)
  const now = new Date()
  const locale = currentLocale()
  if (date.toDateString() === now.toDateString())
    // 13:42 and 09:05, but 1:42 PM: a 12-hour clock writes no leading zero
    return date.toLocaleTimeString(locale, {
      hour: hour12() ? 'numeric' : '2-digit',
      minute: '2-digit',
      hour12: hour12(),
    })
  if (now.getTime() - at < 6 * 86_400_000)
    return date.toLocaleDateString(locale, { weekday: 'short' })
  return date.toLocaleDateString(locale, { day: 'numeric', month: 'short' })
}

/** Splits a search snippet into plain and matched parts. */
export function parts(snippet: string) {
  return snippet.split(MATCH_START).flatMap((chunk, i) => {
    if (i === 0) return [{ text: chunk, hit: false }]
    const [hit = '', rest = ''] = chunk.split(MATCH_END)
    return [
      { text: hit, hit: true },
      { text: rest, hit: false },
    ]
  })
}
