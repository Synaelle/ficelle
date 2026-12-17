// SPDX-License-Identifier: AGPL-3.0-or-later
// What a list says of a note, shared by the note list, the Simple mode's and
// what else names notes.

import { MATCH_END, MATCH_START } from './backend'
import { hour12 } from './clock.svelte'
import { currentLocale, t } from './i18n.svelte'

/** What a note is called: its title, or the first line of its text. */
export const noteName = (note: { title: string; firstLine?: string }): string =>
  note.title.trim() || note.firstLine || t('note.untitled')

/** The line under its name. A note called by its only line has nothing more
 * to show, which is not the same as no text. */
export const noteLine = (note: { firstLine: string; snippet: string }): string =>
  note.snippet.trim() || (note.firstLine ? '' : t('list.noText'))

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
