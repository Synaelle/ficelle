<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- An on and off switch for a settings Row, the phone's switch at desktop
     size. `label` names it for screen readers, the row shows the words. -->
<script lang="ts">
  let {
    checked = $bindable(false),
    label,
    disabled = false,
    onchange,
    drawn = false,
  }: {
    checked?: boolean
    label?: string
    disabled?: boolean
    /** Instead of binding: the new state, the parent decides. */
    onchange?: (on: boolean) => void
    /** Only the picture: the row around it is the button (Row's `on`). */
    drawn?: boolean
  } = $props()

  const first = checked
  /** Flipped since it was drawn: the knob slides from then on. */
  let moved = $state(false)
  $effect(() => {
    if (checked !== first) moved = true
  })

  function flip() {
    if (onchange) onchange(!checked)
    else checked = !checked
  }
</script>

{#if drawn}
  <span class="switch" class:on={checked} class:moved aria-hidden="true"><i></i></span>
{:else}
  <button
    class="switch"
    class:on={checked}
    class:moved
    role="switch"
    aria-checked={checked}
    aria-label={label}
    {disabled}
    onclick={flip}><i></i></button
  >
{/if}

<style>
  .switch {
    position: relative;
    width: 34px;
    height: 20px;
    flex: none;
    padding: 0;
    /* the room around the knob is a border: engines draw one as whole
       pixels, the same on every side, where an offset lands between two at
       the app's 110% size and the knob sat off centre */
    border: 2px solid var(--color-border-strong);
    border-radius: var(--radius-chip);
    background: var(--color-border-strong);
    cursor: pointer;
    transition:
      background var(--dur-fast) var(--ease-out),
      border-color var(--dur-fast) var(--ease-out);
  }
  .switch i {
    --slide: 14px;
    position: absolute;
    top: 0;
    bottom: 0;
    left: 0;
    width: 16px;
    border-radius: calc(var(--radius-chip) - 2px);
    background: var(--color-text);
  }
  .moved i {
    animation: switch-off var(--dur-fast) var(--ease-out);
  }
  .moved.on i {
    animation-name: switch-on;
  }
  @keyframes switch-on {
    from {
      transform: translateX(calc(-1 * var(--slide)));
    }
  }
  @keyframes switch-off {
    from {
      transform: translateX(var(--slide));
    }
  }
  /* the knob stretches towards the other side while pressed, then springs over */
  :global(:root[data-motion='on']) .moved i {
    animation-duration: 320ms;
    animation-timing-function: var(--ease-spring);
  }
  :global(:root[data-motion='on']) .switch i {
    transition: width var(--dur-fast) var(--ease-out);
  }
  :global(:root[data-motion='on'] button:active:not(:disabled)) .switch i,
  :global(:root[data-motion='on']) .switch:active:not(:disabled) i {
    width: 19px;
  }
  @media (prefers-reduced-motion: reduce) {
    .moved i {
      animation: none;
    }
  }
  /* on the light background a black knob weighs more than the label beside it */
  :global(:root[data-mode='light']) .switch:not(.on) i {
    background: var(--color-surface);
  }
  .switch.on {
    border-color: var(--color-accent);
    background: var(--color-accent);
  }
  .switch.on i {
    right: 0;
    left: auto;
    /* a light knob on the accent, in both modes */
    background: color-mix(in srgb, white 94%, var(--color-accent));
  }
  .switch:disabled {
    opacity: 0.5;
    cursor: default;
  }
  /* a little larger to read at arm's length, the finger's 44 px around it
     are empty room, not a bigger picture */
  @media (pointer: coarse) {
    .switch {
      width: 38px;
      height: 22px;
    }
    .switch i {
      --slide: 16px;
      width: 18px;
    }
    button.switch::after {
      content: '';
      position: absolute;
      inset: -13px -5px;
    }
  }
</style>
