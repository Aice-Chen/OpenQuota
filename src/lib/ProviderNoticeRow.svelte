<script lang="ts">
  import Icon from './Icon.svelte';
  import { translateBackendText } from './i18n.svelte';
  import type { ProviderNotice } from './types';

  interface Props {
    notice: ProviderNotice;
  }

  let { notice }: Props = $props();
</script>

<div class="ui-callout ui-callout--{notice.tone} provider-notice-row" role="status">
  <span class="ui-callout__icon" aria-hidden="true">
    <Icon name={notice.tone === 'info' ? 'about' : 'warning'} size={14} strokeWidth={2} />
  </span>
  <span class="ui-callout__body"
    ><strong>{translateBackendText(notice.title)}</strong><small
      >{translateBackendText(notice.message)}</small
    ></span
  >
</div>

<style>
  :global {
    .provider-notice-row {
      margin: 4px 9px;
    }

    :root[data-density='compact'] .provider-notice-row {
      margin: 3px 8px;
    }
  }
</style>
