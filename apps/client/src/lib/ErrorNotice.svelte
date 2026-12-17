<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- An error nothing handled: a card in the toasts' corner offering to
     report it (lib/errorCatch). -->
<script lang="ts">
  import { errorCatch } from './errorCatch.svelte'
  import ErrorText from './ErrorText.svelte'
  import Icon from './icons/Icon.svelte'
  import { t } from './i18n.svelte'
</script>

{#if errorCatch.shown && !errorCatch.open && !errorCatch.shooting}
  <div class="notice" data-error-notice data-no-shot>
    <span class="text"><ErrorText error={errorCatch.shown} /></span>
    <button class="btn small" onclick={() => void errorCatch.report()}
      >{t('errorReport.report')}</button
    >
    <button
      class="icon-btn"
      aria-label={t('common.close')}
      title={t('common.close')}
      onclick={() => errorCatch.dismiss()}><Icon name="close" size={14} /></button
    >
  </div>
{/if}

<style>
  /* in the toasts' corner, which places it */
  .notice {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-2);
    padding: var(--space-2) var(--space-2) var(--space-2) var(--space-3);
    border: 1px solid var(--color-border-strong);
    border-radius: var(--radius-popover);
    background: var(--color-surface-2);
    box-shadow: var(--shadow-popover);
    pointer-events: auto;
  }
  /* the message keeps room for a few words, else the buttons go under it */
  .text {
    flex: 1 1 12rem;
    min-width: 0;
  }
  .small {
    padding: 2px var(--space-2);
    font-size: 12px;
  }
</style>
