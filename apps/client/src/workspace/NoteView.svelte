<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- The open note: title, tags, editor, backlinks. -->
<script lang="ts">
  import { tick, untrack } from 'svelte'
  import NoteFiles from './NoteFiles.svelte'
  import RawView from './RawView.svelte'
  import FindBar from './FindBar.svelte'
  import { findAll, nearest } from '../editor/findText'
  import { hour12 } from '../lib/clock.svelte'
  import Editor from '../editor/Editor.svelte'
  import Toolbar from '../editor/Toolbar.svelte'
  import ConflictBanner from './ConflictBanner.svelte'
  import { onBack } from '../lib/back'
  import { modal } from '../lib/modal'
  import { backend, type NoteSummary, type NoteVersion } from '../lib/backend'
  import { keepCaret } from '../lib/caret'
  import { currentLocale, t } from '../lib/i18n.svelte'
  import Icon from '../lib/icons/Icon.svelte'
  import { tagItems } from '../lib/noteMenu'
  import { noteName } from '../lib/noteRow'
  import { tagLabel, tagShort } from '../lib/tagMark.svelte'
  import { overlay, SEPARATOR } from '../lib/overlay.svelte'
  import Knot from '@app/ui/Knot.svelte'
  import { prefs, shortcutFor } from '../lib/prefs.svelte'
  import { bindingOf, displayBinding } from '../lib/shortcuts'
  import type { MenuItem } from '../lib/overlay.svelte'
  import { HANDHELD, PHONE, TOUCH } from '../lib/platform'
  import { noteWindowsSupported, windowKind } from '../lib/windows'
  import { workspace } from '../lib/workspace.svelte'

  let { narrow }: { narrow: boolean } = $props()

  const note = $derived(workspace.current)

  /** On a computer the tools and the note's own buttons share one bar, so
   * the text starts higher. A finger has the tools by its keyboard, a tablet
   * the two views as tabs, a phone the Markdown in the note's menu. */
  const oneBar = !TOUCH
  /** The main window beside its tags and list, which can be put away. */
  const hasSides = $derived(!narrow && windowKind().kind === 'main')
  const sidesLabel = $derived(prefs.sidesHidden ? t('note.showSides') : t('note.hideSides'))

  /** Keys the editor has not passed on yet: already not saved. */
  let typing = $state(false)
  const saving = $derived(workspace.dirty || typing)

  /** "Saved" shows for a moment after a save, then fades: it is the usual state. */
  let justSaved = $state(false)
  $effect(() => {
    if (saving) {
      justSaved = true
      return
    }
    const timer = setTimeout(() => (justSaved = false), 2000)
    return () => clearTimeout(timer)
  })

  /** The editor is made again when one of its settings changes or the note
   * syncs: the same note keeps its place, another one starts at the top. */
  const editorKey = $derived(
    note
      ? `${note.id}:${prefs.autoLists}:${prefs.emojiShortcodes}:${prefs.arrow}:${prefs.spellcheck}:${workspace.revision}`
      : '',
  )
  let scroller: HTMLDivElement | undefined = $state()
  /** The article's height while the new editor fills in, so the page does not
   * shrink under the place. */
  let hold = $state(0)
  let keyed = untrack(() => editorKey)
  $effect.pre(() => {
    const next = editorKey
    const box = scroller
    if (next === keyed) return
    const same = !!box && next.split(':')[0] === keyed.split(':')[0]
    keyed = next
    if (!same || !box) return
    const top = box.scrollTop
    const height = box.scrollHeight
    hold = box.querySelector('article')?.offsetHeight ?? 0
    const until = performance.now() + 2000
    // the editor makes itself after its files are read: wait for its height
    const keep = () => {
      box.scrollTop = top
      const filled = box.querySelector('.ProseMirror') && box.scrollHeight >= height - 1
      if (!filled && performance.now() < until) return void requestAnimationFrame(keep)
      hold = 0
      box.scrollTop = top
    }
    requestAnimationFrame(keep)
  })
  // A mouse selecting text past the top or bottom of the note scrolls it,
  // faster the further the pointer goes: the web view's own scrolling there
  // crawls on Linux. A finger selects with the system's handles instead.
  $effect(() => {
    const box = scroller
    if (!box) return
    let pointerY: number | null = null
    let frame = 0
    const EDGE = 24
    const step = () => {
      frame = 0
      if (pointerY === null) return
      const area = box.getBoundingClientRect()
      const past =
        pointerY < area.top + EDGE
          ? pointerY - (area.top + EDGE)
          : pointerY > area.bottom - EDGE
            ? pointerY - (area.bottom - EDGE)
            : 0
      if (past === 0) return
      box.scrollTop += Math.sign(past) * Math.min(48, 2 + Math.abs(past) / 2)
      frame = requestAnimationFrame(step)
    }
    const move = (e: PointerEvent) => {
      pointerY = e.clientY
      if (!frame) frame = requestAnimationFrame(step)
    }
    const stop = () => {
      pointerY = null
      window.removeEventListener('pointermove', move)
      window.removeEventListener('pointerup', stop)
    }
    const start = (e: PointerEvent) => {
      if (e.pointerType !== 'mouse' || e.button !== 0) return
      if (!(e.target as HTMLElement).closest('.ProseMirror, textarea')) return
      window.addEventListener('pointermove', move)
      window.addEventListener('pointerup', stop)
    }
    box.addEventListener('pointerdown', start)
    return () => {
      stop()
      cancelAnimationFrame(frame)
      box.removeEventListener('pointerdown', start)
    }
  })
  let backlinks: NoteSummary[] = $state([])
  let versions: NoteVersion[] | null = $state(null)
  const historyShown = $derived(versions !== null)
  $effect(() => {
    if (historyShown) return onBack(() => (versions = null))
  })
  // after a link, back walks the notes it came through before the list
  const linked = $derived(workspace.trail.length > 0)
  $effect(() => {
    if (linked) return onBack(() => void workspace.back())
  })
  let source = $state(false)
  /** The open editor, for the attachments list to add, mention and remove files. */
  let editorRef: Editor | undefined = $state()
  const formatting = $derived(editorRef?.formatting())
  /** A phone keyboard has no undo key: there is a button while there is
   * something to undo. */
  const undoable = $derived.by(() => {
    if (!PHONE || source || !formatting?.editor) return false
    void formatting.tick
    return formatting.editor.can().undo()
  })
  let filesRef: NoteFiles | undefined = $state()
  let sourceArea: HTMLTextAreaElement | undefined = $state()
  let tagDraft = $state('')
  /** Tags offered while typing one, less those the note has. */
  const tagChoices = $derived(workspace.tags.filter((o) => !note?.tags.includes(o.name)))
  let titleInput: HTMLInputElement | undefined = $state()

  // a title from another device: the caret stays on the same words
  $effect.pre(() => {
    const title = note?.title
    const restore = titleInput && title !== undefined ? keepCaret(titleInput, title) : undefined
    if (restore) void tick().then(restore)
  })

  // a note just made: the caret in its title, ready to type, once the view
  // takes typing again
  $effect(() => {
    if (!note || !titleInput || workspace.making || workspace.fresh !== note.id) return
    // a phone writes the text first, its editor takes the caret
    if (PHONE) return
    workspace.fresh = null
    titleInput.focus()
  })

  /** The find bar is open over the note. */
  let finding = $state(false)
  let findQuery = $state('')
  /** Bumped to put the typing in the find bar. */
  let findFocus = $state(0)
  /** What the formatted view found, as it says. */
  let editorFound = $state({ count: 0, current: -1 })
  /** The match shown in the Raw view, which finds here in the Markdown. */
  let rawCurrent = $state(-1)
  const rawFound = $derived(finding && source && note ? findAll(note.body, findQuery) : [])
  const found = $derived(
    source
      ? { count: rawFound.length, current: Math.min(rawCurrent, rawFound.length - 1) }
      : editorFound,
  )

  function openFind() {
    finding = true
    findFocus += 1
  }

  /** The match shown scrolled to the middle of the note, unless it is well
   * inside it already. At once, as a page's own find jumps. */
  async function reveal() {
    await tick()
    const match = scroller?.querySelector('.find-current')
    const box = scroller?.getBoundingClientRect()
    if (!match || !box) return
    const at = match.getBoundingClientRect()
    const margin = Math.min(96, box.height / 4)
    if (at.top < box.top + margin || at.bottom > box.bottom - margin)
      match.scrollIntoView({ block: 'center' })
  }

  // new words, or the other view: the match shown is the first after the caret
  $effect(() => {
    if (!finding) return
    void findQuery
    void source
    untrack(() => {
      if (source) rawCurrent = nearest(rawFound, sourceArea?.selectionStart ?? 0)
      void reveal()
    })
  })

  function stepFind(by: 1 | -1) {
    if (found.count === 0) return
    if (source) rawCurrent = (found.current + by + found.count) % found.count
    else editorRef?.findStep(by)
    void reveal()
  }

  /** Closes the bar, the caret on the match it was on. */
  function closeFind() {
    const match = rawFound[found.current]
    finding = false
    if (!source) return editorRef?.findEnd()
    sourceArea?.focus()
    if (match) sourceArea?.setSelectionRange(match.from, match.to)
  }

  function findShortcut(event: KeyboardEvent) {
    if (!note || bindingOf(event) !== shortcutFor('findInNote')) return
    event.preventDefault()
    openFind()
  }

  $effect(() => {
    const id = note?.id
    source = false
    finding = false
    versions = null
    backlinks = []
    if (id) void backend.backlinks(id).then((list) => (backlinks = list))
  })

  function addTag(event: SubmitEvent) {
    event.preventDefault()
    if (!note || !tagDraft.trim()) return
    void workspace.setTags([...note.tags, tagDraft])
    tagDraft = ''
  }

  function tagMenu(button: HTMLElement, tag: string) {
    const items: MenuItem[] = [
      {
        label: t('note.removeTag', { tag }),
        icon: 'close',
        run: () => note && void workspace.setTags(note.tags.filter((x) => x !== tag)),
      },
    ]
    if (overlay.byTouch) overlay.openSheet(items)
    else overlay.openMenuBelow(button, items)
  }

  async function showHistory() {
    // a version with neither title nor text, as a note is the moment it is
    // made, is nothing to go back to
    if (note)
      versions = (await backend.listVersions(note.id)).filter(
        (v) => v.title.trim() || v.body.trim(),
      )
  }

  /** The More button stays marked while its menu is open. */
  let menuOpen = $state(false)
  $effect(() => {
    if (!overlay.menu) menuOpen = false
  })

  function noteMenu(button: HTMLElement) {
    if (!note) return
    const id = note.id
    const trash: MenuItem = {
      label: t('note.trash'),
      icon: 'trash',
      danger: true,
      run: () => void workspace.trash(id),
    }
    const tags: MenuItem = {
      label: t('note.tags'),
      icon: 'tag',
      disabled: workspace.tags.length === 0,
      items: tagItems(id, note.tags),
    }
    const find: MenuItem = { label: t('find.label'), icon: 'search', run: openFind }
    const history: MenuItem = {
      label: t('note.history'),
      icon: 'history',
      run: () => void showHistory(),
    }
    const copies: MenuItem[] = [
      { label: t('note.duplicate'), icon: 'copy', run: () => void workspace.duplicate(id) },
      { label: t('note.exportMarkdown'), icon: 'export', run: () => void workspace.exportNote(id) },
    ]
    if (PHONE) {
      const { pinned } = note
      overlay.openSheet([
        {
          label: pinned ? t('note.unpin') : t('note.pin'),
          icon: 'pin',
          run: () => void workspace.togglePin(id, !pinned),
        },
        tags,
        { label: t('files.attach'), icon: 'attachment', run: () => filesRef?.pick() },
        SEPARATOR,
        find,
        history,
        { label: t('note.raw'), icon: 'code', checked: source, run: () => (source = !source) },
        SEPARATOR,
        ...copies,
        SEPARATOR,
        trash,
      ])
      menuOpen = true
      return
    }
    const items: MenuItem[] = [
      ...(noteWindowsSupported && windowKind().kind === 'main'
        ? [
            {
              label: t('menu.openInWindow'),
              icon: 'window' as const,
              run: () => void workspace.openInWindow(id),
            },
            SEPARATOR,
          ]
        : []),
      find,
      history,
      ...copies,
      tags,
      SEPARATOR,
      trash,
    ]
    // a finger gets the sheet a long touch opens, a mouse the menu under ⋯
    if (overlay.byTouch) overlay.openSheet(items)
    else overlay.openMenuBelow(button, items)
    menuOpen = true
  }

  async function restore(version: NoteVersion) {
    const yes = await overlay.ask(t('note.restoreConfirm', { when: stamp(version.createdAt) }), {
      confirmLabel: t('note.restore'),
    })
    if (!yes) return
    await workspace.flush()
    workspace.replace(await backend.restoreVersion(version.id))
    versions = null
    await workspace.refreshNotes()
  }

  /** The start of a version's text, for telling entries apart: the
   * markdown marks and the title line left out. */
  function opening(version: NoteVersion): string {
    const lines = version.body.split('\n').map((line) => line.trim())
    if (lines[0]?.replace(/^#+\s*/, '') === version.title.trim()) lines.shift()
    const text = lines
      .join(' ')
      .replace(/[#>*_`~[\]()|-]+/g, ' ')
      .replace(/\s+/g, ' ')
      .trim()
    return text.length > 120 ? `${text.slice(0, 120)}…` : text
  }

  const stamp = (at: number) =>
    new Date(at).toLocaleString(currentLocale(), {
      dateStyle: 'medium',
      timeStyle: 'short',
      hour12: hour12(),
    })
</script>

<svelte:window onkeydown={findShortcut} />

<section
  class="view"
  class:narrow
  class:phone={PHONE}
  class:full={prefs.fullWidth}
  aria-label={t('note.label')}
  inert={workspace.making}
>
  {#if note}
    <header class:one-bar={oneBar}>
      {#if narrow}
        <button
          class="icon-btn"
          aria-label={t('common.back')}
          title={t('common.back')}
          onclick={() => workspace.open(null)}
        >
          <Icon name="back" />
        </button>
      {:else if linked}
        <button
          class="icon-btn"
          aria-label={t('note.backToLinked')}
          title={`${t('note.backToLinked')} (${displayBinding(shortcutFor('back'))})`}
          onclick={() => workspace.back()}
        >
          <Icon name="back" />
        </button>
      {/if}
      {#if hasSides}
        <button
          class="icon-btn"
          aria-label={sidesLabel}
          title={`${sidesLabel} (${displayBinding(shortcutFor('sides'))})`}
          onclick={() => (prefs.sidesHidden = !prefs.sidesHidden)}
        >
          <Icon name="sidebar" />
        </button>
      {/if}
      {#if oneBar && !source}
        <Toolbar
          inBar
          editor={formatting?.editor}
          tick={formatting?.tick ?? 0}
          onlink={() => editorRef?.addLink()}
          onimage={() => editorRef?.pickImages()}
        />
      {:else}
        <span class="where"></span>
      {/if}
      <!-- a small mark instead of words that would flash with every pause in
           typing: a breathing dot while saving, a check once saved. Only a
           failure is said aloud, saving itself is not worth a word -->
      <span
        class="saved muted"
        class:bad={workspace.unsaved}
        class:quiet={!workspace.unsaved && !saving && !justSaved}
        title={workspace.unsaved ? undefined : saving ? t('note.saving') : t('note.saved')}
      >
        {#if workspace.unsaved}
          <span role="alert">{t('note.notSaved')}</span>
        {:else}
          <span class="mark" class:done={!saving} aria-hidden="true">
            <Icon name="check" size={12} />
          </span>
        {/if}
      </span>
      {#if oneBar}
        <button class="raw" aria-pressed={source} onclick={() => (source = !source)}>
          <Icon name="code" size={16} />
          {t('note.raw')}
        </button>
      {/if}
      {#if undoable}
        <button
          class="icon-btn"
          aria-label={t('editor.undo')}
          title={t('editor.undo')}
          onpointerdown={(e) => e.preventDefault()}
          onclick={() => formatting?.editor?.chain().focus().undo().run()}
        >
          <Icon name="undo" />
        </button>
      {/if}
      {#if !PHONE}
        <button
          class="icon-btn"
          aria-label={note.pinned ? t('note.unpin') : t('note.pin')}
          title={note.pinned ? t('note.unpin') : t('note.pin')}
          aria-pressed={note.pinned}
          onclick={() => note && workspace.togglePin(note.id, !note.pinned)}
        >
          <Icon name="pin" />
        </button>
      {/if}
      <button
        class="icon-btn"
        aria-label={t('note.options')}
        title={t('note.options')}
        aria-haspopup="menu"
        aria-expanded={menuOpen}
        onclick={(e) => noteMenu(e.currentTarget)}
      >
        <Icon name="more" />
      </button>
    </header>

    {#if finding}
      <FindBar
        bind:query={findQuery}
        count={found.count}
        current={found.current}
        focus={findFocus}
        onstep={stepFind}
        onclose={closeFind}
      />
    {/if}

    <!-- files dropped beside or under the text, which the editor leaves:
         the page gets them where the window does not take drops (Windows) -->
    <div
      class="scroll"
      bind:this={scroller}
      style:overflow-anchor={hold ? 'none' : null}
      role="presentation"
      ondrop={(e) => {
        const files = [...(e.dataTransfer?.files ?? [])]
        if (e.defaultPrevented || source || files.length === 0) return
        e.preventDefault()
        void editorRef?.dropFiles(files)
      }}
    >
      <!-- a tap anywhere blank under the last line writes at the note's end;
           the keyboard gets there with the arrows -->
      <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
      <article
        style:min-height={hold ? `${hold}px` : null}
        onclick={(e) => {
          const target = e.target as HTMLElement
          if (source || target.closest('button, a, input, summary, aside, .prose')) return
          const prose = e.currentTarget.querySelector('.prose')
          if (prose && e.clientY > prose.getBoundingClientRect().bottom) editorRef?.writeAtEnd()
        }}
      >
        <ConflictBanner {narrow} />
        <input
          bind:this={titleInput}
          class="title"
          spellcheck={prefs.spellcheck && !HANDHELD}
          placeholder={t('note.untitled')}
          aria-label={t('note.title')}
          value={note.title}
          oninput={(e) => workspace.edit({ title: e.currentTarget.value })}
          onkeydown={(e) => {
            // Enter goes on to the text, as in most note apps
            if (e.key !== 'Enter' || e.isComposing || e.shiftKey) return
            e.preventDefault()
            if (source) sourceArea?.focus()
            else editorRef?.focusStart()
          }}
        />
        <div class="tags">
          <span class="tags-icon"><Icon name="tag" size={14} /></span>
          {#each note.tags as tag (tag)}
            {@const color = workspace.tags.find((o) => o.name === tag)?.color}
            <!-- named as the list's chips are, the whole path on hover -->
            <button
              class="tag"
              title={tagLabel(tag)}
              aria-haspopup="menu"
              onclick={(e) => tagMenu(e.currentTarget, tag)}
            >
              {#if color}<span class="tag-mark" data-color={color}></span>{/if}{tagShort(
                tag,
                note.tags,
              )}
            </button>
          {/each}
          <form onsubmit={addTag}>
            <!-- as wide as its placeholder in every language, a little more -->
            <input
              class="tag-input"
              size={t('note.addTag').length + 2}
              placeholder={t('note.addTag')}
              aria-label={t('note.addTag')}
              list="tag-choices"
              bind:value={tagDraft}
            />
            <datalist id="tag-choices">
              {#each tagChoices as tag (tag.id)}<option value={tag.name}></option>{/each}
            </datalist>
          </form>
        </div>

        <!-- the formatted note, or its Markdown to edit as text -->
        {#if !PHONE && !oneBar}<div class="views" role="tablist" aria-label={t('note.view')}>
            {#each [false, true] as raw (raw)}
              <button
                class="view-tab"
                class:on={source === raw}
                role="tab"
                aria-selected={source === raw}
                tabindex={source === raw ? 0 : -1}
                onclick={() => (source = raw)}
                onkeydown={(e) => {
                  if (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight') return
                  e.preventDefault()
                  source = !source
                  const tabs = e.currentTarget.parentElement?.querySelectorAll('button')
                  tabs?.[source ? 1 : 0]?.focus()
                }}
              >
                <Icon name={raw ? 'code' : 'pencil'} size={16} />
                {raw ? t('note.raw') : t('note.preview')}
              </button>
            {/each}
          </div>{/if}

        {#if source}
          <RawView
            bind:field={sourceArea}
            label={t('note.rawLabel')}
            value={note.body}
            oninput={(body) => workspace.edit({ body })}
            found={rawFound}
            current={found.current}
          />
        {:else}
          {#key editorKey}
            <Editor
              bind:this={editorRef}
              noteId={note.id}
              markdown={note.body}
              toolbar={!oneBar}
              start={PHONE && workspace.fresh === note.id}
              onstart={() => (workspace.fresh = null)}
              onchange={(body) => ((typing = false), workspace.edit({ body }))}
              onpending={(pending) => (typing = pending)}
              onopenlink={(title, heading) => workspace.openByTitle(title, heading)}
              find={finding ? findQuery : ''}
              onfound={(count, current) => (editorFound = { count, current })}
            />
          {/key}
        {/if}

        {#if backlinks.length}
          <aside class="backlinks">
            <h2>{t('note.backlinks', { count: backlinks.length })}</h2>
            <ul>
              {#each backlinks as link (link.id)}
                <li>
                  <button onclick={() => workspace.openLinked(link.id)}>{noteName(link)}</button>
                </li>
              {/each}
            </ul>
          </aside>
        {/if}
      </article>
    </div>

    <!-- under the note, not after its text, so attaching never needs a scroll -->
    <footer class="files-bar">
      <NoteFiles
        bind:this={filesRef}
        noteId={note.id}
        body={note.body}
        editor={source ? undefined : editorRef}
        attach={!PHONE}
      />
    </footer>

    {#if versions}
      <div
        class="sheet"
        role="dialog"
        aria-label={t('note.history')}
        use:modal={{ onclose: () => (versions = null) }}
      >
        <header>
          <h2>{t('note.history')}</h2>
          <button
            class="icon-btn"
            aria-label={t('common.close')}
            title={t('common.close')}
            onclick={() => (versions = null)}><Icon name="close" /></button
          >
        </header>
        <ul>
          {#each versions as version (version.id)}
            <li>
              <div>
                <strong>{stamp(version.createdAt)}</strong>
                <span class="muted">{version.title || t('note.untitled')}</span>
                {#if version.reason !== 'edit'}
                  <span class="reason">{t(`note.version_${version.reason}`)}</span>
                {/if}
                {#if opening(version)}<span class="opening">{opening(version)}</span>{/if}
              </div>
              <button class="btn" onclick={() => restore(version)}
                ><Icon name="restore" size={16} />{t('note.restore')}</button
              >
            </li>
          {:else}
            <li class="muted">{t('note.noVersions')}</li>
          {/each}
        </ul>
      </div>
    {/if}
  {:else}
    <div class="placeholder">
      <Knot size={56} />
      <p class="muted">{t('note.none')}</p>
      <button class="btn" onclick={() => void workspace.create()}>
        <Icon name="newNote" size={16} />
        {t('list.newNote')}
        <kbd>{displayBinding(shortcutFor('newNote'))}</kbd>
      </button>
    </div>
  {/if}
</section>

<style>
  .view {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    background: var(--color-surface);
    position: relative;
  }
  /* pure black means the note too, and its bars and handles drawn on it */
  :global(:root[data-black='true']) .view {
    --color-surface: var(--color-bg);
  }
  header {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    height: 48px;
    padding: 0 var(--space-3);
    border-bottom: 1px solid var(--color-border);
  }
  /* sized like the note list's header beside it, so their buttons share a
     line. Zoomed, the header ends between two screen pixels and WebKit can
     round the note's clip up into that row: the header paints over it, the
     bars that float in the note too */
  .view > header {
    position: relative;
    z-index: 6;
    height: auto;
    padding: var(--space-3) var(--space-3) var(--space-2);
    border-bottom: 0;
    background: inherit;
  }
  .view > .one-bar {
    gap: var(--space-1);
    border-bottom: 1px solid var(--color-border);
  }
  /* the first icon on the margin of the files under the note */
  .view:not(.narrow) > .one-bar {
    padding-left: var(--space-5);
  }
  .raw {
    display: flex;
    flex: none;
    align-items: center;
    gap: var(--space-2);
    height: 32px;
    padding: 0 var(--space-2);
    border: 0;
    border-radius: var(--radius-control);
    background: none;
    color: var(--color-text-muted);
  }
  .raw[aria-pressed='true'] {
    color: var(--color-accent-text);
  }
  @media (hover: hover) {
    .raw:hover {
      background: var(--color-surface-2);
    }
    .raw:not([aria-pressed='true']):hover {
      color: var(--color-text);
    }
  }
  /* the arrow and the last icon on the page's margins, as in the list */
  .narrow > header {
    padding-inline: 0 var(--space-1);
  }
  .narrow > header > .icon-btn:first-child {
    margin-left: calc(-1 * var(--space-1));
  }
  .where {
    flex: 1;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .saved {
    font-size: 12px;
    transition: opacity var(--dur-slow) var(--ease-out);
  }
  /* the mark takes a button's square, so it sits spaced like pin and more */
  .saved:has(.mark) {
    display: grid;
    place-items: center;
    width: 32px;
    height: 32px;
  }
  .saved.quiet {
    opacity: 0;
  }
  .mark {
    position: relative;
    display: grid;
    place-items: center;
    width: 14px;
    height: 14px;
  }
  /* the dot while saving, drawn under the check that replaces it */
  .mark::before {
    content: '';
    position: absolute;
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: currentColor;
    animation: breathe 1.4s var(--ease-out) infinite alternate;
    transition: opacity var(--dur-slow) var(--ease-out);
  }
  .mark :global(svg) {
    opacity: 0;
    transform: scale(0.6);
    transition:
      opacity var(--dur-slow) var(--ease-out),
      transform var(--dur-slow) var(--ease-out);
  }
  .mark.done::before {
    opacity: 0;
    animation: none;
  }
  .mark.done :global(svg) {
    opacity: 1;
    transform: none;
  }
  @keyframes breathe {
    from {
      opacity: 0.35;
    }
    to {
      opacity: 0.9;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .mark::before {
      animation: none;
      opacity: 0.6;
    }
    .mark :global(svg) {
      transform: none;
    }
  }
  .saved.bad {
    color: var(--color-danger);
  }
  /* a phone sideways with its keyboard up leaves a strip: the text being
     typed gets it, back stays the system's gesture */
  @media (max-height: 240px) {
    .narrow header {
      display: none;
    }
  }
  .scroll {
    flex: 1;
    overflow-y: auto;
  }
  .files-bar {
    flex: none;
    padding: var(--space-3) var(--space-6);
    border-top: 1px solid var(--color-border);
  }
  .files-bar:empty,
  .phone .files-bar:not(:has(:global(.files))) {
    display: none;
  }
  .narrow .files-bar {
    padding: var(--space-3) var(--space-4);
  }
  /* a finger's row has its own room above and below the words */
  @media (pointer: coarse) {
    .files-bar,
    .narrow .files-bar {
      padding-top: 0;
    }
  }
  /* clear of the editor's bar, fixed at the bottom of a touch screen */
  @media (pointer: coarse) {
    .files-bar,
    .narrow .files-bar {
      padding-bottom: calc(44px + 2 * var(--space-1) + env(safe-area-inset-bottom));
    }
    /* while typing, the keyboard and the editor's bar take the room: the
       files come back once the text is left */
    .view:has(.scroll :global(:is(input, textarea, [contenteditable='true']):focus)) .files-bar,
    .view:has(:global(.find input:focus)) .files-bar {
      display: none;
    }
  }
  /* a phone on its side has no height for both bars: the editor's bar while
     typing, the files the rest of the time */
  @media (pointer: coarse) and (max-height: 500px) {
    .files-bar,
    .narrow .files-bar {
      padding-bottom: calc(var(--space-2) + env(safe-area-inset-bottom));
    }
    .view:not(:has(.scroll :global(:is(input, textarea, [contenteditable='true']):focus)))
      :global(.toolbar) {
      display: none;
    }
  }
  /* a note opens to be read: the tools come with the caret */
  .phone:not(:has(.scroll :global([contenteditable='true']:focus))) :global(.toolbar) {
    display: none;
  }
  article {
    /* the page is the whole pane, and at least its height, so a tap on the
       blank part under the text lands here. The lines stop at some 90
       letters: longer, the eye loses the next one */
    --line: 656px;
    min-height: 100%;
    padding: var(--space-5) max(var(--space-6), (100% - var(--line)) / 2) 120px;
  }
  .full article {
    --line: 100%;
  }
  /* on a phone the text starts as high as it can */
  .narrow article {
    padding: var(--space-1) var(--space-4) 120px;
  }
  /* clear of the line under the bar */
  .narrow > .one-bar ~ .scroll article {
    padding-top: var(--space-4);
  }
  /* the editor's bar sits at the bottom of a touch screen, above the
     system's gesture bar: the note ends clear of both */
  @media (pointer: coarse) {
    article,
    .narrow article {
      padding-bottom: calc(120px + env(safe-area-inset-bottom));
    }
  }
  .title {
    width: 100%;
    /* the engine's own 2 px would set it off the text below */
    padding: 0;
    border: 0;
    outline: 0;
    background: transparent;
    font-family: var(--font-editor);
    font-size: 30px;
    font-weight: 700;
    line-height: 1.2;
  }
  .narrow .title {
    font-size: 26px;
  }
  /* plain words on the page, never boxes: what a note is filed under reads as
     part of it, not as a row of fields */
  .tags {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0 var(--space-3);
    margin: var(--space-1) 0 var(--space-3);
    font-family: var(--font-ui);
    font-size: 13px;
  }
  .tags-icon {
    display: grid;
    margin-right: calc(-1 * var(--space-1));
    color: var(--color-text-muted);
  }
  .views {
    display: flex;
    gap: var(--space-1);
    margin-bottom: var(--space-3);
    border-bottom: 1px solid var(--color-border);
  }
  .view-tab {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    height: 36px;
    padding: 0 var(--space-3);
    margin-bottom: -1px;
    border: 0;
    border-bottom: 2px solid transparent;
    background: none;
    color: var(--color-text-muted);
    font: inherit;
    font-size: 13px;
    font-weight: 600;
  }
  .view-tab.on {
    color: var(--color-text);
    border-bottom-color: var(--color-accent);
  }
  @media (pointer: coarse) {
    .view-tab {
      height: 44px;
    }
  }
  .tag {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    min-height: 28px;
    max-width: 100%;
    padding: 0;
    border: 0;
    background: none;
    color: var(--color-text);
    font: inherit;
    overflow-wrap: anywhere;
    text-align: left;
    cursor: pointer;
  }
  @media (hover: hover) {
    .tag:hover {
      text-decoration: underline;
      text-underline-offset: 3px;
    }
  }
  .tag-input {
    width: auto;
    min-width: 80px;
    max-width: 100%;
    min-height: 28px;
    padding: 0;
    border: 0;
    outline: 0;
    background: transparent;
    font-size: inherit;
    color: var(--color-text-muted);
  }
  @media (pointer: coarse) {
    .tags {
      margin: 0 0 var(--space-1);
      font-size: 14px;
    }
    .tag {
      min-width: 44px;
      min-height: 44px;
    }
    .tag-input {
      min-height: 44px;
    }
  }
  /* no box around it: a line under it while the keyboard is in it */
  .tag-input:focus-visible {
    box-shadow: inset 0 -2px 0 var(--color-accent);
  }
  .backlinks {
    margin-top: var(--space-7);
    padding-top: var(--space-4);
    border-top: 1px solid var(--color-border);
  }
  .backlinks h2 {
    margin: 0 0 var(--space-2);
    font-size: 13px;
    font-weight: 600;
    color: var(--color-text-muted);
  }
  .backlinks ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .backlinks button {
    padding: var(--space-1) 0;
    border: 0;
    background: none;
    color: var(--color-accent-text);
  }
  .placeholder {
    flex: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--space-3);
    opacity: 0.9;
  }
  .placeholder p {
    margin: 0;
  }
  .placeholder .btn {
    width: auto;
  }
  .placeholder kbd {
    color: var(--color-text-muted);
    font-size: 12px;
  }
  .sheet {
    position: absolute;
    inset: 0 0 0 auto;
    /* above the editor toolbar, which is sticky with its own layer */
    z-index: 20;
    width: min(360px, 100%);
    display: flex;
    flex-direction: column;
    background: var(--color-bg);
    border-left: 1px solid var(--color-border);
  }
  /* phones: history covers the note, a strip of it beside is no use */
  .narrow .sheet {
    width: 100%;
    border-left: 0;
    /* over the formatting bar fixed at the bottom on phones */
    z-index: 35;
  }
  /* the page margin of the phone's other pages */
  .narrow .sheet header,
  .narrow .sheet ul {
    padding-inline: var(--space-4);
  }
  .reason {
    font-size: 12px;
    color: var(--color-accent);
  }
  .opening {
    font-size: 12px;
    color: var(--color-text-muted);
    overflow-wrap: anywhere;
  }
  .sheet h2 {
    flex: 1;
    margin: 0;
    font-size: 16px;
  }
  /* entries start where the heading does */
  .sheet ul {
    margin: 0;
    padding: var(--space-2) var(--space-3);
    list-style: none;
    overflow-y: auto;
  }
  .sheet li {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
    padding: var(--space-2) 0;
    border-bottom: 1px solid var(--color-border);
  }
  .sheet li div {
    display: grid;
  }
</style>
