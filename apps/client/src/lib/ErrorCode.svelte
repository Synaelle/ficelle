<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- An error's code behind a Details button: there when someone needs to
     send it back, out of the way the rest of the time. -->
<script lang="ts">
  import { t } from './i18n.svelte'

  let { code }: { code: string } = $props()
  let open = $state(false)
</script>

{#if open}<span class="error-code">{t('common.errorCode', { code })}</span>{:else}<button
    class="details"
    onclick={() => (open = true)}>{t('common.errorDetails')}</button
  >{/if}

<style>
  .details {
    padding: 0;
    border: 0;
    background: none;
    color: var(--color-text-muted);
    font-size: inherit;
    text-decoration: underline;
    text-underline-offset: 2px;
  }
  @media (hover: hover) {
    .details:hover {
      color: var(--color-text);
    }
  }
</style>
