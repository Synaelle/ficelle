<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Settings on phones, like a phone's own: a first screen of few rows, each
     with what is set under its name, and pages of small titled groups, the
     rows flat with hairlines between and their control on the right. -->
<script lang="ts">
  import ErrorText from '../lib/ErrorText.svelte'
  import Group from './ui/Group.svelte'
  import ListRow from './ui/ListRow.svelte'
  import Row from './ui/Row.svelte'
  import { tick, untrack } from 'svelte'
  import { onBack } from '../lib/back'
  import { modal } from '../lib/modal'
  import { t } from '../lib/i18n.svelte'
  import Icon from '../lib/icons/Icon.svelte'
  import type { IconName } from '../lib/icons/sets'
  import RecoveryKey from '../screens/RecoveryKey.svelte'
  import SettingsSection from './SettingsSection.svelte'
  import {
    phoneSections,
    sectionLabel,
    settingsInside,
    type ChoiceItem,
    type Section,
    type SettingsStart,
  } from './sections.svelte'
  import type { DataActions, SettingsState } from './settingsState.svelte'

  let {
    sections: every,
    settings,
    close,
    data,
    start,
  }: {
    sections: Section[]
    settings: SettingsState
    close: () => void
    data: DataActions
    start?: SettingsStart
  } = $props()

  const encrypted = $derived(settings.vault?.encrypted === true)
  const sections = $derived(phoneSections(every, encrypted))

  /** The first screen, a section or a choice's own page, by its label. */
  // svelte-ignore state_referenced_locally
  let page: string = $state(start ?? 'home')
  let query = $state('')

  const section = $derived(sections.find((s) => s.id === page))
  const choice = $derived(
    sections
      .flatMap((s) => s.groups.flatMap((g) => g.items))
      .find((item): item is ChoiceItem => item.kind === 'choice' && item.label === page),
  )

  /** The first screen's rows, in their groups. */
  const HOME = ['notes', 'device', 'app'] as const
  /** The pages About opens. */
  const more = $derived(sections.filter((s) => s.home === 'more'))

  interface Found {
    icon: IconName
    label: string
    value?: string
    run: () => void
  }
  const sectionRow = (s: Section): Found => ({
    icon: s.narrowIcon?.() ?? s.icon,
    label: t(sectionLabel(s.id)),
    value: s.value?.(),
    run: () => (page = s.id),
  })

  /** What a search finds: the sections, by their name or their words, then
   * the settings inside them, whose page shows as the value. A row reached
   * two ways shows once. */
  const matches = $derived.by(() => {
    const q = query.trim().toLowerCase()
    const words = (s: Section) =>
      [sectionLabel(s.id), ...(s.words ?? [s.id]).map((id) => `settings.${id}Keywords`)].map(
        (key) => t(key),
      )
    const rows = [
      ...sections
        .filter((s) => words(s).some((text) => text.toLowerCase().includes(q)))
        .map(sectionRow),
      ...settingsInside(sections)
        .map(([icon, label, id]): Found => ({
          icon,
          label: t(label),
          value: t(sectionLabel(id)),
          run: () => (page = id),
        }))
        .filter((r) => r.label.toLowerCase().includes(q)),
    ]
    return rows.filter((r, i) => rows.findIndex((o) => o.label === r.label) === i)
  })

  /** The page a page was opened from. */
  const parent = $derived(
    choice
      ? (sections.find((s) => s.groups.some((g) => g.items.includes(choice)))?.id ?? 'home')
      : section?.home === 'more'
        ? 'about'
        : 'home',
  )
  function back() {
    page = parent
    settings.message = ''
  }
  // a step for each page in between, as they were opened
  const onPage = $derived(page !== 'home')
  const deeper = $derived(onPage && parent !== 'home')
  $effect(() => {
    if (onPage) return onBack(back)
  })
  $effect(() => {
    if (deeper) return onBack(back)
  })

  // each page keeps its place: going back finds the list where it was left,
  // a page opened starts at its top
  let screen: HTMLDivElement | undefined = $state()
  const places: Record<string, number> = {}
  // the page as last drawn, apart from `page` which already moved on
  let shown = untrack(() => page)
  $effect.pre(() => {
    const next = page
    if (!screen || next === shown) return
    const box = screen
    places[shown] = box.scrollTop
    const returning = next in places
    shown = next
    void tick().then(() => (box.scrollTop = returning ? (places[next] ?? 0) : 0))
  })
</script>

{#snippet row(r: Found)}
  <ListRow icon={r.icon} label={r.label} value={r.value} onclick={r.run} />
{/snippet}

<div
  bind:this={screen}
  class="screen"
  role="dialog"
  aria-modal="true"
  aria-label={t('settings.title')}
  use:modal={{ onclose: close }}
>
  {#if settings.recoveryCode}
    <div class="page">
      <RecoveryKey code={settings.recoveryCode} done={() => settings.recoveryShown()} level="h1" />
    </div>
  {:else if page === 'home'}
    <header class="large">
      <h1>{t('settings.title')}</h1>
      <button
        class="icon-btn"
        aria-label={t('common.close')}
        title={t('common.close')}
        onclick={close}><Icon name="close" /></button
      >
    </header>
    <label class="search">
      <Icon name="search" size={16} />
      <input type="search" placeholder={t('settings.search')} bind:value={query} />
    </label>

    <div class="groups">
      {#if query.trim()}
        {#if matches.length}
          <Group>
            {#each matches as r (r.label)}{@render row(r)}{/each}
          </Group>
        {:else}
          <p class="empty">{t('list.noResults')}</p>
        {/if}
      {:else}
        {#each HOME as home (home)}
          <Group>
            {#each sections.filter((s) => s.home === home) as s (s.id)}{@render row(
                sectionRow(s),
              )}{/each}
          </Group>
        {/each}
      {/if}
    </div>
  {:else}
    <header class="bar">
      <button class="back" onclick={back}
        ><Icon name="back" size={20} /><span
          >{parent === 'home'
            ? t('settings.title')
            : t(sectionLabel(parent as Section['id']))}</span
        ></button
      >
      <b>{t(section ? sectionLabel(section.id) : page)}</b>
      <span></span>
    </header>

    <div class="groups page">
      {#if section}
        <SettingsSection {section} narrow {settings} onopen={(to) => (page = to)} {data} />
        {#if section.id === 'about' && more.length}
          <Group>
            {#each more as s (s.id)}{@render row(sectionRow(s))}{/each}
          </Group>
        {/if}
      {:else if choice}
        <Group>
          {#each choice.options() as option (option.label)}
            <Row
              label={option.label}
              help={option.help}
              checked={option.picked}
              onclick={option.pick}
            />
          {/each}
          {#if choice.extra?.shown()}
            <Row label={t(choice.extra.label)} opens onclick={choice.extra.run} />
          {/if}
        </Group>
      {/if}
    </div>
  {/if}

  {#if settings.message}<p class="message" role="status">
      <ErrorText error={settings.message} />
    </p>{/if}
</div>

<style>
  .screen {
    position: fixed;
    inset: 0;
    /* over the open note and its toolbar (30) and history (35), under the
       report button, toasts and dialogs (40 and up) */
    z-index: 38;
    overflow-y: auto;
    padding: 0 var(--space-4) var(--space-6);
    background: var(--color-bg);
  }
  .large {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-right: calc(var(--space-1) - var(--space-4));
    padding: var(--space-3) 0 var(--space-2);
  }
  h1 {
    margin: 0;
    font-size: var(--title-screen);
  }
  /* every page the same: groups one under the other, the same gap between */
  .groups {
    display: grid;
    align-content: start;
    gap: var(--space-5);
    min-width: 0;
    margin-top: var(--space-4);
  }
  .groups.page {
    margin-top: var(--space-1);
  }
  .groups > :global(*) {
    min-width: 0;
  }
  .page {
    padding-top: var(--space-1);
  }
  /* inside a page the names alone lead the rows: an icon on each said
     nothing more, and what is set stands on the right, under the name only
     when both do not fit */
  .screen .groups.page :global(.tile) {
    display: none;
  }
  .screen
    .groups.page
    :global(
      :is(.list-row, .settings-row, .choices, .under) + :is(.list-row, .settings-row)
    )::before {
    content: '';
    position: absolute;
    inset: 0 var(--space-4) auto;
    border-top: 1px solid var(--color-border);
  }
  .groups.page :global(.list-row .text) {
    flex-flow: row wrap;
    align-items: center;
    justify-content: space-between;
    column-gap: var(--space-3);
  }
  .groups.page :global(.settings-row .main) {
    justify-content: space-between;
  }
  .groups.page :global(.settings-row .text) {
    flex: 0 1 auto;
  }
  .empty {
    margin: 0 var(--space-4);
    color: var(--color-text-muted);
    font-size: 13px;
  }

  /* the settings groups (settings/ui/), shared with the desktop, on a phone:
     no panel, the rows flat on the page, as wide as the screen so a press
     shows across it, their text on the page's margin like the captions.
     Panels drawn by the pages themselves (.settings-panel) go the same way */
  .screen :global(section.group > .panel),
  .screen :global(.settings-panel) {
    margin-inline: calc(var(--space-4) * -1);
    border: 0;
    border-radius: 0;
    background: none;
  }
  .screen :global(.settings-panel) {
    padding-inline: var(--space-4);
  }
  .screen :global(section.group > h3) {
    margin: 0;
    color: var(--color-text-muted);
    font-size: 13px;
    font-weight: 600;
  }
  .screen :global(section.group > .note) {
    margin: 0;
    font-size: 13px;
  }
  /* a page's opening line lines up with the captions */
  .groups > :global(.settings-help),
  .screen :global(.sync-form > .settings-help) {
    margin: 0;
  }
  /* a name with its help line fits the height of a row without one */
  .screen :global(.settings-row),
  .screen :global(.field-row) {
    min-height: 52px;
    padding: var(--space-1) var(--space-4);
    font-size: 16px;
  }
  .screen :global(.settings-row .help) {
    font-size: 13px;
  }
  /* hairlines between rows on the page's margins */
  .screen :global(.settings-row + .settings-row)::before,
  .screen :global(.field-row + .field-row)::before,
  .screen :global(.settings-row + .field-row)::before,
  .screen :global(.field-row + .settings-row)::before {
    left: var(--space-4);
    right: var(--space-4);
  }
  /* on pure black a field among the flat rows is lost in the black: it
     takes its own fill, and the hairlines beside it would only double it */
  :global(:root[data-black='true']) .screen :global(.field-row > .field),
  :global(:root[data-black='true']) .screen :global(.field-row > * > .field) {
    padding: 0 var(--space-3);
    border: 1px solid transparent;
    border-radius: var(--radius-control);
    background-color: var(--control-fill);
  }
  :global(:root[data-black='true']) .screen :global(.field-row textarea.field) {
    padding: var(--space-2) var(--space-3);
  }
  :global(:root[data-black='true']) .screen :global(.field-row .field:focus) {
    border-color: var(--color-accent);
  }
  :global(:root[data-black='true']) .screen :global(.field-row:has(.field:focus-visible)) {
    box-shadow: none;
  }
  :global(:root[data-black='true']) .screen :global(.field-row + .field-row)::before,
  :global(:root[data-black='true']) .screen :global(.settings-row + .field-row)::before,
  :global(:root[data-black='true']) .screen :global(.field-row + .settings-row)::before {
    content: none;
  }
  /* a control too wide beside the name goes under it, not under the icon */
  .screen :global(.settings-row > .main) {
    display: flex;
    flex: 1 1 0;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-2) var(--space-3);
    min-width: 0;
  }
  .screen :global(.settings-row .control) {
    padding-block: var(--space-1);
  }
  /* a shared row with an icon (settings/ui/Row) gets the same tile, and its
     hairline starts after it. The tile is level with the first line, so a
     row whose control went under its name keeps it beside the name */
  .screen :global(.settings-row > .tile) {
    display: grid;
    align-self: flex-start;
    width: 30px;
    height: 30px;
    flex: none;
    margin-top: calc((52px - 30px) / 2 - var(--space-1));
    place-items: center;
    color: var(--color-accent);
  }
  .screen :global(.settings-row:has(> .tile))::before {
    left: calc(var(--space-4) + var(--space-3) + 30px);
  }
  .bar {
    position: sticky;
    top: 0;
    z-index: 1;
    display: grid;
    /* the back label keeps its whole text: with a long title or a wide font
       the title gives way, centered for as long as it fits */
    grid-template-columns: minmax(max-content, 1fr) minmax(0, auto) minmax(0, 1fr);
    column-gap: var(--space-2);
    align-items: center;
    min-height: 52px;
    margin: 0 calc(var(--space-4) * -1);
    padding: 0 var(--space-2);
    background: var(--color-bg);
  }
  .bar b {
    font-size: var(--title-dialog);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .back {
    justify-self: start;
    max-width: 100%;
    display: flex;
    align-items: center;
    gap: 2px;
    min-height: 44px;
    padding: 0 var(--space-2) 0 0;
    border: 0;
    background: none;
    color: var(--color-accent-text);
    font: inherit;
    font-size: 16px;
  }
  .back span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .message {
    margin: var(--space-4) var(--space-4) 0;
    color: var(--color-text-muted);
  }
</style>
