<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- The notes on a phone: a search, the folders in a row that slides, the
     notes with the pinned ones first, and one wide New note button where
     either thumb reaches it. What is used less, every folder, the sort, the
     attachments, the trash and the import, is behind the three dots. -->
<script lang="ts">
  import { tick } from 'svelte'
  import type { NoteSort, NoteSummary, Tag } from '../lib/backend'
  import { currentLocale, t } from '../lib/i18n.svelte'
  import Icon from '../lib/icons/Icon.svelte'
  import { localSync } from '../lib/localSync.svelte'
  import { moveItem } from '../lib/moveTo.svelte'
  import { noteLine, noteName, parts, when } from '../lib/noteRow'
  import { overlay, SEPARATOR } from '../lib/overlay.svelte'
  import { prefs } from '../lib/prefs.svelte'
  import { sync } from '../lib/sync.svelte'
  import { tagLabel, tagLeaf, tagParent } from '../lib/tagMark.svelte'
  import UpdateMark from '../lib/UpdateMark.svelte'
  import { tagKey, workspace } from '../lib/workspace.svelte'
  import type { SettingsStart } from '../settings/sections.svelte'
  import SyncIcon from './SyncIcon.svelte'
  import SwipeRow, { swipeClosed } from './SwipeRow.svelte'
  import TagSheet from './TagSheet.svelte'
  import VirtualList from './VirtualList.svelte'

  let {
    searchFocus,
    onsettings,
  }: {
    searchFocus: number
    onsettings: (section?: SettingsStart) => void
  } = $props()

  let searchInput: HTMLInputElement | undefined = $state()
  $effect(() => {
    if (searchFocus > 0) searchInput?.focus()
  })

  const shown = $derived.by(() => {
    const scope = workspace.scope
    return scope.kind === 'tag' ? workspace.tags.find((tag) => tag.id === scope.id) : undefined
  })
  /** The row's folders: the first level, and inside the one shown its own. */
  const tags = $derived.by(() => {
    const byName = (a: Tag, b: Tag) =>
      a.name.localeCompare(b.name, currentLocale(), { sensitivity: 'base' })
    const root = shown ? tagKey(shown.name.split('/')[0] ?? '') : null
    return workspace.tags
      .filter((tag) => !tagParent(tag.name) || tagKey(tag.name.split('/')[0] ?? '') === root)
      .sort(byName)
  })

  // the folder shown is in sight, also when the list comes back from a note
  let row: HTMLDivElement | undefined = $state()
  $effect(() => {
    void workspace.scope
    void tags
    void tick().then(() =>
      row
        ?.querySelector('[aria-pressed="true"]')
        ?.scrollIntoView({ block: 'nearest', inline: 'nearest' }),
    )
  })

  const searchLabel = $derived.by(() => {
    if (!workspace.searchScoped) return t('list.search')
    return shown ? t('list.searchIn', { name: tagLeaf(shown.name) }) : t('list.searchUnfiled')
  })

  /** Every folder as a tree, from the three dots. */
  let picking = $state(false)
  const SORTS: Record<NoteSort, string> = {
    updatedDesc: 'list.sortUpdated',
    createdDesc: 'list.sortCreated',
    titleAsc: 'list.sortTitle',
    folderAsc: 'list.sortFolder',
  }
  function listMenu() {
    overlay.openSheet([
      { label: t('list.everyFolder'), icon: 'folder', run: () => (picking = true) },
      {
        label: t('list.sort'),
        icon: 'list',
        items: (Object.keys(SORTS) as NoteSort[]).map((sort) => ({
          label: t(SORTS[sort]),
          checked: prefs.sort === sort,
          run: () => {
            prefs.sort = sort
            void workspace.refreshNotes()
          },
        })),
      },
      SEPARATOR,
      { label: t('sidebar.files'), icon: 'attachment', run: () => (workspace.files = true) },
      {
        label: t('sidebar.trash'),
        icon: 'trash',
        run: () => void workspace.setScope({ kind: 'trash' }),
      },
      SEPARATOR,
      { label: t('list.importNotes'), icon: 'import', run: () => onsettings('data') },
    ])
  }

  let menuFor: string | null = $state(null)
  $effect(() => {
    if (!overlay.menu) menuFor = null
  })
  function noteMenu(event: MouseEvent, note: NoteSummary) {
    menuFor = note.id
    overlay.openMenu(
      event,
      [
        {
          label: note.pinned ? t('note.unpin') : t('note.pin'),
          icon: 'pin',
          run: () => void workspace.togglePin(note.id, !note.pinned),
        },
        moveItem(note, event.clientX, event.clientY),
        SEPARATOR,
        {
          label: t('note.trash'),
          icon: 'trash',
          run: () => void workspace.trash(note.id),
        },
      ],
      noteName(note),
    )
  }
</script>

<section class="list" aria-label={t('list.label')}>
  <header>
    <h1>{workspace.hits ? t('list.found') : t('list.label')}</h1>
    {#if ['signedOut', 'offline', 'error'].includes(sync.status.state)}
      <button
        class="icon-btn"
        aria-label={t(`sync.state.${sync.status.state}`)}
        title={t(`sync.state.${sync.status.state}`)}
        onclick={() => onsettings('sync')}
      >
        <SyncIcon state={sync.status.state} size={18} />
      </button>
    {:else if localSync.summary?.state === 'error'}
      {@const line = t(`local.status.${localSync.summary.key}`, { name: localSync.summary.name })}
      <button class="icon-btn" aria-label={line} title={line} onclick={() => onsettings('sync')}>
        <SyncIcon state="error" size={18} />
      </button>
    {/if}
    <UpdateMark onopen={() => onsettings('updates')} />
    <button
      class="icon-btn"
      aria-label={t('list.options')}
      title={t('list.options')}
      aria-haspopup="menu"
      onclick={listMenu}
    >
      <Icon name="more" />
    </button>
    <button
      class="icon-btn"
      aria-label={t('sidebar.settings')}
      title={t('sidebar.settings')}
      onclick={() => onsettings()}
    >
      <Icon name="settings" />
    </button>
  </header>

  <label class="search">
    <Icon name="search" size={18} />
    <span class="visually-hidden">{searchLabel}</span>
    <input
      bind:this={searchInput}
      type="search"
      placeholder={searchLabel}
      value={workspace.query}
      oninput={(e) => workspace.search(e.currentTarget.value)}
    />
    {#if workspace.query}
      <button
        type="button"
        class="icon-btn"
        aria-label={t('list.clearSearch')}
        title={t('list.clearSearch')}
        onclick={() => {
          void workspace.search('')
          searchInput?.focus()
        }}
      >
        <Icon name="close" size={14} />
      </button>
    {/if}
  </label>

  {#if !workspace.hits && workspace.tags.length}
    <div class="tags" role="group" aria-label={t('sidebar.folders')} bind:this={row}>
      <button
        aria-pressed={workspace.scope.kind === 'all'}
        onclick={() => void workspace.setScope({ kind: 'all' })}>{t('list.allFolders')}</button
      >
      {#if workspace.scope.kind === 'untagged'}
        <button aria-pressed="true">{t('sidebar.unfiled')}</button>
      {/if}
      {#each tags as tag (tag.id)}
        <button
          aria-pressed={shown?.id === tag.id}
          aria-label={tagLabel(tag.name)}
          onclick={() => void workspace.setScope({ kind: 'tag', id: tag.id })}
          >{#if tagParent(tag.name)}<span class="inside" aria-hidden="true">›</span>{/if}{tagLeaf(
            tag.name,
          )}</button
        >
      {/each}
    </div>
  {/if}

  <div class="notes">
    {#if workspace.hits}
      <VirtualList
        items={workspace.hits}
        place={workspace.listPlace}
        key={(hit) => hit.noteId}
        label={t('list.label')}
      >
        {#snippet row(hit, tabbable)}
          <button
            class="row"
            tabindex={tabbable ? 0 : -1}
            onclick={() => workspace.openFound(hit.noteId)}
          >
            <span class="title"><span class="name">{noteName(hit)}</span></span>
            <span class="snippet" class:blank={!hit.snippet.trim()}>
              {#if !hit.snippet.trim()}{t('list.noText')}{/if}
              {#each parts(hit.snippet) as part, i (i)}{#if part.hit}<mark>{part.text}</mark
                  >{:else}{part.text}{/if}{/each}
            </span>
          </button>
        {/snippet}
        {#snippet empty()}
          <li class="empty">{t('list.noResults')}</li>
        {/snippet}
      </VirtualList>
    {:else}
      <VirtualList
        items={workspace.notes}
        place={workspace.listPlace}
        key={(note) => note.id}
        label={t('list.label')}
      >
        {#snippet row(note, tabbable)}
          <SwipeRow {note}>
            <button
              class="row swipe-content"
              class:pressed={menuFor === note.id}
              tabindex={tabbable ? 0 : -1}
              data-note={note.id}
              onclick={() => !swipeClosed() && void workspace.open(note.id)}
              oncontextmenu={(e) => noteMenu(e, note)}
            >
              <span class="title">
                {#if note.pinned}<Icon name="pin" size={14} label={t('note.pinned')} />{/if}
                {#if workspace.conflicted.includes(note.id)}<span class="conflicted"
                    ><Icon name="syncError" size={14} label={t('conflict.conflicted')} /></span
                  >{/if}
                <span class="name">{noteName(note)}</span>
              </span>
              <span class="date">{when(note.updatedAt)}</span>
              <span class="snippet" class:blank={!note.snippet.trim() && !note.firstLine}
                >{noteLine(note)}</span
              >
            </button>
          </SwipeRow>
        {/snippet}
        {#snippet empty()}
          <li class="empty">
            {workspace.scope.kind === 'untagged' ? t('list.unfiledEmpty') : t('list.empty')}
          </li>
        {/snippet}
      </VirtualList>
    {/if}
  </div>

  <footer data-new-note>
    <button class="new" onclick={() => void workspace.create()}>
      <Icon name="newNote" />{t('list.newNote')}
    </button>
  </footer>
  {#if picking}
    <TagSheet close={() => (picking = false)} />
  {/if}
</section>

<style>
  .list {
    flex: 1;
    min-width: 0;
    min-height: 0;
    display: flex;
    flex-direction: column;
    background: var(--color-bg);
  }
  /* an icon's room for a finger runs past the page's margin, so the icon
     itself ends on it */
  header {
    display: flex;
    align-items: center;
    padding: var(--space-3) var(--space-1) var(--space-2) var(--space-4);
  }
  h1 {
    flex: 1;
    margin: 0;
    font-size: var(--title-screen);
  }
  .search {
    flex: none;
    margin: 0 var(--space-4) var(--space-1);
    font-size: 16px;
  }
  .tags {
    flex: none;
    display: flex;
    gap: var(--space-5);
    padding: 0 var(--space-4);
    overflow-x: auto;
    scrollbar-width: none;
  }
  .tags::-webkit-scrollbar {
    display: none;
  }
  .tags button {
    flex: none;
    min-width: 32px;
    height: 48px;
    padding: 0;
    border: 0;
    border-bottom: 2px solid transparent;
    background: none;
    color: var(--color-text-muted);
    font: inherit;
    font-size: 16px;
    white-space: nowrap;
  }
  .tags button[aria-pressed='true'] {
    border-bottom-color: var(--color-accent);
    color: var(--color-text);
    font-weight: 600;
  }
  .inside {
    margin-right: var(--space-1);
  }
  .notes {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    border-top: 1px solid var(--color-border);
  }
  /* rows as wide as the screen, the hairlines with them */
  .notes > :global(.rows) {
    padding: 0;
  }
  .notes :global(.swipe) {
    border-radius: 0;
  }
  .row {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: center;
    gap: 2px var(--space-2);
    width: 100%;
    padding: var(--space-3) var(--space-4);
    border: 0;
    border-bottom: 1px solid var(--color-border);
    /* covers what a swipe shows behind it */
    background: var(--color-bg);
    text-align: left;
    /* a long press opens the note's menu, not the system's text selection */
    user-select: none;
  }
  .row:active,
  .row.pressed {
    background: var(--color-hover);
  }
  .title {
    min-width: 0;
    display: flex;
    align-items: center;
    gap: var(--space-1);
    font-size: 16px;
    font-weight: 600;
  }
  .title :global(.icon) {
    flex: none;
    color: var(--color-accent-text);
  }
  .conflicted {
    display: inline-flex;
    color: var(--color-warning);
  }
  .name {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .date {
    font-size: 12px;
    color: var(--color-text-muted);
  }
  /* two lines whatever the text: the list measures one row for all */
  .snippet {
    grid-column: 1 / -1;
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    height: 2lh;
    overflow: hidden;
    font-size: 14px;
    color: var(--color-text-muted);
    overflow-wrap: anywhere;
  }
  .snippet.blank {
    font-style: italic;
  }
  mark {
    background: none;
    color: var(--color-accent-text);
    font-weight: 600;
  }
  .empty {
    padding: var(--space-6) var(--space-4);
    text-align: center;
    font-size: 16px;
    color: var(--color-text-muted);
  }
  footer {
    flex: none;
    padding: var(--space-2) var(--space-4) calc(var(--space-2) + env(safe-area-inset-bottom));
    border-top: 1px solid var(--color-border);
  }
  .new {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: var(--space-2);
    width: 100%;
    height: 52px;
    border: 0;
    border-radius: var(--radius-control);
    background: var(--color-accent);
    color: var(--color-accent-on);
    -webkit-text-stroke-width: var(--accent-text-stroke);
    font: inherit;
    font-size: 16px;
    font-weight: 600;
  }
  .new:active {
    background: var(--color-accent-pressed);
  }
</style>
