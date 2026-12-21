// SPDX-License-Identifier: AGPL-3.0-or-later
// The web version keeps the notes in the browser, which can lose them: it
// asks the browser to keep them.

/** Asks the browser to keep the notes when it does not yet. Asked each time
 * the notes open: Chromium says no to a site it does not know well yet, and
 * yes later once the site is used often or installed. */
export async function askToKeep() {
  if (await navigator.storage?.persisted?.()) return
  await navigator.storage?.persist?.()
}
