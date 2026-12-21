<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- The Arch package's update while pacman installs it: what pacman says, line
     by line, until the app restarts. Nothing closes it, pacman cannot be
     stopped halfway. The system's password window opens over it. -->
<script lang="ts">
  import { appUpdates } from './appUpdate.svelte'
  import { t } from './i18n.svelte'
  import { modal } from './modal'

  let { run }: { run: { version: string; lines: string[] } } = $props()

  let log: HTMLElement | undefined = $state()

  const status = $derived(
    appUpdates.installed
      ? t('appUpdate.restarting')
      : run.lines.length
        ? t('appUpdate.installing')
        : t('appUpdate.waitingPassword'),
  )

  // the newest line stays in sight
  $effect(() => {
    if (run.lines.length && log) log.scrollTop = log.scrollHeight
  })
</script>

<div class="backdrop" role="presentation">
  <div
    class="dialog"
    role="dialog"
    aria-modal="true"
    aria-labelledby="package-install-title"
    aria-busy="true"
    use:modal
  >
    <h2 id="package-install-title">{t('appUpdate.installingVersion', { version: run.version })}</h2>
    <div class="now">
      <progress aria-labelledby="package-install-title"></progress>
      <span role="status">{status}</span>
    </div>
    <pre class="log" lang="en" bind:this={log}>{run.lines.join('\n')}</pre>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 70;
    display: grid;
    place-items: center;
    padding: var(--space-4);
    background: var(--backdrop);
  }
  .dialog {
    width: min(520px, 100%);
    display: grid;
    gap: var(--space-3);
    padding: var(--space-5);
    border: 1px solid var(--color-border-strong);
    border-radius: var(--radius-window);
    background: var(--color-surface);
    /* nothing inside takes the focus, so the dialog has it, unringed */
    outline: none;
  }
  h2 {
    margin: 0;
    font-size: var(--title-dialog);
  }
  .now {
    display: grid;
    gap: var(--space-1);
    color: var(--color-text-muted);
    font-size: 13px;
  }
  progress {
    width: 100%;
    height: 6px;
    accent-color: var(--color-accent);
  }
  /* as tall from the start, so the window does not grow with each line */
  .log {
    height: 14em;
    margin: 0;
    overflow-y: auto;
    padding: var(--space-2) var(--space-3);
    border-radius: calc(var(--radius-popover) / 2);
    background: color-mix(in srgb, var(--color-text) 6%, transparent);
    font-family: var(--font-mono);
    font-size: 13px;
    line-height: 1.45;
    overflow-wrap: anywhere;
    white-space: pre-wrap;
  }
</style>
