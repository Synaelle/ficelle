// SPDX-License-Identifier: AGPL-3.0-or-later
// Display preferences of this device. They are not secret and are needed
// before the vault is unlocked (theme of the unlock screen), so they live in
// localStorage instead of the encrypted database.

import type { Mode } from '@app/ui/theme'
import type { NoteSort, Scope, UpdateChannel } from './backend'
import { isLocale, type Locale } from './i18n.svelte'
import { DEFAULT_SHORTCUTS, type ActionId } from './shortcuts'
import { HANDHELD, NIGHTLY, PHONE, WEB } from './platform'
import type { UiSize } from './uiSize'

/** What a typed -> may become, the first leaves it as typed. */
export const ARROW_CHOICES = ['', '→', '➔', '➞']

/** On a phone: Simple, a short list and a note with a few tools, or Advanced,
 * the whole app. */
export type PhoneMode = 'simple' | 'advanced'
export const PHONE_MODES: PhoneMode[] = ['simple', 'advanced']

export type LineSpacing = 'compact' | 'normal' | 'relaxed'
export const LINE_SPACINGS: LineSpacing[] = ['compact', 'normal', 'relaxed']
/** The line height of each, in notes and their Markdown. Relaxed is what
 * notes had before the choice came. */
export const LEADING: Record<LineSpacing, number> = { compact: 1.35, normal: 1.5, relaxed: 1.65 }

/** The fonts for the interface and the notes, and for code: the default
 * comes with the app, the others are downloaded (lib/chosenFonts.svelte.ts). */
export const TEXT_FONTS = ['default', 'ubuntu'] as const
export type TextFont = (typeof TEXT_FONTS)[number]
export const CODE_FONTS = ['default', 'jetbrainsMono'] as const
export type CodeFont = (typeof CODE_FONTS)[number]

export interface Prefs {
  /** Dark, or the light background chosen in Accessibility. */
  mode: Mode
  /** Dark mode on pure black, for OLED screens. */
  pureBlack: boolean
  /** Phones: a short vibration when a swipe on a note acts. */
  haptics: boolean
  /** null follows the system language. */
  language: Locale | null
  sort: NoteSort
  /** Overrides of the default key bindings. */
  shortcuts: Partial<Record<ActionId, string>>
  /** Size of text, buttons and spacing everywhere. */
  uiSize: UiSize
  phoneMode: PhoneMode
  /** OpenDyslexic everywhere, whatever the theme's fonts. */
  dyslexicFont: boolean
  /** Desktop shortcut that opens the quick note window from any app, null is off. */
  quickNoteShortcut: string | null
  /** Typing "- " or "1. " starts a list. */
  autoLists: boolean
  /** GitHub's `:name:` shortcodes become their emoji, typed or read. */
  emojiShortcodes: boolean
  /** What a typed -> becomes, the other typed arrows following (<- is ←,
   * => is ⇒); empty leaves them as typed. */
  arrow: string
  /** The browser's spell check in notes, desktop only. */
  spellcheck: boolean
  /** Room between the lines of a note, and between its paragraphs. */
  lineSpacing: LineSpacing
  /** How times read: as the system shows them, or always 24 or 12 hours. */
  clock: 'system' | '24' | '12'
  /** The open note stays first in the note list, whatever the sort. */
  openNoteFirst: boolean
  /** The note list's search looks only through the tag open, or the notes
   * with no tag, instead of every note. */
  scopedSearch: boolean
  /** A note left without a title takes its first attachment's name. */
  nameFromAttachment: boolean
  /** The app opens on the note that was open when it closed. */
  openLastNote: boolean
  /** Formatting buttons left out of the toolbar, by their icon
   * (editor/toolNames.ts); their shortcuts still work. */
  hiddenTools: string[]
  /** That note on this device, see openLastNote. */
  lastNote: string | null
  /** The list it was opened from: a tag, all notes, those with no tag. */
  lastScope: Scope | null
  /** Looks for new versions on its own. */
  updateChecks: boolean
  /** A system notification when an update is out. */
  updateNotifications: boolean
  /** Android: an update downloads on mobile data without asking first. */
  updatesOnMobileData: boolean
  /** Which update list the app follows. */
  channel: UpdateChannel
  /** The person chose a channel: a nightly install no longer follows Nightly by itself. */
  channelAsked: boolean
  /** The open note follows other devices' edits as they come in. */
  coediting: boolean
  /** The choices in syncedPrefs follow the person to the devices that also
   * have this on. Off, this device keeps its own. */
  syncSettings: boolean
  /** Lock an encrypted vault after this many idle minutes, 0 never. */
  autoLockMinutes: number
  /** Pane widths in px, set by dragging the dividers. */
  sidebarWidth: number
  listWidth: number
  /** The settings section last looked at on a computer, where they open. */
  settingsPage: string
  /** The tags and the list put away beside an open note. */
  sidesHidden: boolean
  /** A note's lines run the whole pane instead of stopping where they are
   * still easy to follow. */
  fullWidth: boolean
  /** This install's random id for feedback, made on first use. */
  feedbackInstall: string
  /** Dev and preview builds: the folder picked for issue reports on a
   * computer, null for the default. Phones keep theirs in the app (DevReports.kt). */
  reportFolder: string | null
  /** Linux: text drawn as thick as on Windows (App.svelte), experimental. */
  windowsText: boolean
  /** Every line of a note the same distance apart, like a notepad: no more
   * room between paragraphs and blocks than between lines. The nightlies
   * tried it as evenSpacing, off: that name is left behind, every install
   * saved its off without anyone choosing it. */
  evenLines: boolean
  /** The font of the interface and the notes. */
  font: TextFont
  /** The font of code. */
  codeFont: CodeFont
  /** Dev and preview builds: a report starts with a screenshot of the app. */
  reportScreenshot: boolean
  /** Dev and preview builds: act as a beta release, nothing downloaded
   * (lib/beta.svelte.ts, pretendRelease). */
  pretendBeta: boolean
  /** The welcome of a beta build was read, see resetBetaWelcome. */
  betaWelcomed: boolean
  /** The web version's welcome was read (lib/WebWelcome.svelte). */
  webWelcomed: boolean
}

export const DEFAULT_PREFS: Prefs = {
  mode: 'dark',
  pureBlack: false,
  haptics: false,
  language: null,
  sort: 'updatedDesc',
  shortcuts: {},
  uiSize: 'medium',
  phoneMode: 'advanced',
  dyslexicFont: false,
  quickNoteShortcut: null,
  autoLists: true,
  emojiShortcodes: true,
  arrow: '➔',
  spellcheck: false,
  lineSpacing: 'normal',
  clock: 'system',
  openNoteFirst: false,
  scopedSearch: false,
  nameFromAttachment: true,
  openLastNote: false,
  hiddenTools: [],
  lastNote: null,
  lastScope: null,
  updateChecks: true,
  updateNotifications: false,
  updatesOnMobileData: false,
  channel: 'stable',
  channelAsked: false,
  coediting: true,
  syncSettings: false,
  autoLockMinutes: 15,
  sidebarWidth: 220,
  listWidth: 320,
  settingsPage: 'appearance',
  sidesHidden: false,
  fullWidth: false,
  feedbackInstall: '',
  reportFolder: null,
  windowsText: false,
  evenLines: true,
  font: 'default',
  codeFont: 'default',
  reportScreenshot: true,
  pretendBeta: false,
  betaWelcomed: false,
  webWelcomed: false,
}

const STORAGE_KEY = 'prefs'
const SORTS: readonly NoteSort[] = ['folderAsc', 'updatedDesc', 'createdDesc', 'titleAsc']
const CHANNELS: readonly UpdateChannel[] = ['stable', 'nightly']

/** Shows or hides a formatting button, see hiddenTools. */
export function showTool(icon: string, on: boolean) {
  const others = prefs.hiddenTools.filter((hidden) => hidden !== icon)
  prefs.hiddenTools = on ? others : [...others, icon]
}

function load(): Prefs {
  try {
    const raw = localStorage.getItem(STORAGE_KEY)
    // trialFont: the nightlies tried fonts under that name, Ubuntu stays
    const saved = (raw ? JSON.parse(raw) : {}) as Partial<Prefs> & { trialFont?: string }
    const loaded: Prefs = { ...DEFAULT_PREFS, ...saved }
    if (saved.font === undefined && saved.trialFont === 'ubuntu') loaded.font = 'ubuntu'
    // a language removed since it was chosen goes back to the system's, so English
    if (loaded.language !== null && !isLocale(loaded.language)) loaded.language = null
    // from older versions: following the system is dark now, a custom arrow the default
    if (loaded.mode !== 'light') loaded.mode = 'dark'
    if (!ARROW_CHOICES.includes(loaded.arrow)) loaded.arrow = DEFAULT_PREFS.arrow
    if (!LINE_SPACINGS.includes(loaded.lineSpacing)) loaded.lineSpacing = DEFAULT_PREFS.lineSpacing
    // the small size phones had before
    if (HANDHELD && loaded.uiSize === 'small') loaded.uiSize = 'medium'
    if (!PHONE_MODES.includes(loaded.phoneMode)) loaded.phoneMode = DEFAULT_PREFS.phoneMode
    // a font removed since it was picked is the default again
    if (!TEXT_FONTS.includes(loaded.font)) loaded.font = DEFAULT_PREFS.font
    if (!CODE_FONTS.includes(loaded.codeFont)) loaded.codeFont = DEFAULT_PREFS.codeFont
    // a sort order this version does not know (a newer version's) breaks the list
    if (!SORTS.includes(loaded.sort)) loaded.sort = DEFAULT_PREFS.sort
    // a channel this version does not know (Beta, before betas ended) is Stable
    if (!CHANNELS.includes(loaded.channel)) loaded.channel = DEFAULT_PREFS.channel
    return loaded
  } catch {
    // storage can be unavailable (private mode) or hold broken json
    return { ...DEFAULT_PREFS }
  }
}

export const prefs: Prefs = $state(load())

// a setting changed in another window of the app (a note or a file window)
window.addEventListener('storage', (event) => {
  if (event.key === STORAGE_KEY) Object.assign(prefs, load())
})

/** Saves after any change. Call once from the root component. */
export function persistPrefs() {
  $effect(() => {
    const snapshot = JSON.stringify(prefs)
    try {
      localStorage.setItem(STORAGE_KEY, snapshot)
    } catch {
      // nothing to do, the preference stays for this session
    }
  })
}

/** What Experimental in Settings holds applies: in the apps, when this
 * build is a nightly or a test build (dev and preview), where that section
 * shows. The channel chosen does not count: a stable build following Nightly
 * stays stable until a nightly is installed. */
export const experimenting = () => !WEB && (NIGHTLY.test(__APP_VERSION__) || __APP_DEV_TOOLS__)

/** The phone shows the Simple mode. */
export const simpleMode = () => PHONE && prefs.phoneMode === 'simple'

export function shortcutFor(action: ActionId): string {
  return prefs.shortcuts[action] ?? DEFAULT_SHORTCUTS[action]
}
