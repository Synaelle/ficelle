<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- The report of an error nothing handled (lib/errorCatch): the error and
     the recent logs, cleaned, to copy and mail. Nothing is sent from here. -->
<script lang="ts">
  import { COPIED_MS } from './clipboard'
  import { brand } from '@app/brand'
  import { backend } from './backend'
  import { errorCatch } from './errorCatch.svelte'
  import Icon from './icons/Icon.svelte'
  import { t } from './i18n.svelte'
  import { modal } from './modal'
  import { recentLogs, scrub } from './recentLogs'
  import { workspace } from './workspace.svelte'

  let copied = $state(false)

  const code = errorCatch.shown?.code ?? ''
  // the titles of every note the list holds are taken out
  const report = scrub(
    [
      `${brand.displayName} ${__APP_VERSION__}, ${navigator.userAgent}`,
      [code, errorCatch.caught, errorCatch.where].filter(Boolean).join('\n'),
      recentLogs().join('\n'),
    ]
      .filter(Boolean)
      .join('\n\n'),
    workspace.notes.map((n) => n.title),
  )

  async function copy() {
    try {
      await navigator.clipboard.writeText(report)
      copied = true
      setTimeout(() => (copied = false), COPIED_MS)
    } catch {
      // the report stays on screen to select by hand
    }
  }

  const mail = () =>
    backend
      .openLink(
        `mailto:${brand.contactEmail}?subject=${encodeURIComponent(`${brand.displayName} ${code}`.trim())}`,
      )
      // without a mail app the address stays on screen
      .catch(() => undefined)

  const close = () => errorCatch.dismiss()
</script>

<div
  class="backdrop"
  role="presentation"
  data-no-shot
  onclick={(e) => e.target === e.currentTarget && close()}
>
  <div
    class="dialog"
    role="dialog"
    aria-modal="true"
    aria-labelledby="error-report-title"
    data-error-report
    use:modal={{ onclose: close }}
  >
    <header>
      <h2 id="error-report-title">{t('errorReport.title')}</h2>
      <button
        class="icon-btn"
        type="button"
        aria-label={t('common.close')}
        title={t('common.close')}
        onclick={close}><Icon name="close" /></button
      >
    </header>
    <p>{t('errorReport.intro', { address: brand.contactEmail })}</p>
    <details>
      <summary>{t('errorReport.holds')}</summary>
      <pre>{report}</pre>
    </details>
    <div class="actions">
      <button class="btn primary" type="button" data-autofocus="" onclick={copy}
        >{copied ? t('settings.contactCopied') : t('errorReport.copy')}</button
      >
      <button class="btn" type="button" onclick={mail}>{t('errorReport.mail')}</button>
    </div>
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
    width: min(480px, 100%);
    max-height: calc(var(--window-height) - 2 * var(--space-4));
    overflow-y: auto;
    display: grid;
    /* a long line of the report wraps instead of widening the window */
    grid-template-columns: minmax(0, 1fr);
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
  }
  details {
    font-size: 13px;
  }
  summary {
    cursor: pointer;
    color: var(--color-accent-text);
  }
  pre {
    max-height: 240px;
    overflow: auto;
    margin: var(--space-2) 0 0;
    padding: var(--space-2);
    background: var(--color-surface-2);
    border-radius: var(--radius-control, 4px);
    font-size: 12px;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .actions {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: var(--space-2);
  }
</style>
