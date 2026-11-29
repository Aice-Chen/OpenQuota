<script lang="ts">
  import Icon from '../Icon.svelte';
  import { t } from '../i18n.svelte';
  import { formatMetricNumber } from '../metricFormat';
  import type { ProviderCatalogIndex } from '../metrics';
  import { buildEnabledFamilySpendProviders } from '../multiAccount';
  import { projectSpend } from '../totalSpend';
  import type { AppSettings, UsageHistory, UsageViewState } from '../types';

  interface Props {
    viewState: UsageViewState;
    settings: AppSettings;
    catalog: ProviderCatalogIndex;
    onOpenAnalytics: () => void;
  }

  let { viewState, settings, catalog, onOpenAnalytics }: Props = $props();

  const emptyUsage: UsageHistory = {
    today: null,
    yesterday: null,
    last30Days: null,
    daily: [],
    unknownModels: [],
  };

  const providerUsage = $derived(
    buildEnabledFamilySpendProviders(settings, catalog, viewState, emptyUsage),
  );

  const costProjection = $derived(projectSpend(providerUsage, 'today', 'cost'));
  const tokenProjection = $derived(projectSpend(providerUsage, 'today', 'tokens'));

  const formattedCost = $derived(
    costProjection.centerValue !== null
      ? formatMetricNumber(costProjection.centerValue, 'dollars', 'row')
      : null,
  );
  const formattedTokens = $derived(
    tokenProjection.centerValue !== null
      ? `${formatMetricNumber(tokenProjection.centerValue, 'count', 'row')} tok`
      : null,
  );
  const hasAnyUsage = $derived(formattedCost !== null || formattedTokens !== null);
</script>

<button
  type="button"
  class="tray-today-summary"
  data-total-spend
  title={t('tray.openAnalytics')}
  aria-label={t('tray.openAnalytics')}
  onclick={onOpenAnalytics}
>
  <span class="tray-today-summary__label">{t('tray.todaySummary')}</span>
  <span class="tray-today-summary__values">
    {#if hasAnyUsage}
      {#if formattedCost !== null}
        <strong class="tray-today-summary__cost">{formattedCost}</strong>
      {/if}
      {#if formattedCost !== null && formattedTokens !== null}
        <span class="tray-today-summary__sep" aria-hidden="true">·</span>
      {/if}
      {#if formattedTokens !== null}
        <span class="tray-today-summary__tokens">{formattedTokens}</span>
      {/if}
    {:else}
      <span class="tray-today-summary__empty">{t('tray.todayEmpty')}</span>
    {/if}
    <span class="tray-today-summary__chevron" aria-hidden="true">
      <Icon name="chevron-right" size={12} strokeWidth={2.1} />
    </span>
  </span>
</button>

<style>
  :global {
    .tray-today-summary {
      display: flex;
      width: 100%;
      min-height: 34px;
      align-items: center;
      justify-content: space-between;
      gap: 8px;
      margin: 0 0 10px;
      padding: 0 10px 0 11px;
      border: 1px solid color-mix(in srgb, var(--text) 6%, transparent);
      border-radius: 10px;
      color: var(--text);
      background: var(--card);
      font-family: inherit;
      font-variant-numeric: tabular-nums;
      text-align: left;
      cursor: pointer;
      transition:
        background-color var(--motion-switch),
        border-color var(--motion-switch);
    }

    .tray-today-summary:hover {
      border-color: color-mix(in srgb, var(--text) 12%, transparent);
      background: var(--card-hover);
    }

    .tray-today-summary:focus-visible {
      outline: 2px solid color-mix(in srgb, var(--meter-fill) 68%, transparent);
      outline-offset: 1px;
    }

    .tray-today-summary__label {
      flex: 0 0 auto;
      color: var(--secondary);
      font-size: 11.5px;
      font-weight: 600;
      line-height: 16px;
      white-space: nowrap;
    }

    .tray-today-summary__values {
      display: inline-flex;
      min-width: 0;
      align-items: center;
      justify-content: flex-end;
      gap: 5px;
      overflow: hidden;
    }

    .tray-today-summary__cost {
      color: var(--text);
      font-size: 12.5px;
      font-weight: 650;
      line-height: 16px;
      white-space: nowrap;
    }

    .tray-today-summary__sep {
      color: var(--tertiary);
      font-size: 11px;
      line-height: 1;
    }

    .tray-today-summary__tokens {
      color: var(--secondary);
      font-size: 11.5px;
      font-weight: 500;
      line-height: 16px;
      white-space: nowrap;
    }

    .tray-today-summary__empty {
      overflow: hidden;
      color: var(--tertiary);
      font-size: 11.5px;
      font-weight: 450;
      line-height: 16px;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .tray-today-summary__chevron {
      display: grid;
      flex: 0 0 12px;
      color: var(--tertiary);
      place-items: center;
      transition:
        color 120ms ease,
        transform 120ms ease;
    }

    .tray-today-summary:hover .tray-today-summary__chevron {
      color: var(--secondary);
      transform: translateX(1px);
    }

    :root[data-density='compact'] .tray-today-summary {
      min-height: 32px;
      margin-bottom: 8px;
      padding: 0 9px 0 10px;
    }
  }
</style>
