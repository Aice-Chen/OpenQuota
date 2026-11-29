<script lang="ts">
  import { tick } from 'svelte';
  import Icon from '../Icon.svelte';
  import { t, translateBackendText, translateMetricLabel } from '../i18n.svelte';
  import type { ProviderCatalogIndex } from '../metrics';
  import {
    familyAccountLayouts,
    familyPrimaryProviders,
    isAccountProviderId,
    providerFamily,
    resolveAccountCapsuleLabel,
  } from '../multiAccount';
  import ProviderIcon from '../ProviderIcon.svelte';
  import ProviderNoticeRow from '../ProviderNoticeRow.svelte';
  import QuotaMetric from '../QuotaMetric.svelte';
  import StatusMetric from '../StatusMetric.svelte';
  import ValueMetric from '../ValueMetric.svelte';
  import type {
    AppSettings,
    DashboardSection,
    MetricLayout,
    ProviderLayout,
    ProviderSnapshot,
    QuotaWindow,
    StatusMetric as StatusMetricData,
    UsageHistory,
    UsageViewState,
    ValueMetric as ValueMetricData,
  } from '../types';

  interface Props {
    viewState: UsageViewState;
    settings: AppSettings;
    now: number;
    catalog: ProviderCatalogIndex;
    onSettingsChange: (settings: AppSettings) => void;
    onRefreshProvider: (providerId: string) => void | Promise<void>;
    onOpenDashboard: (section: DashboardSection) => void;
  }

  let {
    viewState,
    settings,
    now,
    catalog,
    onSettingsChange,
    onRefreshProvider,
    onOpenDashboard,
  }: Props = $props();

  const emptyUsage: UsageHistory = {
    today: null,
    yesterday: null,
    last30Days: null,
    daily: [],
    unknownModels: [],
  };

  function emptyProviderSnapshot(providerId: string): ProviderSnapshot {
    return {
      providerId,
      plan: null,
      quotas: [],
      valueMetrics: [],
      statusMetrics: [],
      notices: [],
      usage: emptyUsage,
      warnings: [],
      refreshedAt: '1970-01-01T00:00:00.000Z',
    };
  }

  type RenderedMetricItem =
    | { key: string; kind: 'quota'; quota: QuotaWindow; isSessionWindow: boolean }
    | { key: string; kind: 'value'; label: string; metric: ValueMetricData | null }
    | { key: string; kind: 'status'; label: string; metric: StatusMetricData | null }
    | { key: string; kind: 'noDataQuota'; label: string };

  function legacyDollarValueMetric(quota: QuotaWindow): ValueMetricData {
    return {
      id: quota.id,
      label: quota.label,
      values:
        quota.limitValue !== null && quota.limitValue > 0
          ? [
              {
                number: quota.usedValue ?? 0,
                kind: 'dollars',
                label: 'used',
                estimated: false,
              },
              {
                number: quota.limitValue,
                kind: 'dollars',
                label: 'limit',
                estimated: false,
              },
            ]
          : [
              {
                number: quota.usedValue ?? 0,
                kind: 'dollars',
                label: 'spent',
                estimated: false,
              },
            ],
      expiriesAt: [],
    };
  }

  function buildAccountMetrics(
    accountLayout: ProviderLayout,
    familyLayout: ProviderLayout,
    snapshot: ProviderSnapshot,
    hasSnapshot: boolean,
  ): RenderedMetricItem[] {
    const accountDef = catalog.provider(accountLayout.id);
    const familyDef = catalog.provider(familyLayout.id) ?? accountDef;
    const rawLayouts: MetricLayout[] =
      accountLayout.metrics.length > 0 ? accountLayout.metrics : familyLayout.metrics;

    const snapshotQuotaIds = new Set(snapshot.quotas.map((q) => q.id));
    const snapshotValueIds = new Set(snapshot.valueMetrics.map((m) => m.id));
    const snapshotStatusIds = new Set(snapshot.statusMetrics.map((m) => m.id));

    const hideAbsentMetric = (metricId: string) => {
      if (!hasSnapshot) return false;
      const metricDef = catalog.metric(metricId);
      if (metricDef?.source.kind === 'quota') {
        if (
          snapshot.quotas.length === 0 &&
          snapshot.valueMetrics.length === 0 &&
          snapshot.statusMetrics.length === 0
        ) {
          return false;
        }
        return !snapshotQuotaIds.has(metricDef.source.sourceId);
      }
      if (metricDef?.source.kind === 'quotaOrValue') {
        return (
          !snapshotQuotaIds.has(metricDef.source.sourceId) &&
          !snapshotValueIds.has(metricDef.source.sourceId)
        );
      }
      if (metricDef?.source.kind === 'value') {
        return !snapshotValueIds.has(metricDef.source.sourceId);
      }
      if (metricDef?.source.kind === 'status') {
        return !snapshotStatusIds.has(metricDef.source.sourceId);
      }
      return true;
    };

    const realTimeLayouts = rawLayouts.filter((layout) => {
      if (!layout.enabled) return false;
      const def = catalog.metric(layout.id);
      if (!def) return false;
      const kind = def.source.kind;
      if (kind !== 'quota' && kind !== 'quotaOrValue' && kind !== 'value' && kind !== 'status') {
        return false;
      }
      return !hideAbsentMetric(layout.id);
    });

    const alwaysLayouts = realTimeLayouts.filter((layout) => layout.section === 'alwaysVisible');
    const selectedLayouts = alwaysLayouts.length > 0 ? alwaysLayouts : realTimeLayouts;

    const coveredQuotaSourceIds = new Set(
      (accountDef?.metrics ?? familyDef?.metrics ?? [])
        .map((metricDef) =>
          metricDef.source.kind === 'quota' || metricDef.source.kind === 'quotaOrValue'
            ? metricDef.source.sourceId
            : null,
        )
        .filter((sourceId): sourceId is string => sourceId !== null),
    );

    const items: RenderedMetricItem[] = [];
    const renderedQuotaIds: string[] = [];

    for (const layout of selectedLayouts) {
      const def = catalog.metric(layout.id);
      if (!def) continue;
      const displayLabel = translateMetricLabel(def.label);
      const source = def.source;

      if (source.kind === 'quota' || source.kind === 'quotaOrValue') {
        const directValue =
          source.kind === 'quotaOrValue'
            ? (snapshot.valueMetrics.find((v) => v.id === source.sourceId) ?? null)
            : null;
        const quota = snapshot.quotas.find((q) => q.id === source.sourceId);

        if (directValue) {
          items.push({ key: layout.id, kind: 'value', label: displayLabel, metric: directValue });
        } else if (
          source.kind === 'quotaOrValue' &&
          quota?.format === 'dollars' &&
          quota.usedValue !== null &&
          quota.resetsAt === null
        ) {
          items.push({
            key: layout.id,
            kind: 'value',
            label: displayLabel,
            metric: legacyDollarValueMetric(quota),
          });
        } else if (quota) {
          renderedQuotaIds.push(quota.id);
          items.push({
            key: layout.id,
            kind: 'quota',
            quota,
            isSessionWindow: source.sessionWindow,
          });
        } else if (!hasSnapshot) {
          items.push({ key: layout.id, kind: 'noDataQuota', label: displayLabel });
        }
      } else if (source.kind === 'value') {
        const metric = snapshot.valueMetrics.find((v) => v.id === source.sourceId) ?? null;
        if (metric || !hasSnapshot) {
          items.push({ key: layout.id, kind: 'value', label: displayLabel, metric });
        }
      } else if (source.kind === 'status') {
        const metric = snapshot.statusMetrics.find((s) => s.id === source.sourceId) ?? null;
        if (metric || !hasSnapshot) {
          items.push({ key: layout.id, kind: 'status', label: displayLabel, metric });
        }
      }
    }

    const supportsDynamicQuotas = Boolean(
      accountDef?.dynamicQuotas || familyDef?.dynamicQuotas || rawLayouts.length === 0,
    );
    if (supportsDynamicQuotas) {
      for (const quota of snapshot.quotas) {
        if (renderedQuotaIds.includes(quota.id)) continue;
        if (rawLayouts.length > 0 && coveredQuotaSourceIds.has(quota.id)) continue;
        items.push({
          key: `dyn:${quota.id}`,
          kind: 'quota',
          quota,
          isSessionWindow: quota.periodSeconds <= 5 * 3600,
        });
      }
    }

    if (items.length === 0 && hasSnapshot && rawLayouts.length === 0) {
      for (const valueMetric of snapshot.valueMetrics) {
        items.push({
          key: `val:${valueMetric.id}`,
          kind: 'value',
          label: translateMetricLabel(valueMetric.label),
          metric: valueMetric,
        });
      }
      for (const statusMetric of snapshot.statusMetrics) {
        items.push({
          key: `status:${statusMetric.id}`,
          kind: 'status',
          label: translateMetricLabel(statusMetric.label),
          metric: statusMetric,
        });
      }
    }

    return items;
  }

  const accountCards = $derived.by(() => {
    const enabledFamilies = familyPrimaryProviders(settings, catalog, true);
    return enabledFamilies.flatMap((familyLayout) => {
      const familyId = providerFamily(familyLayout.id);
      const familyDisplayName = catalog.displayName(familyId, settings.providerNames);
      const accounts = familyAccountLayouts(settings, catalog, familyId, true);

      return accounts.map((accountLayout, index) => {
        const accountId = accountLayout.id;
        const state = viewState.providers[accountId];
        const hasSnapshot = Boolean(state?.snapshot);
        const snapshot = state?.snapshot ?? emptyProviderSnapshot(accountId);
        const rawLabel = resolveAccountCapsuleLabel(
          accountId,
          index,
          familyDisplayName,
          settings,
          state,
          catalog,
        );
        const showAccountLabel =
          accounts.length > 1 ||
          Boolean(settings.accountNames?.[accountId]?.trim()) ||
          Boolean(state?.accountLabel?.trim()) ||
          isAccountProviderId(accountId);
        const accountBadgeLabel =
          showAccountLabel && rawLabel !== familyDisplayName ? rawLabel : null;
        const cardTitle = accountBadgeLabel
          ? `${familyDisplayName} · ${accountBadgeLabel}`
          : familyDisplayName;

        const metrics =
          !hasSnapshot && state?.error
            ? []
            : buildAccountMetrics(accountLayout, familyLayout, snapshot, hasSnapshot);

        return {
          accountId,
          familyId,
          familyDisplayName,
          accountBadgeLabel,
          cardTitle,
          state,
          hasSnapshot,
          snapshot,
          metrics,
          activeAccount: Boolean(state?.activeAccount),
        };
      });
    });
  });

  function stalenessTooltip(refreshedAt: string) {
    const elapsedSeconds = Math.max(0, Math.floor((now - Date.parse(refreshedAt)) / 1000));
    if (!Number.isFinite(elapsedSeconds)) return t('dashboard.lastUpdateUnavailable');
    if (elapsedSeconds < 60) return t('dashboard.lastUpdatedMoments');
    const minutes = Math.floor(elapsedSeconds / 60);
    if (minutes < 60) return t('dashboard.lastUpdatedMinutes', { minutes });
    const hours = Math.floor(minutes / 60);
    const remainingMinutes = minutes % 60;
    return remainingMinutes
      ? t('dashboard.lastUpdatedHoursMinutes', { hours, minutes: remainingMinutes })
      : t('dashboard.lastUpdatedHours', { hours });
  }

  async function retryAccount(event: MouseEvent, accountId: string, refreshing: boolean) {
    if (refreshing) return;
    const button = event.currentTarget as HTMLButtonElement;
    const providerSection = button.closest<HTMLElement>('.provider-section');
    await onRefreshProvider(accountId);
    await tick();
    if (!button.isConnected) providerSection?.focus({ preventScroll: true });
  }

  function toggleUsageDisplay() {
    onSettingsChange({
      ...settings,
      usageDisplay: settings.usageDisplay === 'used' ? 'left' : 'used',
    });
  }

  function toggleResetDisplay() {
    onSettingsChange({
      ...settings,
      resetDisplay: settings.resetDisplay === 'countdown' ? 'exact' : 'countdown',
    });
  }
</script>

{#if accountCards.length === 0}
  <section class="tray-empty-card">
    <p>{t('dashboard.empty')}</p>
    <button
      type="button"
      class="tray-empty-card__action"
      onclick={() => onOpenDashboard('customize')}
    >
      <Icon name="sliders" size={13} strokeWidth={2} />
      <span>{t('dashboard.openCustomize')}</span>
    </button>
  </section>
{:else}
  {#each accountCards as card (card.accountId)}
    <section
      class="provider-section tray-account-section"
      data-provider-id={card.accountId}
      role="group"
      tabindex="-1"
      aria-label={t('dashboard.providerAria', { name: card.cardTitle })}
    >
      <header class="provider-header tray-account-header">
        <span class="provider-mark"><ProviderIcon providerId={card.accountId} size={15} /></span>
        <h1 class="tray-account-title">
          <span class="tray-account-title__provider">{card.familyDisplayName}</span>
          {#if card.accountBadgeLabel}
            <span class="tray-account-title__sep" aria-hidden="true">·</span>
            <span class="tray-account-title__account">{card.accountBadgeLabel}</span>
          {/if}
        </h1>
        {#if card.snapshot.plan}
          <span class="plan">{card.snapshot.plan}</span>
        {/if}
        {#if card.activeAccount}
          <span class="tray-active-badge" data-active-account="true">
            <i class="tray-active-badge__dot" aria-hidden="true"></i>
            <span>{t('tray.activeAccount')}</span>
          </span>
        {/if}
        <span class="tray-account-actions">
          {#if card.hasSnapshot && card.state?.stale}
            <span class="status-badge" data-tooltip={stalenessTooltip(card.snapshot.refreshedAt)}>
              {t('dashboard.outdated')}<span class="sr-only"
                >. {stalenessTooltip(card.snapshot.refreshedAt)}</span
              >
            </span>
          {/if}
          {#if !card.state?.refreshing && !card.state?.error && card.snapshot.warnings.length > 0}
            <span
              class="provider-warning"
              role="status"
              data-tooltip={card.snapshot.warnings.map(translateBackendText).join('\n')}
              aria-label={card.snapshot.warnings.map(translateBackendText).join(' ')}
            >
              <Icon name="warning" size={12} strokeWidth={2} />
              <span class="sr-only"
                >{card.snapshot.warnings.map(translateBackendText).join(' ')}</span
              >
            </span>
          {/if}
          <button
            type="button"
            class="tray-card-refresh"
            class:tray-card-refresh--spinning={Boolean(card.state?.refreshing)}
            disabled={Boolean(card.state?.refreshing)}
            aria-label={card.state?.refreshing
              ? t('dashboard.refreshing')
              : t('dashboard.refreshProvider', { name: card.cardTitle })}
            data-tooltip={t('dashboard.refreshProvider', { name: card.cardTitle })}
            onclick={() => void onRefreshProvider(card.accountId)}
          >
            <Icon name="refresh" size={12} strokeWidth={2} />
          </button>
        </span>
      </header>

      <section
        class="provider-card"
        aria-label={t('dashboard.providerUsageAria', { name: card.cardTitle })}
        aria-busy={card.state?.refreshing ? 'true' : undefined}
      >
        {#each card.snapshot.notices as notice (notice.id)}
          <ProviderNoticeRow {notice} />
        {/each}

        {#if card.state?.error}
          <div class="ui-callout ui-callout--error provider-error-row">
            <span class="ui-callout__icon" aria-hidden="true">
              <Icon name="alert-circle" size={14} strokeWidth={2} />
            </span>
            <span class="ui-callout__body">
              <strong class="provider-error-row__message" role="alert">
                {translateBackendText(card.state.error)}
              </strong>
            </span>
            <span class="ui-callout__actions">
              {#if catalog.supportsApiKeyConfiguration(card.familyId) && (card.state.errorKind === 'authentication' || card.state.errorKind === 'permission' || card.state.errorKind === 'credentialStorage')}
                <button
                  type="button"
                  aria-label={t('dashboard.configureProvider', { name: card.cardTitle })}
                  onclick={() => onOpenDashboard('settings')}
                >
                  {t('common.configure')}
                </button>
              {/if}
              <button
                type="button"
                aria-label={card.state.refreshing
                  ? t('dashboard.retryingProvider', { name: card.cardTitle })
                  : t('dashboard.retryProvider', { name: card.cardTitle })}
                aria-disabled={card.state.refreshing}
                onclick={(event) =>
                  void retryAccount(event, card.accountId, Boolean(card.state?.refreshing))}
              >
                {card.state.refreshing ? t('common.retrying') : t('common.retry')}
              </button>
            </span>
          </div>
        {/if}

        {#each card.metrics as item (item.key)}
          {#if item.kind === 'quota'}
            <QuotaMetric
              quota={item.quota}
              {now}
              usageDisplay={settings.usageDisplay}
              resetDisplay={settings.resetDisplay}
              timeFormat={settings.timeFormat}
              alwaysShowPacing={settings.alwaysShowPacing}
              isSessionWindow={item.isSessionWindow}
              onToggleUsage={toggleUsageDisplay}
              onToggleReset={toggleResetDisplay}
            />
          {:else if item.kind === 'value'}
            <ValueMetric
              label={item.label}
              metric={item.metric}
              {now}
              resetDisplay={settings.resetDisplay}
              timeFormat={settings.timeFormat}
            />
          {:else if item.kind === 'status'}
            <StatusMetric label={item.label} metric={item.metric} />
          {:else if item.kind === 'noDataQuota'}
            <section
              class="metric metric--no-data"
              aria-label={t('quota.aria', { label: item.label })}
            >
              <div class="metric__heading"><h2>{item.label}</h2></div>
              <div class="meter-shell">
                <div
                  class="meter"
                  role="progressbar"
                  aria-label={t('quota.usedAria', { label: item.label })}
                  aria-valuemin="0"
                  aria-valuemax="100"
                  aria-valuenow="0"
                ></div>
              </div>
              <div class="metric__reading">
                <span>{t('common.noData')}</span><span>{t('quota.resetUnavailable')}</span>
              </div>
            </section>
          {/if}
        {/each}
      </section>
    </section>
  {/each}
{/if}

<style>
  .provider-section:focus-visible {
    border-radius: 9px;
    outline: 2px solid var(--meter-fill);
    outline-offset: 2px;
  }

  :global {
    .tray-account-header {
      display: flex;
      min-height: 22px;
      align-items: center;
      gap: 6px;
      margin-bottom: 5px;
      padding: 0 2px;
    }

    .tray-account-header .provider-mark {
      display: inline-flex;
      width: 15px;
      height: 18px;
      flex: 0 0 15px;
      align-items: center;
      justify-content: center;
      margin-left: 0;
      color: var(--text);
    }

    .tray-account-title {
      display: inline-flex;
      min-width: 0;
      align-items: baseline;
      gap: 4px;
      margin: 0;
      overflow: hidden;
      font-size: 13px;
      font-weight: 600;
      line-height: 18px;
      letter-spacing: 0.01em;
    }

    .tray-account-title__provider {
      flex: 0 0 auto;
      white-space: nowrap;
    }

    .tray-account-title__sep {
      flex: 0 0 auto;
      color: var(--tertiary);
      font-weight: 500;
    }

    .tray-account-title__account {
      min-width: 0;
      overflow: hidden;
      color: var(--secondary);
      font-size: 12px;
      font-weight: 500;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .plan {
      display: inline-flex;
      height: 17px;
      flex: 0 0 auto;
      align-items: center;
      padding: 0 6px;
      border-radius: 999px;
      color: var(--secondary);
      background: color-mix(in srgb, var(--text) 7.5%, transparent);
      font-size: 10.5px;
      font-weight: 500;
      line-height: 1;
      white-space: nowrap;
    }

    .tray-active-badge {
      display: inline-flex;
      height: 17px;
      flex: 0 0 auto;
      align-items: center;
      gap: 4px;
      padding: 0 6px;
      border-radius: 999px;
      color: var(--meter-fill);
      background: color-mix(in srgb, var(--meter-fill) 13%, transparent);
      font-size: 10px;
      font-weight: 600;
      line-height: 1;
      white-space: nowrap;
    }

    .tray-active-badge__dot {
      display: block;
      width: 6px;
      height: 6px;
      flex: 0 0 6px;
      border-radius: 50%;
      background: var(--meter-fill);
    }

    .tray-account-actions {
      display: inline-flex;
      flex: 0 0 auto;
      align-items: center;
      gap: 5px;
      margin-left: auto;
    }

    .status-badge {
      display: inline-flex;
      align-items: center;
      padding: 0;
      color: var(--tertiary);
      background: transparent;
      font-size: 11px;
      font-weight: 400;
      line-height: 1;
      white-space: nowrap;
    }

    .provider-warning {
      display: grid;
      width: 16px;
      height: 18px;
      flex: 0 0 16px;
      color: var(--warning);
      cursor: help;
      place-items: center;
    }

    .tray-card-refresh {
      display: grid;
      width: 22px;
      height: 20px;
      flex: 0 0 22px;
      margin: 0;
      padding: 0;
      border: 0;
      border-radius: 6px;
      color: var(--secondary);
      background: transparent;
      cursor: pointer;
      place-items: center;
      transition:
        color 120ms ease,
        background-color 120ms ease;
    }

    .tray-card-refresh:hover:not(:disabled),
    .tray-card-refresh:focus-visible {
      color: var(--text);
      background: var(--button-hover);
    }

    .tray-card-refresh:focus-visible {
      outline: 2px solid color-mix(in srgb, var(--meter-fill) 65%, transparent);
      outline-offset: 1px;
    }

    .tray-card-refresh:disabled {
      cursor: default;
    }

    .tray-card-refresh--spinning svg {
      animation: spin 900ms linear infinite;
    }

    .tray-card-refresh::after {
      right: 0;
      left: auto;
      transform: translate(0, -2px) scale(0.97);
      transform-origin: top right;
    }

    .tray-card-refresh:hover::after,
    .tray-card-refresh:focus-visible::after {
      transform: translate(0, 0) scale(1);
    }

    .provider-card {
      padding: 6px 5px;
      border: 0;
      border-radius: 12px;
      background: var(--card);
    }

    :root[data-density='compact'] .provider-card {
      padding: 4px 4px;
    }

    .provider-error-row {
      margin: 4px 9px;
    }

    :root[data-density='compact'] .provider-error-row {
      margin: 3px 8px;
    }

    .tray-empty-card {
      display: flex;
      flex-direction: column;
      align-items: center;
      justify-content: center;
      gap: 10px;
      padding: 22px 16px;
      border-radius: 12px;
      color: var(--secondary);
      background: var(--card);
      text-align: center;
    }

    .tray-empty-card p {
      margin: 0;
      font-size: 12px;
      line-height: 17px;
    }

    .tray-empty-card__action {
      display: inline-flex;
      height: 30px;
      align-items: center;
      gap: 6px;
      padding: 0 12px;
      border: 0;
      border-radius: 8px;
      color: white;
      background: var(--meter-fill);
      font-size: 11.5px;
      font-weight: 600;
      cursor: pointer;
      transition: opacity 120ms ease;
    }

    .tray-empty-card__action:hover {
      opacity: 0.92;
    }

    .tray-empty-card__action:focus-visible {
      outline: 2px solid color-mix(in srgb, var(--meter-fill) 65%, transparent);
      outline-offset: 2px;
    }
  }
</style>
