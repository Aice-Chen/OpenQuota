<script lang="ts">
  import Icon from '../Icon.svelte';
  import { t, translateBackendText, translateMetricLabel, translateUnit } from '../i18n.svelte';
  import type { ProviderCatalogIndex } from '../metrics';
  import { formatReset } from '../pacing';
  import ProviderIcon from '../ProviderIcon.svelte';
  import StatusMetric from '../StatusMetric.svelte';
  import type { AppSettings, QuotaWindow, UsageViewState } from '../types';
  import ValueMetric from '../ValueMetric.svelte';
  import {
    buildOverviewSummary,
    evaluateQuotaPacing,
    formatCompactDuration,
    formatCompactTokens,
    formatUsd,
    type PrimaryDashboardModule,
    type SettingsSubTab,
  } from './dashboardHelpers';

  interface Props {
    settings: AppSettings;
    catalog: ProviderCatalogIndex;
    viewState: UsageViewState;
    now: number;
    onRefreshAccount: (accountId: string) => void;
    onNavigate: (module: PrimaryDashboardModule, subTab?: SettingsSubTab) => void;
    onToggleUsageDisplay: () => void;
    onToggleResetDisplay: () => void;
  }

  let {
    settings,
    catalog,
    viewState,
    now,
    onRefreshAccount,
    onNavigate,
    onToggleUsageDisplay,
    onToggleResetDisplay,
  }: Props = $props();

  const summary = $derived(buildOverviewSummary(settings, catalog, viewState));

  function formatQuotaReading(quota: QuotaWindow): string {
    const used = Math.min(100, Math.max(0, quota.usedPercent));
    const remaining = Math.max(0, 100 - used);
    if (quota.format === 'count' && quota.usedValue !== null && quota.limitValue !== null) {
      const unit = translateUnit(quota.unit?.trim() || 'requests');
      const value =
        settings.usageDisplay === 'left'
          ? Math.max(0, quota.limitValue - quota.usedValue)
          : quota.usedValue;
      return settings.usageDisplay === 'used'
        ? t('quota.countUsed', { value: value.toFixed(0), unit })
        : t('quota.countLeft', { value: value.toFixed(0), unit });
    }
    if (quota.format === 'dollars' && quota.usedValue !== null) {
      if (settings.usageDisplay === 'left' && quota.limitValue !== null) {
        return t('quota.dollarsLeft', {
          value: Math.max(0, quota.limitValue - quota.usedValue).toFixed(2),
        });
      }
      return t('quota.dollarsSpent', { value: quota.usedValue.toFixed(2) });
    }
    return settings.usageDisplay === 'used'
      ? t('quota.percentUsed', { value: used.toFixed(0) })
      : t('quota.percentLeft', { value: remaining.toFixed(0) });
  }

  function quotaFillPercent(quota: QuotaWindow): number {
    const used = Math.min(100, Math.max(0, quota.usedPercent));
    const remaining = Math.max(0, 100 - used);
    if (
      quota.format === 'dollars' &&
      quota.usedValue !== null &&
      quota.limitValue !== null &&
      quota.limitValue > 0
    ) {
      const val =
        settings.usageDisplay === 'left'
          ? Math.max(0, quota.limitValue - quota.usedValue)
          : quota.usedValue;
      return Math.min(100, Math.max(0, Math.round((val / quota.limitValue) * 100)));
    }
    return Math.min(
      100,
      Math.max(0, Math.round(settings.usageDisplay === 'used' ? used : remaining)),
    );
  }
</script>

<section class="desk-pane" aria-label={t('desk.overview.title')}>
  <header class="desk-pane__header">
    <div>
      <h1>{t('desk.overview.title')}</h1>
      <p>{t('desk.overview.subtitle')}</p>
    </div>
    <div class="desk-pane__actions">
      <button type="button" class="desk-btn" onclick={() => onNavigate('tokens')}>
        <span>{t('desk.overview.openTokensLink')}</span>
        <Icon name="chevron-right" size={13} strokeWidth={2.1} />
      </button>
      <button type="button" class="desk-btn" onclick={() => onNavigate('capacity')}>
        <span>{t('desk.overview.openCapacityLink')}</span>
        <Icon name="chevron-right" size={13} strokeWidth={2.1} />
      </button>
    </div>
  </header>

  <div class="kpi-grid" data-testid="overview-kpi-grid">
    <article class="kpi-card">
      <span class="kpi-card__label">{t('desk.overview.kpiToday')}</span>
      <strong class="kpi-card__value">{formatUsd(summary.todayCostUsd)}</strong>
      <small class="kpi-card__sub"
        >{t('desk.overview.kpiTodayTokens', {
          tokens: formatCompactTokens(summary.todayTokens),
        })}</small
      >
    </article>

    <article class="kpi-card">
      <span class="kpi-card__label">{t('desk.overview.kpi30d')}</span>
      <strong class="kpi-card__value">{formatUsd(summary.days30CostUsd)}</strong>
      <small class="kpi-card__sub"
        >{t('desk.overview.kpi30dTokens', {
          tokens: formatCompactTokens(summary.days30Tokens),
        })}</small
      >
    </article>

    <article class="kpi-card">
      <span class="kpi-card__label">{t('desk.overview.kpiAccounts')}</span>
      <strong class="kpi-card__value">{summary.enabledAccountCount}</strong>
      <small class="kpi-card__sub"
        >{t('desk.overview.kpiAccountsSub', {
          active: summary.activeAccountCount,
          families: summary.enabledFamilyCount,
        })}</small
      >
    </article>

    <article class="kpi-card">
      <span class="kpi-card__label">{t('desk.overview.kpiConstrained')}</span>
      {#if summary.mostConstrained}
        <strong class="kpi-card__value kpi-card__value--{summary.mostConstrained.severity}">
          {settings.usageDisplay === 'used'
            ? t('quota.percentUsed', { value: summary.mostConstrained.usedPercent })
            : t('quota.percentLeft', { value: summary.mostConstrained.remainingPercent })}
        </strong>
        <small class="kpi-card__sub"
          >{t('desk.overview.kpiConstrainedSub', {
            account: summary.mostConstrained.accountTitle,
            window: summary.mostConstrained.windowLabel,
          })}</small
        >
      {:else}
        <strong class="kpi-card__value">{t('desk.overview.kpiConstrainedNone')}</strong>
        <small class="kpi-card__sub">—</small>
      {/if}
    </article>
  </div>

  <section class="matrix-section" aria-label={t('desk.overview.matrixTitle')}>
    <div class="section-heading">
      <h2>{t('desk.overview.matrixTitle')}</h2>
      <span>{t('desk.overview.matrixSubtitle', { count: summary.accounts.length })}</span>
    </div>

    {#if summary.accounts.length === 0}
      <div class="empty-card">
        <h3>{t('desk.overview.emptyTitle')}</h3>
        <p>{t('desk.overview.emptyBody')}</p>
        <button
          type="button"
          class="desk-btn desk-btn--primary"
          onclick={() => onNavigate('settings', 'customize')}
        >
          {t('desk.overview.configureButton')}
        </button>
      </div>
    {:else}
      <div class="matrix-grid" data-testid="overview-account-matrix">
        {#each summary.accounts as item (item.accountId)}
          <article
            class="account-card"
            class:account-card--active={item.activeAccount}
            data-account-id={item.accountId}
          >
            <header class="account-card__header">
              <div class="account-card__identity">
                <ProviderIcon providerId={item.accountId} size={18} />
                <div class="account-card__titles">
                  <h3>{item.displayTitle}</h3>
                </div>
              </div>
              <div class="account-card__badges">
                {#if item.activeAccount}
                  <span class="active-pill">
                    <i class="active-pill__dot" aria-hidden="true"></i>
                    {t('desk.overview.activeBadge')}
                  </span>
                {/if}
                {#if item.plan}
                  <span class="plan-pill">{item.plan}</span>
                {/if}
                {#if item.stale}
                  <span class="stale-pill">{t('dashboard.outdated')}</span>
                {/if}
                <button
                  type="button"
                  class="icon-btn"
                  class:spinning={item.refreshing}
                  disabled={item.refreshing}
                  aria-label={t('dashboard.refreshProvider', { name: item.displayTitle })}
                  onclick={() => onRefreshAccount(item.accountId)}
                >
                  <Icon name="refresh" size={13} strokeWidth={2} />
                </button>
              </div>
            </header>

            {#if item.error && !item.snapshot}
              <div class="ui-inline-alert ui-inline-alert--error">
                <Icon name="alert-circle" size={13} strokeWidth={2} />
                <span>{translateBackendText(item.error)}</span>
                <button
                  type="button"
                  class="desk-btn desk-btn--compact"
                  disabled={item.refreshing}
                  onclick={() => onRefreshAccount(item.accountId)}
                >
                  {t('common.retry')}
                </button>
              </div>
            {:else if item.snapshot && item.snapshot.quotas.length > 0}
              <div class="quota-list">
                {#each item.snapshot.quotas as quota (quota.id)}
                  {@const pacing = evaluateQuotaPacing(quota, now)}
                  {@const fill = quotaFillPercent(quota)}
                  <div class="quota-item">
                    <div class="quota-item__top">
                      <span class="quota-item__label">{translateMetricLabel(quota.label)}</span>
                      <div class="quota-item__readings">
                        <button type="button" class="text-toggle" onclick={onToggleUsageDisplay}>
                          {formatQuotaReading(quota)}
                        </button>
                        <span class="dot-sep" aria-hidden="true">·</span>
                        <button
                          type="button"
                          class="text-toggle text-toggle--muted"
                          onclick={onToggleResetDisplay}
                        >
                          {formatReset(
                            quota.resetsAt,
                            now,
                            settings.resetDisplay,
                            settings.timeFormat,
                          )}
                        </button>
                      </div>
                    </div>

                    <div
                      class="quota-bar quota-bar--{pacing.barSeverity}"
                      role="progressbar"
                      aria-label={translateMetricLabel(quota.label)}
                      aria-valuemin={0}
                      aria-valuemax={100}
                      aria-valuenow={Math.round(Math.min(100, Math.max(0, quota.usedPercent)))}
                    >
                      <span
                        class="quota-bar__fill"
                        class:quota-bar__fill--visible={fill > 0}
                        style={`width: ${fill}%`}
                      ></span>
                    </div>

                    {#if pacing.hasCycleData}
                      <div class="quota-item__pacing">
                        <span class="burn-meta">
                          {#if pacing.burnRateLabel}
                            <strong>{pacing.burnRateLabel}</strong>
                            <span aria-hidden="true">·</span>
                          {/if}
                          <span
                            >{t('desk.overview.elapsedInCycle', {
                              duration: formatCompactDuration(pacing.elapsedSeconds * 1_000),
                            })}</span
                          >
                        </span>
                        {#if pacing.projectionLabel}
                          <span class="proj-badge proj-badge--{pacing.tone}">
                            {#if pacing.tone === 'critical'}
                              <Icon name="flame-filled" size={11} strokeWidth={1.8} />
                            {/if}
                            {pacing.projectionLabel}
                          </span>
                        {/if}
                      </div>
                    {/if}
                  </div>
                {/each}
              </div>
            {:else if item.snapshot && (item.snapshot.valueMetrics.length > 0 || item.snapshot.statusMetrics.length > 0)}
              <div class="aux-metrics">
                {#each item.snapshot.valueMetrics as metric (metric.id)}
                  <ValueMetric
                    label={translateMetricLabel(metric.label)}
                    {metric}
                    {now}
                    resetDisplay={settings.resetDisplay}
                    timeFormat={settings.timeFormat}
                  />
                {/each}
                {#each item.snapshot.statusMetrics as status (status.id)}
                  <StatusMetric label={translateMetricLabel(status.label)} metric={status} />
                {/each}
              </div>
            {:else}
              <p class="waiting-note">{t('desk.overview.waitingQuotas')}</p>
            {/if}
          </article>
        {/each}
      </div>
    {/if}
  </section>
</section>

<style>
  .desk-pane {
    display: flex;
    flex-direction: column;
    gap: 18px;
  }

  .desk-pane__header {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 16px;
  }

  .desk-pane__header h1 {
    margin: 0;
    font-size: 20px;
    font-weight: 650;
    letter-spacing: -0.015em;
  }

  .desk-pane__header p {
    margin: 4px 0 0;
    color: var(--secondary);
    font-size: 12.5px;
    line-height: 18px;
  }

  .desk-pane__actions {
    display: flex;
    flex: 0 0 auto;
    align-items: center;
    gap: 8px;
  }

  .desk-btn {
    display: inline-flex;
    min-height: 30px;
    align-items: center;
    gap: 5px;
    padding: 5px 11px;
    border: 1px solid var(--separator);
    border-radius: 8px;
    color: var(--text);
    background: var(--card);
    font-size: 12px;
    font-weight: 550;
    cursor: pointer;
    transition: background-color 120ms ease;
  }

  .desk-btn:hover:not(:disabled) {
    background: var(--card-hover);
  }

  .desk-btn:disabled {
    opacity: 0.55;
    cursor: default;
  }

  .desk-btn--primary {
    border-color: transparent;
    color: #fff;
    background: var(--meter-fill);
  }

  .desk-btn--primary:hover:not(:disabled) {
    background: color-mix(in srgb, var(--meter-fill) 88%, #000);
  }

  .desk-btn--compact {
    min-height: 24px;
    padding: 3px 8px;
    font-size: 11px;
  }

  .kpi-grid {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    gap: 12px;
  }

  .kpi-card {
    display: flex;
    min-width: 0;
    flex-direction: column;
    gap: 4px;
    padding: 13px 15px;
    border: 1px solid var(--separator);
    border-radius: 12px;
    background: var(--card);
  }

  .kpi-card__label {
    color: var(--secondary);
    font-size: 11.5px;
    font-weight: 550;
  }

  .kpi-card__value {
    font-size: 20px;
    font-weight: 680;
    line-height: 26px;
    letter-spacing: -0.02em;
    font-variant-numeric: tabular-nums;
  }

  .kpi-card__value--warning {
    color: var(--warning);
  }

  .kpi-card__value--critical {
    color: var(--error);
  }

  .kpi-card__sub {
    overflow: hidden;
    color: var(--secondary);
    font-size: 11px;
    line-height: 15px;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .matrix-section {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .section-heading {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 10px;
  }

  .section-heading h2 {
    margin: 0;
    font-size: 14px;
    font-weight: 650;
  }

  .section-heading span {
    color: var(--secondary);
    font-size: 11.5px;
  }

  .matrix-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(320px, 1fr));
    gap: 12px;
  }

  .account-card {
    display: flex;
    min-width: 0;
    flex-direction: column;
    gap: 12px;
    padding: 14px;
    border: 1px solid var(--separator);
    border-radius: 13px;
    background: var(--card);
  }

  .account-card--active {
    border-color: color-mix(in srgb, var(--meter-fill) 36%, var(--separator));
  }

  .account-card__header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
  }

  .account-card__identity {
    display: flex;
    min-width: 0;
    align-items: center;
    gap: 8px;
  }

  .account-card__titles {
    min-width: 0;
  }

  .account-card__titles h3 {
    margin: 0;
    overflow: hidden;
    font-size: 13.5px;
    font-weight: 650;
    line-height: 18px;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .account-card__badges {
    display: flex;
    flex: 0 0 auto;
    align-items: center;
    gap: 6px;
  }

  .active-pill {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 2px 7px;
    border: 1px solid var(--info-border);
    border-radius: 999px;
    color: var(--info);
    background: var(--info-bg);
    font-size: 10.5px;
    font-weight: 600;
    line-height: 14px;
  }

  .active-pill__dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--meter-fill);
  }

  .plan-pill,
  .stale-pill {
    display: inline-flex;
    align-items: center;
    padding: 2px 7px;
    border-radius: 999px;
    color: var(--secondary);
    background: var(--button-hover);
    font-size: 10.5px;
    font-weight: 600;
    line-height: 14px;
  }

  .stale-pill {
    color: var(--warning);
    background: var(--warning-bg);
  }

  .icon-btn {
    display: grid;
    width: 24px;
    height: 24px;
    padding: 0;
    border: 0;
    border-radius: 6px;
    color: var(--secondary);
    background: transparent;
    cursor: pointer;
    place-items: center;
  }

  .icon-btn:hover:not(:disabled) {
    color: var(--text);
    background: var(--button-hover);
  }

  .icon-btn.spinning :global(svg) {
    animation: spin 900ms linear infinite;
  }

  .quota-list {
    display: flex;
    flex-direction: column;
    gap: 11px;
  }

  .quota-item {
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .quota-item + .quota-item {
    padding-top: 10px;
    border-top: 1px solid var(--separator);
  }

  .quota-item__top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .quota-item__label {
    font-size: 12.5px;
    font-weight: 600;
  }

  .quota-item__readings {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
  }

  .dot-sep {
    color: var(--tertiary);
  }

  .text-toggle {
    padding: 1px 4px;
    border: 0;
    border-radius: 5px;
    color: var(--text);
    background: transparent;
    font-size: 11.5px;
    font-weight: 550;
    cursor: pointer;
  }

  .text-toggle--muted {
    color: var(--secondary);
    font-weight: 450;
  }

  .text-toggle:hover {
    background: var(--button-hover);
  }

  .quota-bar {
    position: relative;
    height: 6px;
    overflow: hidden;
    border-radius: 999px;
    background: var(--meter-track);
  }

  .quota-bar__fill {
    position: absolute;
    inset: 0 auto 0 0;
    border-radius: inherit;
    background: var(--meter-fill);
    transition: width var(--motion-switch);
  }

  .quota-bar__fill--visible {
    min-width: 5px;
  }

  .quota-bar--warning .quota-bar__fill {
    background: var(--meter-warning);
  }

  .quota-bar--critical .quota-bar__fill {
    background: var(--meter-critical);
  }

  .quota-item__pacing {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    font-size: 11px;
    line-height: 15px;
  }

  .burn-meta {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    color: var(--secondary);
  }

  .burn-meta strong {
    color: var(--text);
    font-weight: 600;
  }

  .proj-badge {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 1px 7px;
    border-radius: 999px;
    font-size: 10.5px;
    font-weight: 550;
  }

  .proj-badge--positive {
    color: var(--info);
    background: var(--info-bg);
  }

  .proj-badge--warning {
    color: var(--warning);
    background: var(--warning-bg);
  }

  .proj-badge--critical {
    color: var(--error);
    background: var(--error-bg);
  }

  .proj-badge--neutral {
    color: var(--secondary);
    background: var(--button-hover);
  }

  .aux-metrics {
    margin: 0 -9px;
  }

  .waiting-note {
    margin: 0;
    padding: 8px 0;
    color: var(--secondary);
    font-size: 12px;
  }

  .empty-card {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 8px;
    padding: 22px;
    border: 1px dashed var(--separator);
    border-radius: 13px;
    background: var(--card);
  }

  .empty-card h3 {
    margin: 0;
    font-size: 14px;
    font-weight: 650;
  }

  .empty-card p {
    margin: 0;
    color: var(--secondary);
    font-size: 12.5px;
    line-height: 18px;
  }

  :global(:root[data-density='compact']) .kpi-card {
    padding: 9px 12px;
  }

  :global(:root[data-density='compact']) .account-card {
    gap: 8px;
    padding: 10px 12px;
  }

  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
</style>
