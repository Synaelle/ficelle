<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Every folder in one place: find, make, rename or move, merge, colour and
     delete. Renaming takes the folders inside along, a path moves one. -->
<script lang="ts">
  import type { Tag } from '../lib/backend'
  import { isBackendError, type ShownError } from '../lib/errors'
  import ErrorText from '../lib/ErrorText.svelte'
  import { t } from '../lib/i18n.svelte'
  import Icon from '../lib/icons/Icon.svelte'
  import { modal } from '../lib/modal'
  import { overlay } from '../lib/overlay.svelte'
  import { tagLabel, tagLeaf } from '../lib/tagMark.svelte'
  import { tagMenuItems } from '../lib/tagMenu'
  import { tagKey, workspace } from '../lib/workspace.svelte'

  let { close }: { close: () => void } = $props()

  let find = $state('')
  let renaming: string | null = $state(null)
  let draft = $state('')
  let error: ShownError | null = $state(null)

  const shown = $derived(
    workspace.tags.filter((tag) => !find.trim() || tagKey(tag.name).includes(tagKey(find.trim()))),
  )
  // the whole list is a tree, indented and named by each folder's own name;
  // those found are a flat list named by their path, their parents hidden
  const tree = $derived(!find.trim())
  const depth = (tag: Tag) => (tree ? tag.name.split('/').length - 1 : 0)

  /** Runs a change, its failure said in the window. */
  async function attempt(change: () => Promise<unknown>) {
    error = null
    try {
      await change()
    } catch (err) {
      workspace.report(err, 'TAG')
      // the one mistake a name can make that the general text does not explain
      error =
        workspace.error && isBackendError(err) && err.message.includes('inside itself')
          ? { ...workspace.error, reason: t('folders.insideItself') }
          : workspace.error
    }
  }

  async function create() {
    const name = await overlay.askText(t('folders.name'), find.trim())
    if (name?.trim()) await attempt(() => workspace.createTag(name))
  }

  function startRename(tag: Tag) {
    renaming = tag.id
    draft = tag.name
  }

  async function commitRename(tag: Tag) {
    const name = draft.trim()
    renaming = null
    if (name && name !== tag.name) await attempt(() => workspace.renameTag(tag.id, name))
  }

  /** The folder whose menu is open, its button marked meanwhile. */
  let menuFor: string | null = $state(null)
  $effect(() => {
    if (!overlay.menu) menuFor = null
  })

  function menu(button: HTMLElement, tag: Tag) {
    const items = tagMenuItems(tag, { rename: () => startRename(tag), attempt })
    overlay.openMenuBelow(button, items)
    menuFor = tag.id
  }
</script>

<div class="backdrop" role="presentation" onclick={(e) => e.target === e.currentTarget && close()}>
  <div
    class="dialog"
    role="dialog"
    aria-modal="true"
    aria-labelledby="tags-title"
    use:modal={{ onclose: close }}
  >
    <header>
      <h2 id="tags-title">{t('folders.title')}</h2>
      <button
        class="icon-btn"
        aria-label={t('common.close')}
        title={t('common.close')}
        onclick={close}><Icon name="close" /></button
      >
    </header>
    <p class="muted">{t('folders.lead')}</p>
    <div class="tools">
      <label class="search">
        <Icon name="search" size={16} />
        <input
          type="search"
          placeholder={t('folders.find')}
          aria-label={t('folders.find')}
          bind:value={find}
        />
      </label>
      <button class="btn primary" onclick={create}
        ><Icon name="plus" size={16} />{t('folders.new')}</button
      >
    </div>
    {#if error}<p class="error" role="alert"><ErrorText {error} /></p>{/if}
    {#if shown.length}
      <ul class="rows">
        {#each shown as tag (tag.id)}
          <li class="row" style:padding-left="calc(var(--space-3) + {depth(tag) * 16}px)">
            {#if renaming === tag.id}
              <input
                class="field name"
                {@attach (field) => field.select()}
                aria-label={t('folders.rename')}
                bind:value={draft}
                onblur={() => commitRename(tag)}
                onkeydown={(e) => {
                  if (e.key === 'Enter') void commitRename(tag)
                  if (e.key === 'Escape') renaming = null
                }}
              />
            {:else}
              <button
                class="name"
                class:empty={tag.noteCount === 0}
                ondblclick={() => startRename(tag)}
                >{tree ? tagLeaf(tag.name) : tagLabel(tag.name)}</button
              >
            {/if}
            {#if tag.color}<span class="tag-mark" data-color={tag.color}></span>{/if}
            <span class="count"
              >{tag.noteCount
                ? t('folders.notes', { count: tag.noteCount })
                : t('folders.noNotes')}</span
            >
            <button
              class="icon-btn"
              aria-label={t('folders.options', { name: tag.name })}
              title={t('folders.options', { name: tag.name })}
              aria-haspopup="menu"
              aria-expanded={menuFor === tag.id}
              onclick={(e) => menu(e.currentTarget, tag)}><Icon name="more" size={16} /></button
            >
          </li>
        {/each}
      </ul>
    {:else}
      <p class="muted empty-list">{find.trim() ? t('folders.noneFound') : t('folders.none')}</p>
    {/if}
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    /* a window like Settings: its menus and questions open above it */
    z-index: 38;
    display: grid;
    place-items: center;
    padding: var(--space-4);
    background: var(--backdrop);
  }
  .dialog {
    width: min(620px, 100%);
    max-height: calc(var(--window-height) - 2 * var(--space-4));
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
    padding: var(--space-5);
    background: var(--color-surface);
    border: 1px solid var(--color-border-strong);
    border-radius: var(--radius-window);
  }
  header {
    display: flex;
    align-items: center;
    gap: var(--space-2);
  }
  h2 {
    flex: 1;
    margin: 0;
    font-size: var(--title-dialog);
  }
  p {
    margin: 0;
    font-size: 13px;
  }
  .tools {
    display: flex;
    gap: var(--space-2);
  }
  .tools .search {
    flex: 1;
    min-width: 0;
  }
  .error {
    color: var(--color-danger);
  }
  .rows {
    margin: 0;
    padding: 0;
    list-style: none;
    overflow-y: auto;
    border: 1px solid var(--color-border);
    border-radius: var(--radius-popover);
  }
  .row {
    display: flex;
    align-items: center;
    gap: var(--space-3);
    min-height: 44px;
    padding-right: var(--space-2);
  }
  .row + .row {
    border-top: 1px solid var(--color-border);
  }
  .name {
    flex: 1;
    min-width: 0;
    padding: 0;
    border: 0;
    background: none;
    color: var(--color-text);
    text-align: left;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .name.empty {
    color: var(--color-text-muted);
  }
  input.name {
    padding: 0 var(--space-2);
  }
  .count {
    flex: none;
    font-size: 12px;
    color: var(--color-text-muted);
  }
  .empty-list {
    padding: var(--space-3) 0;
  }
  @media (max-width: 640px) {
    .backdrop {
      place-items: end stretch;
      padding: 0;
    }
    .dialog {
      width: 100%;
      max-height: 85vh;
      border-radius: var(--radius-window) var(--radius-window) 0 0;
    }
  }
</style>
