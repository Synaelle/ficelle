<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Standard layout only: notes in no folder, all notes, the folder tree,
     trash and settings. -->
<script lang="ts">
  import type { Scope } from '../lib/backend'
  import { t } from '../lib/i18n.svelte'
  import { noteDropTarget, tagDropTarget } from '../lib/noteDrag'
  import Icon from '../lib/icons/Icon.svelte'
  import type { IconName } from '../lib/icons/sets'
  import { moveNote, moveTag, UNFILED, workspace } from '../lib/workspace.svelte'
  import TagTree from './TagTree.svelte'
  import TagsDialog from './TagsDialog.svelte'

  let {
    width,
    onsettings,
    onlock,
    lockable,
  }: {
    width: number
    onsettings: (section?: 'sync') => void
    onlock: () => void
    lockable: boolean
  } = $props()

  const same = (a: Scope, b: Scope) =>
    a.kind === b.kind && ('id' in a ? a.id : null) === ('id' in b ? b.id : null)

  let newTagName = $state('')
  let addingTag = $state(false)
  let managing = $state(false)
  /** Folders folded in the tree, by lowercased path. */
  let collapsed: Record<string, boolean> = $state({})

  async function addTag(event: SubmitEvent) {
    event.preventDefault()
    const name = newTagName
    newTagName = ''
    addingTag = false
    if (!name.trim()) return
    try {
      await workspace.createTag(name)
    } catch (err) {
      workspace.report(err, 'TAG')
    }
  }
</script>

{#snippet item(scope: Scope, icon: IconName, label: string, count?: number)}
  <button
    class="item"
    class:active={!workspace.files && same(workspace.scope, scope)}
    aria-current={!workspace.files && same(workspace.scope, scope) ? 'page' : undefined}
    onclick={() => {
      // a second click on the list already open leaves it as it is
      if (!same(workspace.scope, scope)) void workspace.setScope(scope)
    }}
  >
    <Icon name={icon} size={16} />
    <span class="label">{label}</span>
    {#if count !== undefined}<span class="count">{count}</span>{/if}
  </button>
{/snippet}

<nav class="sidebar" aria-label={t('sidebar.label')} style:width="{width}px">
  <div class="group">
    <div use:noteDropTarget={(id) => void moveNote(id, null)}>
      {@render item(UNFILED, 'inbox', t('sidebar.unfiled'))}
    </div>
    {@render item({ kind: 'all' }, 'allNotes', t('sidebar.allNotes'))}
  </div>

  <!-- many folders scroll on their own: Trash and Settings stay in view -->
  <div class="group tags">
    <!-- a folder dropped on the heading goes back to the top -->
    <div class="heading" use:tagDropTarget={(name) => moveTag(name, '')}>
      <span>{t('sidebar.folders')}</span>
      <button
        class="icon-btn small"
        aria-label={t('folders.new')}
        title={t('folders.new')}
        onclick={() => (addingTag = true)}
      >
        <Icon name="plus" size={14} />
      </button>
    </div>
    <TagTree parent="" depth={0} bind:collapsed />
    {#if addingTag}
      <form onsubmit={addTag}>
        <!-- autofocus would leave the focus on the + button, which keeps it -->
        <input
          class="field"
          {@attach (field) => field.focus()}
          placeholder={t('folders.name')}
          bind:value={newTagName}
          onblur={() => (addingTag = false)}
        />
      </form>
    {/if}
    {#if workspace.tags.length}
      <button class="manage" onclick={() => (managing = true)}>{t('folders.manage')}</button>
    {/if}
  </div>

  <div class="spacer"></div>
  <div class="group">
    {#if lockable}
      <button class="item" onclick={onlock}
        ><Icon name="lock" size={16} />{t('sidebar.lock')}</button
      >
    {/if}
    <button
      class="item"
      class:active={workspace.files}
      aria-current={workspace.files ? 'page' : undefined}
      onclick={() => (workspace.files = !workspace.files)}
      ><Icon name="attachment" size={16} /><span class="label">{t('sidebar.files')}</span></button
    >
    <div use:noteDropTarget={(id) => void workspace.trash(id)}>
      {@render item({ kind: 'trash' }, 'trash', t('sidebar.trash'))}
    </div>
    <button class="item" onclick={() => onsettings()}
      ><Icon name="settings" size={16} />{t('sidebar.settings')}</button
    >
  </div>
</nav>

{#if managing}
  <TagsDialog close={() => (managing = false)} />
{/if}

<style>
  .sidebar {
    flex: none;
    display: flex;
    flex-direction: column;
    gap: var(--space-4);
    padding: var(--space-3) var(--space-2);
    background: var(--color-bg);
    border-right: 1px solid var(--color-border);
    overflow-y: auto;
  }
  .group {
    display: grid;
    gap: 1px;
  }
  .heading {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 0 var(--space-2);
    font-size: 12px;
    color: var(--color-text-muted);
  }
  .small {
    width: 24px;
    height: 24px;
  }
  .tags {
    flex: 0 1 auto;
    min-height: 120px;
    overflow-y: auto;
    align-content: start;
  }
  .spacer {
    flex: 1;
  }
  .item,
  .sidebar :global(.tree-item) {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    width: 100%;
    height: 32px;
    padding: 0 var(--space-2);
    border: 0;
    border-radius: var(--radius-control);
    background: transparent;
    color: var(--color-text);
    text-align: left;
  }
  @media (hover: hover) {
    .item:hover,
    .sidebar :global(.tree-item:hover) {
      background: var(--color-hover);
    }
  }
  .item.active,
  .sidebar :global(.tree-item.active) {
    background: var(--color-selection);
    color: var(--color-text);
  }
  .item.active :global(.icon),
  .sidebar :global(.tree-item.active .icon) {
    color: var(--color-accent-text);
  }
  .label {
    flex: 1;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .count {
    font-size: 12px;
    color: var(--color-text-muted);
  }
  form {
    padding: var(--space-1) var(--space-2);
  }
  .manage {
    justify-self: start;
    padding: var(--space-1) var(--space-2);
    border: 0;
    background: none;
    font-size: 12px;
    color: var(--color-text-muted);
  }
  @media (hover: hover) {
    .manage:hover {
      color: var(--color-text);
    }
  }
</style>
