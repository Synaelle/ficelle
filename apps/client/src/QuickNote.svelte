<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- The desktop quick note window: a title, some text, Ctrl+Enter saves into
     the notes of the main window, Esc closes and keeps what was typed. Shares the display preferences
     of the main window but none of its screens. -->
<script lang="ts">
  import { brand } from '@app/brand'
  import { getCurrentWindow } from '@tauri-apps/api/window'
  import { onDestroy, onMount } from 'svelte'
  import { backend } from './lib/backend'
  import { applyDyslexicFont } from './lib/dyslexicFont'
  import { applyChosenFonts } from './lib/chosenFonts.svelte'
  import { setLocale, systemLocale, t } from './lib/i18n.svelte'
  import { prefs } from './lib/prefs.svelte'
  import { announceSaved } from './lib/quickNote'
  import { displayBinding } from './lib/shortcuts'
  import { applyTheme } from './lib/theme.svelte'
  import { applyMotion } from './lib/motion.svelte'
  import { applyUiSize } from './lib/uiSize'
  import { errorKind, shownError, type ShownError } from './lib/errors'
  import ErrorText from './lib/ErrorText.svelte'

  applyTheme(() => backend.systemClock24h())
  $effect(() => void setLocale(prefs.language ?? systemLocale()))
  applyMotion()
  $effect(() => applyUiSize(prefs.uiSize))
  $effect(() => applyDyslexicFont(prefs.dyslexicFont))
  applyChosenFonts()

  let title = $state('')
  let body = $state('')
  let busy = $state(false)
  let problem: ShownError | string = $state('')
  let bodyField: HTMLTextAreaElement | undefined = $state()

  const empty = $derived(!title.trim() && !body.trim())

  onMount(async () => {
    document.title = t('quick.title')
    try {
      const status = await backend.vaultStatus()
      if (!status.unlocked) problem = t('quick.locked', { app: brand.displayName })
    } finally {
      // the window waited hidden for the page, it shows now, already drawn
      await backend.quickWindowReady(t('quick.title'))
    }
    if (!problem) bodyField?.focus()
  })
  // the window comes forward after the page is ready, and again each time
  // the shortcut brings it back: the text takes the keys then
  const toText = () => {
    if (!problem) bodyField?.focus()
  }
  window.addEventListener('focus', toText)
  onDestroy(() => window.removeEventListener('focus', toText))

  async function save() {
    if (empty || busy) return
    busy = true
    try {
      await backend.createNote({ title: title.trim(), body: body.trim() })
      title = ''
      body = ''
      await announceSaved()
      await getCurrentWindow().close()
    } catch (err) {
      problem =
        errorKind(err) === 'locked'
          ? t('quick.locked', { app: brand.displayName })
          : shownError(err, 'QUICK')
    } finally {
      busy = false
    }
  }

  // Esc and the window's own close never throw typing away: it is saved
  // first, and the window stays open with the reason when it cannot be
  const stopClose = getCurrentWindow().onCloseRequested(async (event) => {
    if (empty) return
    event.preventDefault()
    await save()
  })
  onDestroy(() => void stopClose.then((stop) => stop()))

  function onkeydown(event: KeyboardEvent) {
    if (event.key === 'Escape') void getCurrentWindow().close()
    else if (event.key === 'Enter' && (event.ctrlKey || event.metaKey)) {
      event.preventDefault()
      void save()
    }
  }
</script>

<svelte:window {onkeydown} />

<main>
  <h1 class="visually-hidden">{t('quick.title')}</h1>
  <input
    class="title"
    placeholder={t('quick.titlePlaceholder')}
    aria-label={t('note.title')}
    bind:value={title}
  />
  <textarea
    placeholder={t('quick.bodyPlaceholder')}
    aria-label={t('quick.title')}
    bind:value={body}
    bind:this={bodyField}></textarea>
  {#if problem}<p class="problem" role="alert"><ErrorText error={problem} /></p>{/if}
  <footer>
    <span class="muted">{t('quick.hint', { keys: displayBinding('Mod+Enter') })}</span>
    <button class="btn primary" disabled={empty || busy} onclick={save}>{t('quick.save')}</button>
  </footer>
</main>

<style>
  main {
    height: 100%;
    display: grid;
    grid-template-rows: auto 1fr auto auto;
    gap: var(--space-2);
    padding: var(--space-3);
  }
  .title {
    border: 0;
    background: none;
    font-size: var(--title-dialog);
    font-weight: 600;
    outline: none;
  }
  .title:focus-visible {
    box-shadow: inset 0 -2px 0 var(--color-accent);
  }
  textarea {
    resize: none;
    border: 0;
    background: none;
    font-family: var(--font-editor);
    line-height: 1.5;
    outline: none;
  }
  .problem {
    margin: 0;
    color: var(--color-warning);
  }
  footer {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
  }
  footer .muted {
    font-size: 12px;
  }
</style>
