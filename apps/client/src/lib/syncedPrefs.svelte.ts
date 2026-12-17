// SPDX-License-Identifier: AGPL-3.0-or-later
// The choices that follow the person to every device, on the devices where
// Same settings on every device is on (prefs.syncSettings). A change made
// here goes into the vault, which syncs it with the notes; one made on
// another device comes back from the vault and replaces the one here.
// Choices about this device (its language, sizes, lock, updates...) stay out.
import { backend } from './backend'
import { ARROW_CHOICES, DEFAULT_PREFS, prefs, type Prefs } from './prefs.svelte'
import { workspace } from './workspace.svelte'

/** The public choices: their names and values travel to other devices,
 * through the vault's synced_settings and the space document's settings
 * map, and other versions read them there. A rename or a new kind of value
 * must keep reading what an older device still sends, and an older device
 * drops a name or a value it does not know (isSynced, usable). Since 0.6.0
 * the list only grew, apart from tagMark, which 0.6.0 to 0.8.2 still send
 * and this version ignores.
 *
 * Every other key of Prefs is about this device and never leaves it:
 * pureBlack, language, uiSize, settingsPage, quickNoteShortcut, lineSpacing,
 * openLastNote, lastNote, lastScope, updateChecks, updateNotifications,
 * updatesOnMobileData, channel, channelAsked, syncSettings, autoLockMinutes,
 * sidebarWidth, listWidth, sidesHidden, fullWidth, feedbackInstall,
 * reportFolder, windowsText, evenLines, font, codeFont, reportScreenshot,
 * pretendBeta, betaWelcomed and webWelcomed. An older or newer version installed over this one still
 * reads them from localStorage, so a rename of one of those is handled in
 * load() in prefs.svelte.ts. */
export const SYNCED = [
  'mode',
  'sort',
  'openNoteFirst',
  'scopedSearch',
  'nameFromAttachment',
  'hiddenTools',
  'autoLists',
  'emojiShortcodes',
  'arrow',
  'clock',
  'dyslexicFont',
  'coediting',
  'shortcuts',
  'spellcheck',
  'haptics',
] as const satisfies readonly (keyof Prefs)[]

type Synced = (typeof SYNCED)[number]

const isSynced = (key: string): key is Synced => (SYNCED as readonly string[]).includes(key)

/** The values this version knows for the choices that are one of a few. */
const CHOICES: Partial<Record<Synced, readonly string[]>> = {
  mode: ['dark', 'light'],
  sort: ['folderAsc', 'updatedDesc', 'createdDesc', 'titleAsc'],
  arrow: ARROW_CHOICES,
  clock: ['system', '24', '12'],
}

/** A value this version can use: the default's kind, and one it knows when
 * the choice is one of a few. A newer version may send others. */
function usable(key: Synced, value: unknown): boolean {
  if (value === null || typeof value !== typeof DEFAULT_PREFS[key]) return false
  const choices = CHOICES[key]
  return !choices || choices.includes(value as string)
}

/** What the vault last said for each choice: a value equal to it came from
 * there and is not sent back. */
const known: Partial<Record<Synced, string>> = {}

/** Choices the editor is built with: changing one rebuilds the open editor,
 * which would take the caret out of a note being typed in. */
const EDITOR: readonly Synced[] = ['autoLists', 'emojiShortcodes', 'arrow', 'spellcheck']

/** Editor choices that came while the person was typing, put in place once
 * the caret leaves the note. */
let held: Partial<Record<Synced, unknown>> = {}

const typing = () => !!document.activeElement?.closest('.ProseMirror')

function putHeld() {
  Object.assign(prefs, held)
  held = {}
}

/** Takes the vault's choices in, those of every device. */
export async function takeSyncedPrefs() {
  if (!prefs.syncSettings) return
  const values = prefs as Record<Synced, unknown>
  const sortWas = prefs.sort
  for (const [key, raw] of await backend.syncedSettings()) {
    if (!isSynced(key)) continue
    const value: unknown = JSON.parse(raw)
    if (!usable(key, value)) continue
    known[key] = raw
    if (JSON.stringify(values[key]) === raw) continue
    if (EDITOR.includes(key) && typing()) {
      if (!Object.keys(held).length) document.addEventListener('focusout', putHeld, { once: true })
      held[key] = value
    } else values[key] = value
  }
  // the list is read sorted: a sort chosen elsewhere reads it again
  if (prefs.sort !== sortWas) await workspace.refreshNotes()
}

/** Turns syncing the choices on or off. On, the vault's choices come in
 * first: the other devices' win over what this one had. */
export function setSyncSettings(on: boolean) {
  prefs.syncSettings = on
  if (on) void takeSyncedPrefs()
}

/** Sends each choice changed here while the notes are open. Choices made
 * before stay on this device until changed again, so a device never pushes
 * what it had over what the others chose. Call from a component. */
export function sendSyncedPrefs() {
  let seen: Partial<Record<Synced, string>> | null = null
  $effect(() => {
    // off, nothing is sent, and turning it on sends nothing made meanwhile
    if (!prefs.syncSettings) return void (seen = null)
    const now: Partial<Record<Synced, string>> = {}
    for (const key of SYNCED) now[key] = JSON.stringify(prefs[key])
    if (seen) {
      for (const key of SYNCED) {
        const value = now[key]
        if (value !== undefined && value !== seen[key] && value !== known[key]) {
          known[key] = value
          void backend.setSyncedSetting(key, value)
        }
      }
    }
    seen = now
  })
}
