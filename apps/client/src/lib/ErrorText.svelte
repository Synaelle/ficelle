<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- An error's reason and, behind Details, its code (lib/errors), inside the
     line or card that shows it. A plain text, like a field to fill in, shows as it is. -->
<script lang="ts">
  import ErrorCode from './ErrorCode.svelte'
  import { hasCode, type ShownError } from './errors'

  let { error }: { error: ShownError | string } = $props()
</script>

{#if typeof error === 'string'}{error}{:else}{error.reason}
  {#if hasCode(error)}<ErrorCode code={error.code} />{/if}{/if}
