<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- A note's row a finger slides: to the right pins it, to the left shows its
     tags and the trash, all the way left sends it there. The note's menu has
     the same for whoever never finds the swipe. The row itself, with the
     class `swipe-content`, is the list's. -->
<script module lang="ts">
  /** The note whose actions show, one at a time. */
  let swiped: string | null = $state(null)
  let closingTap = false

  /** Whether a tap on a row only puts the one left open back. */
  export function swipeClosed(): boolean {
    const closed = closingTap || swiped !== null
    closingTap = false
    swiped = null
    return closed
  }
</script>

<script lang="ts">
  import type { Snippet } from 'svelte'
  import { swipeRow } from '../lib/gestures'
  import { thud } from '../lib/haptics'
  import { t } from '../lib/i18n.svelte'
  import Icon from '../lib/icons/Icon.svelte'
  import { tagItems } from '../lib/noteMenu'
  import { overlay } from '../lib/overlay.svelte'
  import { workspace } from '../lib/workspace.svelte'

  let {
    note,
    disabled = false,
    children,
  }: {
    note: { id: string; pinned: boolean; tags: string[] }
    /** In the trash there is nothing to swipe to. */
    disabled?: boolean
    children: Snippet
  } = $props()

  /** Two actions of 56 px, a comfortable touch size. */
  const REVEAL = 112
  const open = $derived(swiped === note.id)
  let box: HTMLDivElement | undefined = $state()

  // a touch anywhere outside the open row puts it back
  $effect(() => {
    if (!open) return
    const close = (event: PointerEvent) => {
      const target = event.target as Element
      if (box?.contains(target)) return
      swiped = null
      // the tap only closes, it does not also open the row it landed on
      closingTap = target.closest('.swipe') !== null
    }
    window.addEventListener('pointerdown', close, true)
    return () => window.removeEventListener('pointerdown', close, true)
  })

  function act(run: () => void) {
    swiped = null
    run()
  }
  const trash = () => act(() => void workspace.trash(note.id))

  function showTags(event: MouseEvent) {
    overlay.openMenuBelow(event.currentTarget as HTMLElement, tagItems(note.id, note.tags))
    swiped = null
  }
</script>

<div
  class="swipe"
  bind:this={box}
  use:swipeRow={{
    disabled,
    revealWidth: REVEAL,
    open,
    onOpen: () => (swiped = note.id),
    onClose: () => open && (swiped = null),
    onFull: () => {
      thud()
      trash()
    },
    onRight: () => {
      thud()
      act(() => void workspace.togglePin(note.id, !note.pinned))
    },
  }}
>
  {#if !disabled}
    <div class="swipe-pin" aria-hidden="true"><Icon name="pin" /></div>
    <!-- pinning is the swipe the other way -->
    <div class="swipe-actions">
      <button
        tabindex={open ? 0 : -1}
        aria-label={t('note.tags')}
        title={t('note.tags')}
        onclick={showTags}
      >
        <Icon name="tag" />
      </button>
      <button
        class="trash"
        tabindex={open ? 0 : -1}
        aria-label={t('note.trash')}
        title={t('note.trash')}
        onclick={trash}
      >
        <Icon name="trash" />
      </button>
    </div>
  {/if}
  {@render children()}
</div>

<style>
  .swipe {
    position: relative;
    overflow: hidden;
    border-radius: var(--radius-control);
    /* sideways moves reach the swipe, up and down still scroll */
    touch-action: pan-y;
  }
  .swipe > :global(.swipe-content) {
    position: relative;
    /* the wrapper rounds and clips both layers, a rounded row alone let the
       pin colour behind it show at the corners */
    border-radius: 0;
  }
  .swipe-pin,
  .swipe-actions {
    position: absolute;
    inset: 0;
    display: flex;
  }
  .swipe:not(:global(.revealed)) > .swipe-pin,
  .swipe:not(:global(.revealed)) > .swipe-actions {
    visibility: hidden;
  }
  .swipe-pin {
    align-items: center;
    padding-left: var(--space-5);
    background: var(--color-accent);
    color: var(--color-accent-on);
  }
  .swipe-actions {
    justify-content: flex-end;
  }
  .swipe-actions button {
    touch-action: pan-y;
    width: 56px;
    display: grid;
    place-items: center;
    align-content: center;
    gap: 2px;
    padding: 0 var(--space-1);
    border: 0;
    font-size: 12px;
    color: var(--color-text);
    background: var(--color-surface-2);
  }
  .swipe-actions .trash {
    background: var(--color-danger);
    color: var(--color-bg);
  }
</style>
