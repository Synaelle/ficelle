<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Where a note goes (lib/moveTo): no folder, the folders as a tree with the
     note's own ticked, or a new one. Typing finds a folder at any level. Under
     the note's folder line with a mouse, a sheet from the bottom for a finger. -->
<script lang="ts">
  import { tick } from 'svelte'
  import { onBack } from '../lib/back'
  import { t } from '../lib/i18n.svelte'
  import Icon from '../lib/icons/Icon.svelte'
  import type { IconName } from '../lib/icons/sets'
  import { modal } from '../lib/modal'
  import { popFrom } from '../lib/motion.svelte'
  import { moveTo } from '../lib/moveTo.svelte'
  import { overlay } from '../lib/overlay.svelte'
  import { tagLabel, tagLeaf, tagParent } from '../lib/tagMark.svelte'
  import { pageZoom } from '../lib/uiSize'
  import { tagKey, workspace } from '../lib/workspace.svelte'

  const note = $derived(moveTo.note)
  let query = $state('')
  let box: HTMLDivElement | undefined = $state()
  let position = $state({ left: 0, top: 0 })

  // the phone's Back closes the sheet, not the note
  $effect(() => (note ? onBack(() => moveTo.close()) : undefined))

  // kept inside the window, measured once it is there
  $effect(() => {
    if (!note) return
    query = ''
    if (note.sheet) return
    const { x, y } = note
    position = { left: x, top: y }
    void tick().then(() => {
      const size = box?.getBoundingClientRect()
      if (!size) return
      position = {
        left: Math.max(4, Math.min(x, window.innerWidth - size.width - 4)),
        top: Math.max(4, Math.min(y, window.innerHeight - size.height - 4)),
      }
      if (box) popFrom(box, (x - position.left) / pageZoom(), (y - position.top) / pageZoom())
    })
  })

  /** Letters without their accents, so "e" finds "é". */
  const plain = (text: string) => text.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase()
  const words = $derived(plain(query.trim()))
  const shown = $derived(
    words ? workspace.tags.filter((tag) => plain(tag.name).includes(words)) : workspace.tags,
  )
  const holds = (name: string) =>
    workspace.tags.some((other) => tagKey(tagParent(other.name)) === tagKey(name))
  const within = (name: string) => !!note?.tags.some((own) => tagKey(own) === tagKey(name))

  async function move(folder: string | null) {
    const id = note?.id
    moveTo.close()
    if (!id) return
    try {
      await workspace.moveNote(id, folder)
    } catch (err) {
      workspace.report(err, 'MOVE')
    }
  }

  async function moveToNew() {
    const id = note?.id
    const typed = query.trim()
    moveTo.close()
    const name = await overlay.askText(t('folders.name'), typed)
    if (!id || !name?.trim()) return
    try {
      await workspace.moveNote(id, name)
    } catch (err) {
      workspace.report(err, 'MOVE')
    }
  }

  function onkeydown(event: KeyboardEvent) {
    if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return
    const rows = [...(box?.querySelectorAll<HTMLButtonElement>('button') ?? [])]
    const at = rows.indexOf(document.activeElement as HTMLButtonElement)
    event.preventDefault()
    // from the search field, down goes to the first row and up to the last
    const next = event.key === 'ArrowDown' ? at + 1 : at < 0 ? rows.length - 1 : at - 1
    if (next < 0) box?.querySelector('input')?.focus()
    else rows[next % rows.length]?.focus()
  }
</script>

{#snippet row(icon: IconName, label: string, on: boolean, run: () => void, depth = 0, where = '')}
  <button
    class="row"
    aria-current={on ? 'true' : undefined}
    style:padding-left="calc(var(--space-2) + {depth} * var(--step))"
    onclick={run}
  >
    <Icon name={icon} size={note?.sheet ? 20 : 16} />
    <span class="name"
      >{label}{#if where}<span class="where">{where}</span>{/if}</span
    >
    {#if on}<span class="on"><Icon name="check" size={note?.sheet ? 18 : 14} /></span>{/if}
  </button>
{/snippet}

{#if note}
  <div
    class="backdrop"
    class:dim={note.sheet}
    role="presentation"
    onclick={(e) => e.target === e.currentTarget && moveTo.close()}
  >
    <div
      class="box"
      class:sheet={note.sheet}
      role="dialog"
      aria-modal="true"
      tabindex="-1"
      aria-label={t('note.moveTo')}
      bind:this={box}
      style:left={note.sheet ? null : `${position.left / pageZoom()}px`}
      style:top={note.sheet ? null : `${position.top / pageZoom()}px`}
      use:modal={{ onclose: () => moveTo.close() }}
      {onkeydown}
    >
      {#if note.sheet}
        <div class="grab" aria-hidden="true"></div>
        <h2>{t('note.moveTo')}</h2>
      {/if}
      <label class="search">
        <Icon name="search" size={16} />
        <input
          type="search"
          data-autofocus=""
          placeholder={t('folders.find')}
          aria-label={t('folders.find')}
          autocomplete="off"
          bind:value={query}
          onkeydown={(e) => {
            const first = shown[0]
            if (e.key !== 'Enter' || e.isComposing || !words || !first) return
            // or the key lands on the line it opened from, and opens it again
            e.preventDefault()
            void move(first.name)
          }}
        />
      </label>
      <div class="rows">
        {#if !words}
          {@render row('inbox', t('sidebar.unfiled'), !note.tags.length, () => void move(null))}
        {/if}
        {#each shown as tag (tag.id)}
          {@render row(
            !words && holds(tag.name) ? 'folderOpen' : 'folder',
            tagLeaf(tag.name),
            within(tag.name),
            () => void move(tag.name),
            words ? 0 : tag.name.split('/').length - 1,
            words ? tagLabel(tagParent(tag.name)) : '',
          )}
        {:else}
          {#if words}<p class="none">{t('folders.noneFound')}</p>{/if}
        {/each}
      </div>
      <hr />
      {@render row('plus', t('folders.new'), false, () => void moveToNew())}
    </div>
  </div>
{/if}

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    /* as the menus it opens from (lib/Overlays.svelte) */
    z-index: 60;
  }
  .backdrop.dim {
    background: var(--backdrop);
  }
  .box {
    --step: 16px;
    position: fixed;
    width: 264px;
    max-width: calc(100vw - 8px);
    max-height: min(440px, calc(var(--window-height) - 8px));
    display: flex;
    flex-direction: column;
    padding: var(--space-2);
    border: 1px solid var(--color-border-strong);
    border-radius: var(--radius-popover);
    background: var(--color-surface);
    box-shadow: var(--shadow-popover);
    outline: none;
  }
  .sheet {
    --step: 24px;
    inset: auto 0 0;
    width: auto;
    max-width: none;
    max-height: 80vh;
    padding: var(--space-2) var(--space-2) calc(var(--space-2) + env(safe-area-inset-bottom));
    border-width: 1px 0 0;
    border-radius: var(--radius-window) var(--radius-window) 0 0;
  }
  .grab {
    flex: none;
    width: 36px;
    height: 4px;
    margin: 0 auto var(--space-2);
    border-radius: 2px;
    background: var(--color-border-strong);
  }
  h2 {
    margin: 0 var(--space-2) var(--space-2);
    font-size: var(--title-dialog);
  }
  .search {
    flex: none;
    margin-bottom: var(--space-1);
  }
  .sheet .search {
    margin: 0 var(--space-2) var(--space-1);
  }
  .rows {
    min-height: 0;
    overflow-y: auto;
  }
  .row {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    width: 100%;
    min-height: 32px;
    padding: 0 var(--space-2);
    border: 0;
    border-radius: var(--radius-control);
    background: none;
    text-align: left;
  }
  .sheet .row {
    min-height: 48px;
    gap: var(--space-3);
    font-size: 16px;
  }
  .row :global(svg) {
    flex: none;
  }
  @media (hover: hover) {
    .row:hover {
      background: var(--color-hover);
    }
  }
  .row:focus-visible {
    background: var(--color-selection);
    outline: none;
  }
  .row[aria-current='true'] :global(svg) {
    color: var(--color-accent-text);
  }
  .name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .where {
    margin-left: var(--space-2);
    font-size: 12px;
    color: var(--color-text-muted);
  }
  .on {
    color: var(--color-accent-text);
  }
  .none {
    margin: 0;
    padding: var(--space-2);
    color: var(--color-text-muted);
  }
  hr {
    flex: none;
    width: 100%;
    margin: var(--space-1) 0;
    border: 0;
    border-top: 1px solid var(--color-border);
  }
</style>
