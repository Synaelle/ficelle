// SPDX-License-Identifier: AGPL-3.0-or-later
// The recent errors and warnings kept for a report (lib/ErrorReport.svelte),
// and the cleaning of what could say something about the person's notes or
// computer.

/** Lines kept, the newest. */
export const MAX_LINES = 50

const lines: string[] = []
let capturing = false

function keep(level: string, args: unknown[]) {
  const text = args
    .map((a) => (a instanceof Error ? (a.stack ?? a.message) : String(a)))
    .join(' ')
    .slice(0, 500)
  lines.push(`${new Date().toISOString().slice(11, 19)} ${level}: ${text}`)
  if (lines.length > MAX_LINES) lines.shift()
}

/** The first places of an error's stack, after its message. */
function calls(error: unknown): string {
  if (!(error instanceof Error) || !error.stack) return ''
  const places = error.stack
    .split('\n')
    .slice(1, 4)
    .map((line) => line.trim().replace(/^at /, ''))
  return places.length ? ` (${places.join(' < ')})` : ''
}

/** Keeps the last errors and warnings in memory, never on disk. */
export function captureLogs() {
  if (capturing) return
  capturing = true
  for (const level of ['error', 'warn'] as const) {
    const original = console[level].bind(console)
    console[level] = (...args: unknown[]) => {
      keep(level, args)
      original(...args)
    }
  }
  // the column and the first calls: a built file is a few long lines, the
  // line alone does not say where
  window.addEventListener('error', (e) =>
    keep('error', [`${e.message} at ${e.filename}:${e.lineno}:${e.colno}${calls(e.error)}`]),
  )
  window.addEventListener('unhandledrejection', (e) =>
    keep('error', [`unhandled: ${String(e.reason)}${calls(e.reason)}`]),
  )
}

export const recentLogs = () => [...lines]

const escape = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')

/** Logs without the home folder's name, email addresses or note titles. */
export function scrub(text: string, titles: string[]): string {
  // a user folder's name may hold spaces ("Camille Durand"): it runs to the
  // next separator, or to the end of the line, more taken out rather than less
  let out = text
    .replace(/[A-Za-z]:[\\/]+Users[\\/]+[^\\/'"\n]+/gi, '~')
    .replace(/\/(home|Users)\/[^/'"\n]+/g, '~')
    .replace(/\/(data\/user\/\d+|data\/data)\/[^/\s'"]+/g, '~')
    .replace(/[\w.+-]+@[\w-]+\.[\w.-]+/g, '[email]')
  // longest first, a title inside another goes with it
  const known = [...new Set(titles.map((t) => t.trim()).filter((t) => t.length >= 3))].sort(
    (a, b) => b.length - a.length,
  )
  for (const title of known) out = out.replace(new RegExp(escape(title), 'gi'), '[title]')
  return out
}
