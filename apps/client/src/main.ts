// SPDX-License-Identifier: AGPL-3.0-or-later

// first: the web version's storage is its own path's before anything reads it
// (the web build keeps modules in this order, see vite.config.ts)
import './lib/webStorage'
import { brand } from '@app/brand'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { mount } from 'svelte'
import { setLocale, systemLocale } from './lib/i18n.svelte'
import { DESKTOP, HANDHELD, LINUX, PLATFORM, WEB } from './lib/platform'
import { prefs } from './lib/prefs.svelte'
import { followScrollbars } from './lib/scrollbars'
import { evenTextWeight } from './lib/textWeight'
import { followVisibleHeight } from './lib/uiSize'
import { isQuickWindow } from './lib/quickNote'
import { windowKind } from './lib/windows'
import { isScoped } from './lib/webScope'
import './styles/app.css'

// webStorage.ts ran first or the web version opens nothing: another path's
// settings, or its notes, must never be this page's
if (WEB && !(isScoped(localStorage) && isScoped(sessionStorage)))
  throw new Error('the web version started without its own storage')

document.title = brand.displayName
// for styles that only some systems need (the scrollbars on a computer)
document.documentElement.dataset.platform = PLATFORM
if (DESKTOP) followScrollbars()
if (LINUX) void evenTextWeight()
if (PLATFORM === 'web' && HANDHELD) followVisibleHeight()

// the language's texts are here before the first screen, never English first
await setLocale(prefs.language ?? systemLocale())

const target = document.getElementById('app')
if (!target) throw new Error('missing #app element in index.html')

// the desktop's other windows load the same page: #quick for the quick note,
// #file for a file opened with the app (file viewer), #note=<id> for a note of its own
// (desktop apps only: the phone and the web have one window). Each loads its
// own screen only.
const kind = DESKTOP ? windowKind() : { kind: 'main' as const }
export default DESKTOP && isQuickWindow()
  ? mount((await import('./QuickNote.svelte')).default, { target })
  : kind.kind === 'file'
    ? mount((await import('./fileViewer/FileWindow.svelte')).default, {
        target,
        props: { close: () => void getCurrentWindow().destroy() },
      })
    : kind.kind === 'note'
      ? mount((await import('./NoteWindow.svelte')).default, { target, props: { id: kind.id } })
      : mount((await import('./App.svelte')).default, { target })
