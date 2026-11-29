<script lang="ts">
  import { clearAnalyticsData, getAnalyticsStorageStats, type PanelHeightMode } from '../backend';
  import ConfirmationSheet from '../ConfirmationSheet.svelte';
  import CustomizeProviderDetail from '../CustomizeProviderDetail.svelte';
  import CustomizeProviderList from '../CustomizeProviderList.svelte';
  import Icon from '../Icon.svelte';
  import { t, translateBackendText } from '../i18n.svelte';
  import type { ProviderCatalogIndex } from '../metrics';
  import {
    familyAccountLayouts,
    familyPrimaryProviders,
    providerFamily,
    resolveAccountCapsuleLabel,
  } from '../multiAccount';
  import type { DesktopPlatform } from '../platform';
  import ProviderAccountsSection from '../ProviderAccountsSection.svelte';
  import ProviderApiKeySection from '../ProviderApiKeySection.svelte';
  import ProviderIcon from '../ProviderIcon.svelte';
  import { canRenameProvider } from '../providerNames';
  import SettingsScreen from '../SettingsScreen.svelte';
  import type {
    AnalyticsStorageStats,
    AppSettings,
    BootstrapState,
    SettingsViewState,
    UpdateFailure,
    UsageViewState,
  } from '../types';
  import { formatExactTokens, formatShortDateSpan, type SettingsSubTab } from './dashboardHelpers';

  interface Props {
    settingsView: SettingsViewState;
    catalog: ProviderCatalogIndex;
    viewState: UsageViewState;
    platform: DesktopPlatform;
    panelHeightMode: PanelHeightMode;
    subTab: SettingsSubTab;
    onSubTabChange: (tab: SettingsSubTab) => void;
    onSaveSettings: (next: AppSettings) => void;
    onSaveCustomization: (next: AppSettings) => void;
    onReorderStart: () => void;
    onReorderEnd: (moved: boolean, cancelled?: boolean) => void;
    onAccountAdded: (bootstrap: BootstrapState) => void;
    onAccountRemoved: (bootstrap: BootstrapState, removedId: string) => void;
    onOpenRenameAccount: (accountId: string) => void;
    onOpenRenameProvider: (providerId: string) => void;
    onRequestResetCustomization: () => void;
    onResetProviderCustomization: (providerId: string) => void;
    onRequestResetAllSettings: () => void;
    onPanelHeightModeChange: (mode: PanelHeightMode) => void;
    onRequestNotifications: () => void;
    onOpenNotificationSettings: () => void;
    updateError: UpdateFailure | null;
    checkingUpdate: boolean;
    onCheckForUpdates: () => void;
    onCopyLogPath: () => Promise<void>;
    onOpenLogFolder: () => Promise<void>;
    onShowToast: (message: string) => void;
    reducedMotion: boolean;
  }

  let {
    settingsView,
    catalog,
    viewState,
    platform,
    panelHeightMode,
    subTab,
    onSubTabChange,
    onSaveSettings,
    onSaveCustomization,
    onReorderStart,
    onReorderEnd,
    onAccountAdded,
    onAccountRemoved,
    onOpenRenameAccount,
    onOpenRenameProvider,
    onRequestResetCustomization,
    onResetProviderCustomization,
    onRequestResetAllSettings,
    onPanelHeightModeChange,
    onRequestNotifications,
    onOpenNotificationSettings,
    updateError,
    checkingUpdate,
    onCheckForUpdates,
    onCopyLogPath,
    onOpenLogFolder,
    onShowToast,
    reducedMotion,
  }: Props = $props();

  const settings = $derived(settingsView.settings);
  const providerDisplayName = (id: string) => catalog.displayName(id, settings.providerNames);

  const SUB_TABS: SettingsSubTab[] = ['accounts', 'customize', 'storage', 'general'];
  const RETENTION_OPTIONS = [30, 90, 180, 365, 0] as const;

  let selectedCustomizeId = $state<string | null>(null);
  let storageStats = $state<AnalyticsStorageStats | null>(null);
  let clearConfirmOpen = $state(false);
  let clearingHistory = $state(false);
  let storageError = $state<string | null>(null);

  const primaryProviders = $derived(familyPrimaryProviders(settings, catalog, false));

  $effect(() => {
    if (
      primaryProviders.length > 0 &&
      (!selectedCustomizeId || !settings.providers.some((p) => p.id === selectedCustomizeId))
    ) {
      selectedCustomizeId = primaryProviders[0].id;
    }
  });

  function loadStorageStats() {
    void getAnalyticsStorageStats()
      .then((stats) => {
        storageStats = stats;
      })
      .catch(() => undefined);
  }

  $effect(() => {
    if (subTab === 'storage') {
      void settings.analyticsRetentionDays;
      loadStorageStats();
    }
  });

  const multiAccountFamilies = $derived(
    primaryProviders.filter((p) => catalog.supportsMultiAccount(providerFamily(p.id))),
  );

  const apiKeyProviders = $derived(
    primaryProviders.filter((p) => catalog.supportsApiKeyConfiguration(providerFamily(p.id))),
  );

  const subscriptionFeeTargets = $derived.by(() => {
    const items: Array<{ id: string; title: string; plan: string | null }> = [];
    for (const primary of primaryProviders) {
      const familyId = providerFamily(primary.id);
      if (catalog.supportsApiKeyConfiguration(familyId)) continue;
      const familyName = providerDisplayName(familyId);
      const accounts = familyAccountLayouts(settings, catalog, familyId, false);
      accounts.forEach((acc, index) => {
        const view = viewState.providers[acc.id];
        if (!acc.enabled && !acc.detected && !view?.snapshot) return;
        const capsule = resolveAccountCapsuleLabel(
          acc.id,
          index,
          familyName,
          settings,
          view,
          catalog,
        );
        const title =
          accounts.length > 1 || capsule !== '#1' ? `${familyName} · ${capsule}` : familyName;
        items.push({
          id: acc.id,
          title,
          plan: view?.snapshot?.plan ?? null,
        });
      });
    }
    return items;
  });

  function subTabLabel(tab: SettingsSubTab): string {
    switch (tab) {
      case 'accounts':
        return t('desk.settings.tab.accounts');
      case 'customize':
        return t('desk.settings.tab.customize');
      case 'storage':
        return t('desk.settings.tab.storage');
      case 'general':
        return t('desk.settings.tab.general');
    }
  }

  function retentionLabel(days: (typeof RETENTION_OPTIONS)[number]): string {
    switch (days) {
      case 30:
        return t('desk.settings.retention.30');
      case 90:
        return t('desk.settings.retention.90');
      case 180:
        return t('desk.settings.retention.180');
      case 365:
        return t('desk.settings.retention.365');
      case 0:
        return t('desk.settings.retention.0');
    }
  }

  function formatMonthlyDollars(targetId: string): string {
    const cents = settings.subscriptionMonthlyCents?.[targetId];
    if (!cents || cents <= 0) return '';
    const usd = cents / 100;
    return Number.isInteger(usd) ? String(usd) : usd.toFixed(2);
  }

  function updateMonthlyFeeUsd(targetId: string, rawUsd: number | null) {
    const nextMap = { ...(settings.subscriptionMonthlyCents ?? {}) };
    if (rawUsd === null || !Number.isFinite(rawUsd) || rawUsd <= 0) {
      if (!(targetId in nextMap)) return;
      delete nextMap[targetId];
    } else {
      const cents = Math.round(rawUsd * 100);
      if (nextMap[targetId] === cents) return;
      nextMap[targetId] = cents;
    }
    onSaveSettings({
      ...settings,
      subscriptionMonthlyCents: nextMap,
    });
  }

  function selectRetentionDays(days: number) {
    const current = settings.analyticsRetentionDays ?? 365;
    if (current === days) return;
    onSaveSettings({
      ...settings,
      analyticsRetentionDays: days,
    });
  }

  async function confirmClearHistory() {
    if (clearingHistory) return;
    clearingHistory = true;
    storageError = null;
    try {
      const updated = await clearAnalyticsData();
      storageStats = updated;
      clearConfirmOpen = false;
      onShowToast(t('desk.settings.clearedToast'));
    } catch (cause) {
      storageError =
        typeof cause === 'string'
          ? translateBackendText(cause)
          : cause instanceof Error && cause.message
            ? translateBackendText(cause.message)
            : t('desk.settings.clearFailed');
    } finally {
      clearingHistory = false;
    }
  }
</script>

<section class="desk-pane" aria-label={t('desk.settings.title')}>
  <header class="desk-pane__header">
    <div>
      <h1>{t('desk.settings.title')}</h1>
      <p>{t('desk.settings.subtitle')}</p>
    </div>
  </header>

  <div class="subtab-bar" role="tablist" aria-label={t('desk.settings.title')}>
    {#each SUB_TABS as item (item)}
      <button
        type="button"
        role="tab"
        class="subtab-btn"
        class:subtab-btn--active={subTab === item}
        aria-selected={subTab === item}
        onclick={() => onSubTabChange(item)}
      >
        {subTabLabel(item)}
      </button>
    {/each}
  </div>

  {#if subTab === 'accounts'}
    <div class="subtab-body">
      {#if multiAccountFamilies.length > 0}
        <section class="panel-group">
          <h2 class="group-heading">{t('desk.settings.multiAccountsHeading')}</h2>
          <div class="accounts-grid">
            {#each multiAccountFamilies as fam (fam.id)}
              {@const familyId = providerFamily(fam.id)}
              <div class="family-account-box">
                <div class="family-account-box__head">
                  <ProviderIcon providerId={familyId} size={18} />
                  <strong>{providerDisplayName(familyId)}</strong>
                </div>
                <ProviderAccountsSection
                  providerId={familyId}
                  providerName={providerDisplayName(familyId)}
                  canAddAccount={true}
                  canRemoveAccount={false}
                  {settings}
                  {viewState}
                  {catalog}
                  onSettingsChange={onSaveSettings}
                  onRenameAccount={onOpenRenameAccount}
                  {onAccountAdded}
                  {onAccountRemoved}
                />
              </div>
            {/each}
          </div>
        </section>
      {/if}

      {#if subscriptionFeeTargets.length > 0}
        <section class="panel-card">
          <div class="panel-card__head">
            <h2>{t('desk.settings.subscriptionFeeHeading')}</h2>
            <p>{t('desk.settings.subscriptionFeeHelp')}</p>
          </div>
          <div class="fee-list">
            {#each subscriptionFeeTargets as target (target.id)}
              <div class="fee-row">
                <div class="fee-row__identity">
                  <ProviderIcon providerId={target.id} size={16} />
                  <strong>{target.title}</strong>
                  {#if target.plan}
                    <span class="plan-tag">{target.plan}</span>
                  {/if}
                </div>
                <div class="fee-row__controls">
                  {#each [20, 100, 200] as presetUsd (presetUsd)}
                    <button
                      type="button"
                      class="fee-preset"
                      class:fee-preset--active={settings.subscriptionMonthlyCents?.[target.id] ===
                        presetUsd * 100}
                      onclick={() => updateMonthlyFeeUsd(target.id, presetUsd)}
                    >
                      ${presetUsd}
                    </button>
                  {/each}
                  <button
                    type="button"
                    class="fee-preset"
                    class:fee-preset--active={!settings.subscriptionMonthlyCents?.[target.id]}
                    onclick={() => updateMonthlyFeeUsd(target.id, null)}
                  >
                    {t('desk.settings.subscriptionFeeClear')}
                  </button>
                  <div class="fee-input-wrap">
                    <span>$</span>
                    <input
                      type="number"
                      min="0"
                      max="10000"
                      step="1"
                      placeholder={t('desk.settings.subscriptionFeePlaceholder')}
                      aria-label={t('desk.settings.subscriptionFeeAria', { name: target.title })}
                      value={formatMonthlyDollars(target.id)}
                      onchange={(event) => {
                        const raw = event.currentTarget.value.trim();
                        updateMonthlyFeeUsd(target.id, raw ? Number(raw) : null);
                      }}
                    />
                  </div>
                </div>
              </div>
            {/each}
          </div>
        </section>
      {/if}

      {#if apiKeyProviders.length > 0}
        <section class="panel-group">
          <h2 class="group-heading">{t('desk.settings.apiKeysHeading')}</h2>
          <div class="accounts-grid">
            {#each apiKeyProviders as prov (prov.id)}
              {@const familyId = providerFamily(prov.id)}
              <div class="family-account-box">
                <ProviderApiKeySection
                  providerId={familyId}
                  providerName={providerDisplayName(familyId)}
                />
              </div>
            {/each}
          </div>
        </section>
      {/if}
    </div>
  {:else if subTab === 'customize'}
    <div class="customize-master-detail" data-testid="customize-master-detail">
      <div class="customize-master">
        <div class="customize-pane-head">
          <h2>{t('desk.settings.customizeListHeading')}</h2>
          <button
            type="button"
            class="desk-btn desk-btn--compact"
            onclick={onRequestResetCustomization}
          >
            <Icon name="reset" size={12} strokeWidth={2} />
            <span>{t('app.resetAllCustomization')}</span>
          </button>
        </div>
        <CustomizeProviderList
          {settings}
          {catalog}
          onOpen={(providerId) => (selectedCustomizeId = providerId)}
          onChange={onSaveCustomization}
          {onReorderStart}
          {onReorderEnd}
          onSettings={() => onSubTabChange('general')}
          {reducedMotion}
        />
      </div>

      <div class="customize-detail-pane">
        {#if selectedCustomizeId}
          <div class="customize-pane-head">
            <div class="detail-title">
              <ProviderIcon providerId={selectedCustomizeId} size={18} />
              <h2>{providerDisplayName(selectedCustomizeId)}</h2>
            </div>
            <div class="detail-actions">
              {#if canRenameProvider(selectedCustomizeId, settingsView.renamableProviderIds)}
                <button
                  type="button"
                  class="desk-btn desk-btn--compact"
                  onclick={() => {
                    if (selectedCustomizeId) onOpenRenameProvider(selectedCustomizeId);
                  }}
                >
                  <Icon name="edit" size={12} strokeWidth={2} />
                  <span>{t('common.rename')}</span>
                </button>
              {/if}
              <button
                type="button"
                class="desk-btn desk-btn--compact"
                onclick={() => {
                  if (selectedCustomizeId) onResetProviderCustomization(selectedCustomizeId);
                }}
              >
                <Icon name="reset" size={12} strokeWidth={2} />
                <span
                  >{t('app.resetProvider', {
                    name: providerDisplayName(selectedCustomizeId),
                  })}</span
                >
              </button>
            </div>
          </div>

          <CustomizeProviderDetail
            {settings}
            providerId={selectedCustomizeId}
            {catalog}
            {viewState}
            renamableProviderIds={settingsView.renamableProviderIds}
            onChange={onSaveCustomization}
            onNameChange={onSaveSettings}
            onRenameAccount={onOpenRenameAccount}
            {onAccountAdded}
            {onAccountRemoved}
            {onReorderStart}
            {onReorderEnd}
            {reducedMotion}
          />
        {:else}
          <p class="empty-note">{t('desk.settings.customizeEmpty')}</p>
        {/if}
      </div>
    </div>
  {:else if subTab === 'storage'}
    {@const activeRetention = settings.analyticsRetentionDays ?? 365}
    <div class="subtab-body" data-testid="storage-retention-pane">
      <section class="panel-card">
        <div class="panel-card__head">
          <h2>{t('desk.settings.retentionHeading')}</h2>
          <p>{t('desk.settings.retentionHelp')}</p>
        </div>

        <div
          class="retention-options"
          role="radiogroup"
          aria-label={t('desk.settings.retentionHeading')}
        >
          {#each RETENTION_OPTIONS as days (days)}
            <button
              type="button"
              role="radio"
              class="retention-pill"
              class:retention-pill--active={activeRetention === days}
              aria-checked={activeRetention === days}
              onclick={() => selectRetentionDays(days)}
            >
              {retentionLabel(days)}
            </button>
          {/each}
        </div>
      </section>

      <section class="panel-card">
        <div class="panel-card__head panel-card__head--row">
          <h2>{t('desk.settings.storageHeading')}</h2>
          <button type="button" class="desk-btn desk-btn--compact" onclick={loadStorageStats}>
            <Icon name="refresh" size={12} strokeWidth={2} />
            <span>{t('common.retry')}</span>
          </button>
        </div>

        <div class="stats-grid">
          <div class="stat-box">
            <span>{t('desk.settings.statRollupRows')}</span>
            <strong>{formatExactTokens(storageStats?.totalRollupRows ?? 0)}</strong>
          </div>
          <div class="stat-box">
            <span>{t('desk.settings.statObservations')}</span>
            <strong>{formatExactTokens(storageStats?.totalQuotaObservations ?? 0)}</strong>
          </div>
          <div class="stat-box">
            <span>{t('desk.settings.statTimeline')}</span>
            <strong>{formatExactTokens(storageStats?.activeTimelineSegments ?? 0)}</strong>
          </div>
          <div class="stat-box">
            <span>{t('desk.settings.statSpan')}</span>
            <strong class="stat-box__span">
              {formatShortDateSpan(
                storageStats?.earliestBucketStartMs ?? null,
                storageStats?.latestBucketStartMs ?? null,
              ) ?? t('desk.settings.statSpanEmpty')}
            </strong>
          </div>
        </div>
      </section>

      <section class="panel-card panel-card--danger">
        <div class="danger-row">
          <div>
            <h2>{t('desk.settings.clearHeading')}</h2>
            <p>{t('desk.settings.clearHelp')}</p>
          </div>
          <button
            type="button"
            class="danger-btn"
            onclick={() => {
              storageError = null;
              clearConfirmOpen = true;
            }}
          >
            {t('desk.settings.clearButton')}
          </button>
        </div>
        {#if storageError}
          <div class="ui-inline-alert ui-inline-alert--error" role="alert">
            <Icon name="alert-circle" size={13} strokeWidth={2} />
            <span>{storageError}</span>
          </div>
        {/if}
      </section>
    </div>
  {:else}
    <div class="general-settings-wrap">
      <SettingsScreen
        {settingsView}
        {platform}
        {panelHeightMode}
        onChange={onSaveSettings}
        {onPanelHeightModeChange}
        {onRequestNotifications}
        {onOpenNotificationSettings}
        {updateError}
        {checkingUpdate}
        {onCheckForUpdates}
        onCustomize={() => onSubTabChange('customize')}
        {onCopyLogPath}
        {onOpenLogFolder}
        onResetAllSettings={onRequestResetAllSettings}
      />
    </div>
  {/if}

  {#if clearConfirmOpen}
    <ConfirmationSheet
      title={t('desk.settings.clearConfirmTitle')}
      message={t('desk.settings.clearConfirmMessage')}
      confirmLabel={t('desk.settings.clearConfirmAction')}
      pending={clearingHistory}
      onConfirm={() => void confirmClearHistory()}
      onCancel={() => {
        if (!clearingHistory) clearConfirmOpen = false;
      }}
    />
  {/if}
</section>

<style>
  .desk-pane {
    display: flex;
    flex-direction: column;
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

  .subtab-bar {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    padding: 4px;
    border: 1px solid var(--separator);
    border-radius: 10px;
    background: var(--card);
  }

  .subtab-btn {
    min-height: 30px;
    padding: 5px 12px;
    border: 0;
    border-radius: 7px;
    color: var(--secondary);
    background: transparent;
    font-size: 12.5px;
    font-weight: 600;
    cursor: pointer;
  }

  .subtab-btn:hover {
    color: var(--text);
  }

  .subtab-btn--active {
    color: var(--text);
    background: var(--tray);
    box-shadow: 0 1px 3px rgba(0, 0, 0, 0.1);
  }

  .subtab-body {
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .panel-group {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .group-heading {
    margin: 0;
    font-size: 13.5px;
    font-weight: 650;
  }

  .accounts-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(330px, 1fr));
    gap: 12px;
    align-items: start;
  }

  .family-account-box {
    padding: 12px;
    border: 1px solid var(--separator);
    border-radius: 12px;
    background: var(--card);
  }

  .family-account-box__head {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-bottom: 8px;
    font-size: 13.5px;
  }

  .family-account-box :global(.accounts-section),
  .family-account-box :global(.api-key-section) {
    margin-bottom: 0;
  }

  .panel-card {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 15px;
    border: 1px solid var(--separator);
    border-radius: 12px;
    background: var(--card);
  }

  .panel-card__head h2,
  .danger-row h2 {
    margin: 0;
    font-size: 14px;
    font-weight: 650;
  }

  .panel-card__head p,
  .danger-row p {
    margin: 4px 0 0;
    color: var(--secondary);
    font-size: 12px;
    line-height: 17px;
  }

  .panel-card__head--row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
  }

  .fee-list {
    display: flex;
    flex-direction: column;
  }

  .fee-row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 9px 0;
    border-top: 1px solid var(--separator);
  }

  .fee-row:first-child {
    padding-top: 0;
    border-top: 0;
  }

  .fee-row__identity {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 13px;
  }

  .plan-tag {
    padding: 1px 7px;
    border-radius: 999px;
    color: var(--secondary);
    background: var(--button-hover);
    font-size: 10.5px;
    font-weight: 600;
  }

  .fee-row__controls {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .fee-preset {
    min-height: 26px;
    padding: 3px 8px;
    border: 1px solid var(--separator);
    border-radius: 6px;
    color: var(--secondary);
    background: var(--tray);
    font-size: 11px;
    font-weight: 600;
    cursor: pointer;
  }

  .fee-preset--active {
    border-color: var(--meter-fill);
    color: var(--info);
    background: var(--info-bg);
  }

  .fee-input-wrap {
    display: inline-flex;
    height: 28px;
    align-items: center;
    gap: 3px;
    padding: 0 8px;
    border: 1px solid var(--separator);
    border-radius: 7px;
    background: var(--tray);
    font-size: 12px;
    color: var(--secondary);
  }

  .fee-input-wrap input {
    width: 68px;
    border: 0;
    outline: none;
    color: var(--text);
    background: transparent;
    font-size: 12px;
    font-variant-numeric: tabular-nums;
  }

  .customize-master-detail {
    display: grid;
    grid-template-columns: 320px minmax(0, 1fr);
    gap: 16px;
    align-items: start;
  }

  .customize-master,
  .customize-detail-pane {
    display: flex;
    min-width: 0;
    flex-direction: column;
    gap: 10px;
  }

  .customize-pane-head {
    display: flex;
    min-height: 30px;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .customize-pane-head h2 {
    margin: 0;
    font-size: 14px;
    font-weight: 650;
  }

  .detail-title {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .detail-actions {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .desk-btn {
    display: inline-flex;
    min-height: 28px;
    align-items: center;
    gap: 5px;
    padding: 4px 10px;
    border: 1px solid var(--separator);
    border-radius: 7px;
    color: var(--text);
    background: var(--card);
    font-size: 11.5px;
    font-weight: 550;
    cursor: pointer;
  }

  .desk-btn:hover {
    background: var(--card-hover);
  }

  .desk-btn--compact {
    min-height: 26px;
    padding: 3px 9px;
    font-size: 11px;
  }

  .retention-options {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  .retention-pill {
    min-height: 32px;
    padding: 6px 14px;
    border: 1px solid var(--separator);
    border-radius: 8px;
    color: var(--text);
    background: var(--tray);
    font-size: 12.5px;
    font-weight: 600;
    cursor: pointer;
  }

  .retention-pill:hover {
    background: var(--button-hover);
  }

  .retention-pill--active {
    border-color: transparent;
    color: #fff;
    background: var(--meter-fill);
  }

  .stats-grid {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    gap: 10px;
  }

  .stat-box {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 10px 12px;
    border-radius: 9px;
    background: var(--tray);
  }

  .stat-box span {
    color: var(--secondary);
    font-size: 11px;
  }

  .stat-box strong {
    font-size: 16px;
    font-weight: 680;
    font-variant-numeric: tabular-nums;
  }

  .stat-box__span {
    font-size: 12px !important;
    font-weight: 600 !important;
  }

  .panel-card--danger {
    border-color: var(--error-border);
  }

  .danger-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
  }

  .danger-btn {
    flex: 0 0 auto;
    min-height: 32px;
    padding: 6px 14px;
    border: 1px solid var(--error-border);
    border-radius: 8px;
    color: var(--error);
    background: var(--error-bg);
    font-size: 12px;
    font-weight: 650;
    cursor: pointer;
  }

  .danger-btn:hover {
    background: color-mix(in srgb, var(--error) 18%, var(--tray));
  }

  .general-settings-wrap {
    max-width: 680px;
  }

  .empty-note {
    margin: 0;
    padding: 20px;
    color: var(--secondary);
    font-size: 12.5px;
  }
</style>
