<script lang="ts">
  import { onMount } from 'svelte';
  import {
    clearAnalyticsData,
    getAnalyticsStorageStats,
    getPricingStatus,
    refreshPricing,
    type PanelHeightMode,
  } from '../backend';
  import ConfirmationSheet from '../ConfirmationSheet.svelte';
  import Icon from '../Icon.svelte';
  import { t, translateBackendText, translateUpdateFailure } from '../i18n.svelte';
  import type { DesktopPlatform } from '../platform';
  import SelectMenu, { type SelectOption } from '../SelectMenu.svelte';
  import type {
    AnalyticsStorageStats,
    AppSettings,
    NotificationPreferences,
    PricingStatus,
    SettingsViewState,
    UpdateFailure,
    UpdateStatus,
  } from '../types';
  import { formatExactTokens } from './dashboardHelpers';
  import SegmentedControl from './SegmentedControl.svelte';

  type SettingsCategory = 'general' | 'appearance' | 'readings' | 'data' | 'updates';

  interface Props {
    settingsView: SettingsViewState;
    platform: DesktopPlatform;
    appVersion: string;
    panelHeightMode: PanelHeightMode;
    checkingUpdate: boolean;
    installingUpdate: boolean;
    updateStatus: UpdateStatus | null;
    updateError: UpdateFailure | null;
    reducedMotion?: boolean;
    onSaveSettings: (next: AppSettings) => void;
    onPanelHeightModeChange: (mode: PanelHeightMode) => void;
    onRequestNotifications: () => void;
    onOpenNotificationSettings: () => void;
    onCheckForUpdates: () => void;
    onInstallUpdate: () => void;
    onOpenUpdatePage: () => void;
    onCopyLogPath: () => Promise<void>;
    onOpenLogFolder: () => Promise<void>;
    onResetAllSettings: () => Promise<void>;
    onShowToast: (message: string) => void;
    onHistoryCleared: () => void;
  }

  let {
    settingsView,
    platform,
    appVersion,
    panelHeightMode,
    checkingUpdate,
    installingUpdate,
    updateStatus,
    updateError,
    reducedMotion = false,
    onSaveSettings,
    onPanelHeightModeChange,
    onRequestNotifications,
    onOpenNotificationSettings,
    onCheckForUpdates,
    onInstallUpdate,
    onOpenUpdatePage,
    onCopyLogPath,
    onOpenLogFolder,
    onResetAllSettings,
    onShowToast,
    onHistoryCleared,
  }: Props = $props();

  const settings = $derived(settingsView.settings);

  let activeCategory = $state<SettingsCategory>('general');
  let recordingShortcut = $state(false);

  let storageStats = $state<AnalyticsStorageStats | null>(null);
  let clearConfirmOpen = $state(false);
  let clearing = $state(false);
  let storageError = $state<string | null>(null);

  let resetConfirmOpen = $state(false);
  let resettingAll = $state(false);

  let pricingStatus = $state<PricingStatus | null>(null);
  let refreshingPricing = $state(false);
  let pricingError = $state<string | null>(null);

  let logActionError = $state<string | null>(null);

  let customUpdateSource = $state(false);
  let updateEndpointDraft = $state('');
  let updateEndpointInvalid = $state(false);
  let lastSavedUpdateEndpoint: string | null | undefined;

  let navListEl = $state<HTMLDivElement>();
  let navPillY = $state(5);
  let navPillH = $state(34);
  let navReady = $state(false);

  const CATEGORIES = $derived<Array<{ id: SettingsCategory; label: string }>>([
    { id: 'general', label: t('settings.general') },
    { id: 'appearance', label: t('settings.appearance') },
    { id: 'readings', label: t('desk.settings.catReadingsAndAlerts') },
    { id: 'data', label: t('desk.settings.catDataAndAdvanced') },
    { id: 'updates', label: t('settings.updates') },
  ]);

  const refreshOptions = $derived.by<SelectOption[]>(() => {
    const standard = [60, 180, 300, 600, 900, 1800];
    const cur = settings.refreshIntervalSeconds ?? 300;
    const allSecs = standard.includes(cur) ? standard : [...standard, cur].sort((a, b) => a - b);
    return allSecs.map((sec) => ({
      value: String(sec),
      label: t('settings.refreshMinutes', { minutes: Math.max(1, Math.round(sec / 60)) }),
    }));
  });

  const retentionOptions = $derived<SelectOption[]>([
    { value: '30', label: t('desk.settings.ret30') },
    { value: '90', label: t('desk.settings.ret90') },
    { value: '180', label: t('desk.settings.ret180') },
    { value: '365', label: t('desk.settings.ret365') },
    { value: '0', label: t('desk.settings.retInf') },
  ]);

  const panelWidthOptions = $derived<SelectOption[]>([
    { value: '320', label: t('settings.panelWidthCompact') },
    { value: '360', label: t('settings.panelWidthStandard') },
    { value: '400', label: t('settings.panelWidthWide') },
    { value: '460', label: t('settings.panelWidthExtraWide') },
  ]);

  const accountDisplayOptions = $derived<SelectOption[]>([
    { value: 'first', label: t('settings.accountDisplayFirst') },
    { value: 'lowestAvailable', label: t('settings.accountDisplayLowest') },
    { value: 'active', label: t('settings.accountDisplayActive') },
  ]);

  const logLevelOptions = $derived<SelectOption[]>([
    { value: 'error', label: t('settings.logError') },
    { value: 'warn', label: t('settings.logWarn') },
    { value: 'info', label: t('settings.logInfo') },
    { value: 'debug', label: t('settings.logDebug') },
  ]);

  const revealLogLabel = $derived(
    platform === 'macos'
      ? t('settings.revealFinder')
      : platform === 'windows'
        ? t('settings.revealExplorer')
        : t('settings.openContainingFolder'),
  );

  const anyNotificationEnabled = $derived(
    settings.notifications.almostOut ||
      settings.notifications.cuttingItClose ||
      settings.notifications.willRunOut,
  );

  const notificationsNeedAttention = $derived(
    anyNotificationEnabled && settingsView.notificationPermission !== 'granted',
  );

  const totalRecordCount = $derived(
    storageStats ? storageStats.totalRollupRows + storageStats.totalQuotaObservations : 0,
  );

  function syncNavPill() {
    const activeBtn = navListEl?.querySelector<HTMLElement>('.dset-nav-btn.on');
    if (activeBtn && activeBtn.offsetHeight > 0) {
      navPillY = activeBtn.offsetTop;
      navPillH = activeBtn.offsetHeight;
      if (!navReady) {
        requestAnimationFrame(() => {
          navReady = true;
        });
      }
    }
  }

  $effect(() => {
    void activeCategory;
    void CATEGORIES;
    syncNavPill();
  });

  onMount(() => {
    syncNavPill();
    void getPricingStatus()
      .then((status) => {
        if (status && typeof status.modelCount === 'number') {
          pricingStatus = status;
        }
      })
      .catch(() => undefined);
  });

  function loadStorageStats() {
    void getAnalyticsStorageStats()
      .then((s) => {
        storageStats = s;
      })
      .catch(() => undefined);
  }

  $effect(() => {
    void settings.analyticsRetentionDays;
    loadStorageStats();
  });

  $effect(() => {
    const saved = settings.updateEndpoint ?? null;
    if (saved !== lastSavedUpdateEndpoint) {
      lastSavedUpdateEndpoint = saved;
      if (saved) {
        customUpdateSource = true;
        updateEndpointDraft = saved;
      } else {
        customUpdateSource = false;
        updateEndpointDraft = '';
      }
      updateEndpointInvalid = false;
    }
  });

  function patch(partial: Partial<AppSettings>) {
    onSaveSettings({ ...settings, ...partial });
  }

  function patchNotification(key: keyof NotificationPreferences, enabled: boolean) {
    patch({ notifications: { ...settings.notifications, [key]: enabled } });
    if (enabled && settingsView.notificationPermission === 'prompt') {
      onRequestNotifications();
    }
  }

  function recordShortcut(event: KeyboardEvent) {
    if (!recordingShortcut) return;
    if (event.key === 'Tab') {
      recordingShortcut = false;
      return;
    }
    event.preventDefault();
    event.stopPropagation();
    if (event.key === 'Escape') {
      recordingShortcut = false;
      return;
    }
    if (event.key === 'Delete' || event.key === 'Backspace') {
      patch({ globalShortcut: null });
      recordingShortcut = false;
      return;
    }
    if (
      !(event.ctrlKey || event.altKey || event.metaKey) ||
      ['Control', 'Alt', 'Meta', 'Shift'].includes(event.key)
    ) {
      return;
    }
    const modifiers = [
      event.ctrlKey && 'Ctrl',
      event.altKey && 'Alt',
      event.shiftKey && 'Shift',
      event.metaKey && 'Super',
    ].filter(Boolean);
    const key = event.code.startsWith('Key')
      ? event.code.slice(3)
      : event.code.startsWith('Digit')
        ? event.code.slice(5)
        : event.key.length === 1
          ? event.key.toUpperCase()
          : event.key;
    patch({ globalShortcut: [...modifiers, key].join('+') });
    recordingShortcut = false;
  }

  function selectUpdateSourceMode(mode: string) {
    if (mode === 'custom') {
      customUpdateSource = true;
      updateEndpointDraft = settings.updateEndpoint ?? '';
      updateEndpointInvalid = false;
      return;
    }
    customUpdateSource = false;
    updateEndpointInvalid = false;
    if (settings.updateEndpoint !== null) {
      patch({ updateEndpoint: null });
    }
  }

  function saveCustomUpdateEndpoint() {
    const trimmed = updateEndpointDraft.trim();
    if (!trimmed) {
      customUpdateSource = false;
      updateEndpointInvalid = false;
      if (settings.updateEndpoint !== null) patch({ updateEndpoint: null });
      return;
    }
    try {
      const parsed = new URL(trimmed);
      if (parsed.protocol !== 'https:' || !parsed.hostname) {
        updateEndpointInvalid = true;
        return;
      }
    } catch {
      updateEndpointInvalid = true;
      return;
    }
    updateEndpointInvalid = false;
    if (trimmed !== settings.updateEndpoint) {
      patch({ updateEndpoint: trimmed });
    }
  }

  async function handleRefreshPricing() {
    if (refreshingPricing) return;
    refreshingPricing = true;
    pricingError = null;
    try {
      const updated = await refreshPricing();
      pricingStatus = updated;
      onShowToast(t('settings.modelPricingUpdated', { count: updated.modelCount }));
    } catch (cause) {
      pricingError =
        typeof cause === 'string'
          ? translateBackendText(cause)
          : cause instanceof Error && cause.message
            ? translateBackendText(cause.message)
            : t('settings.modelPricingFailed');
    } finally {
      refreshingPricing = false;
    }
  }

  async function handleCopyLogPath() {
    try {
      await onCopyLogPath();
      logActionError = null;
    } catch {
      logActionError = t('error.copyLogPathFailed');
    }
  }

  async function handleOpenLogFolder() {
    try {
      await onOpenLogFolder();
      logActionError = null;
    } catch {
      logActionError = t('error.revealLogFailed');
    }
  }

  async function confirmClearHistory() {
    if (clearing) return;
    clearing = true;
    storageError = null;
    try {
      const updated = await clearAnalyticsData();
      storageStats = updated;
      clearConfirmOpen = false;
      onHistoryCleared();
      onShowToast(t('desk.settings.clearedToast'));
    } catch (cause) {
      storageError =
        typeof cause === 'string'
          ? translateBackendText(cause)
          : cause instanceof Error && cause.message
            ? translateBackendText(cause.message)
            : t('desk.settings.clearFailed');
    } finally {
      clearing = false;
    }
  }

  async function confirmResetAllSettings() {
    if (resettingAll) return;
    resettingAll = true;
    try {
      await onResetAllSettings();
      resetConfirmOpen = false;
    } finally {
      resettingAll = false;
    }
  }
</script>

<div class="dset-split">
  <div
    bind:this={navListEl}
    class="dset-list"
    class:has-pill={navReady}
    role="tablist"
    aria-orientation="vertical"
    aria-label={t('desk.nav.settings')}
  >
    {#if navReady}
      <i
        class="dset-nav-pill"
        class:no-anim={reducedMotion}
        style={`height:${navPillH}px;transform:translateY(${navPillY}px)`}
        aria-hidden="true"
      ></i>
    {/if}
    {#each CATEGORIES as cat (cat.id)}
      {@const active = activeCategory === cat.id}
      <button
        type="button"
        role="tab"
        class="dset-nav-btn"
        class:on={active}
        aria-selected={active}
        onclick={() => (activeCategory = cat.id)}
      >
        <span>{cat.label}</span>
        {#if cat.id === 'readings' && notificationsNeedAttention}
          <span class="dset-warn-ic" aria-hidden="true">
            <Icon name="warning" size={12} strokeWidth={2.1} />
          </span>
        {:else if cat.id === 'updates' && updateStatus?.available}
          <i class="dset-upd-dot" aria-hidden="true"></i>
        {/if}
      </button>
    {/each}
  </div>

  <div class="dset-detail">
    {#key activeCategory}
      <div class="dset-detail-inner" class:dset-detail-anim={!reducedMotion}>
        {#if settingsView.integrationError}
          <div class="dset-callout warn" role="alert">
            <Icon name="warning" size={14} strokeWidth={2} />
            <span>{translateBackendText(settingsView.integrationError)}</span>
          </div>
        {/if}

        {#if activeCategory === 'general'}
          {#if settingsView.platformSummary}
            <div>
              <div class="dset-l">{t('settings.linux')}</div>
              <div class="dset-card">
                <div class="dset-r">
                  <span>{t('settings.desktopIntegration')}</span>
                  <span class="dset-sec">{settingsView.platformSummary}</span>
                </div>
              </div>
            </div>
          {/if}

          <div>
            <div class="dset-l">{t('settings.general')}</div>
            <div class="dset-card">
              <div class="dset-r">
                <span>{t('settings.showTotalSpend')}</span>
                <button
                  type="button"
                  class="dset-sw"
                  class:on={settings.showTotalSpend}
                  aria-label={t('settings.showTotalSpend')}
                  aria-pressed={settings.showTotalSpend}
                  onclick={() => patch({ showTotalSpend: !settings.showTotalSpend })}
                >
                  <i></i>
                </button>
              </div>

              <div class="dset-r">
                <span>{t('settings.refreshInterval')}</span>
                <SelectMenu
                  label={t('settings.refreshInterval')}
                  value={String(settings.refreshIntervalSeconds ?? 300)}
                  options={refreshOptions}
                  onChange={(value) => patch({ refreshIntervalSeconds: Number(value) })}
                />
              </div>

              <div class="dset-r">
                <span>{t('settings.launchAtLogin')}</span>
                <button
                  type="button"
                  class="dset-sw"
                  class:on={settings.launchAtLogin}
                  aria-label={t('settings.launchAtLogin')}
                  aria-pressed={settings.launchAtLogin}
                  onclick={() => patch({ launchAtLogin: !settings.launchAtLogin })}
                >
                  <i></i>
                </button>
              </div>

              <div class="dset-r">
                <span>{t('settings.globalShortcut')}</span>
                <div class="dset-actions">
                  <button
                    type="button"
                    class="dset-kbd-btn"
                    class:recording={recordingShortcut}
                    aria-pressed={recordingShortcut}
                    onclick={() => (recordingShortcut = !recordingShortcut)}
                    onkeydown={recordShortcut}
                    onblur={() => (recordingShortcut = false)}
                  >
                    {recordingShortcut
                      ? t('settings.typeShortcut')
                      : (settings.globalShortcut ?? t('settings.recordShortcut'))}
                  </button>
                  {#if settings.globalShortcut}
                    <button
                      type="button"
                      class="dset-icon-btn"
                      aria-label={t('settings.clearShortcut')}
                      onclick={() => patch({ globalShortcut: null })}
                    >
                      <Icon name="close" size={11} strokeWidth={2.2} />
                    </button>
                  {/if}
                </div>
              </div>
            </div>
          </div>
        {:else if activeCategory === 'appearance'}
          <div>
            <div class="dset-l">{t('settings.appearance')}</div>
            <div class="dset-card">
              <div class="dset-r">
                <span>{t('settings.language')}</span>
                <SegmentedControl
                  ariaLabel={t('settings.language')}
                  value={settings.language ?? 'system'}
                  options={[
                    { value: 'system', label: t('settings.languageSystem') },
                    { value: 'zhCn', label: t('settings.languageZhCn') },
                    { value: 'en', label: t('settings.languageEn') },
                  ]}
                  onChange={(val) => patch({ language: val as AppSettings['language'] })}
                  {reducedMotion}
                />
              </div>

              <div class="dset-r">
                <span>{t('settings.theme')}</span>
                <SegmentedControl
                  ariaLabel={t('settings.theme')}
                  value={settings.theme}
                  options={[
                    { value: 'system', label: t('settings.themeSystem') },
                    { value: 'light', label: t('settings.themeLight') },
                    { value: 'dark', label: t('settings.themeDark') },
                  ]}
                  onChange={(val) => patch({ theme: val as AppSettings['theme'] })}
                  {reducedMotion}
                />
              </div>

              <div class="dset-r">
                <span>{t('settings.density')}</span>
                <SegmentedControl
                  ariaLabel={t('settings.density')}
                  value={settings.density}
                  options={[
                    { value: 'default', label: t('settings.densityDefault') },
                    { value: 'compact', label: t('settings.densityCompact') },
                  ]}
                  onChange={(val) => patch({ density: val as AppSettings['density'] })}
                  {reducedMotion}
                />
              </div>

              <div class="dset-r">
                <span>{t('settings.timeFormat')}</span>
                <SegmentedControl
                  ariaLabel={t('settings.timeFormat')}
                  value={settings.timeFormat}
                  options={[
                    { value: 'system', label: t('settings.timeFormatAuto') },
                    { value: 'twelveHour', label: t('settings.timeFormat12') },
                    { value: 'twentyFourHour', label: t('settings.timeFormat24') },
                  ]}
                  onChange={(val) => patch({ timeFormat: val as AppSettings['timeFormat'] })}
                  {reducedMotion}
                />
              </div>

              <div class="dset-r">
                <span>{t('settings.reduceAnimations')}</span>
                <button
                  type="button"
                  class="dset-sw"
                  class:on={settings.reduceAnimations}
                  aria-label={t('settings.reduceAnimations')}
                  aria-pressed={settings.reduceAnimations}
                  onclick={() => patch({ reduceAnimations: !settings.reduceAnimations })}
                >
                  <i></i>
                </button>
              </div>
            </div>
          </div>

          <div>
            <div class="dset-l">{t('desk.settings.panelGroup')}</div>
            <div class="dset-card">
              {#if platform === 'macos'}
                <div class="dset-r">
                  <span>{t('settings.iconStyle')}</span>
                  <SegmentedControl
                    ariaLabel={t('settings.iconStyle')}
                    value={settings.menuBarStyle}
                    options={[
                      { value: 'text', label: t('settings.iconStyleText') },
                      { value: 'bars', label: t('settings.iconStyleBars') },
                    ]}
                    onChange={(val) => patch({ menuBarStyle: val as AppSettings['menuBarStyle'] })}
                    {reducedMotion}
                  />
                </div>
              {/if}

              {#if settingsView.trayAvailable}
                <div class="dset-r">
                  <span>{t('settings.windowMode')}</span>
                  <SegmentedControl
                    ariaLabel={t('settings.windowMode')}
                    value={settings.windowMode}
                    options={[
                      { value: 'popup', label: t('settings.windowModePopup') },
                      { value: 'floating', label: t('settings.windowModeFloating') },
                    ]}
                    onChange={(val) => patch({ windowMode: val as AppSettings['windowMode'] })}
                    {reducedMotion}
                  />
                </div>

                {#if platform === 'windows'}
                  <div class="dset-r">
                    <span>{t('settings.miniHub')}</span>
                    <button
                      type="button"
                      class="dset-sw"
                      class:on={Boolean(settings.miniHubEnabled)}
                      aria-label={t('settings.miniHub')}
                      aria-pressed={Boolean(settings.miniHubEnabled)}
                      onclick={() => patch({ miniHubEnabled: !settings.miniHubEnabled })}
                    >
                      <i></i>
                    </button>
                  </div>
                {/if}
              {/if}

              <div class="dset-r">
                <span>{t('settings.panelHeight')}</span>
                <SegmentedControl
                  ariaLabel={t('settings.panelHeight')}
                  value={panelHeightMode}
                  options={[
                    { value: 'automatic', label: t('settings.panelHeightAutomatic') },
                    { value: 'manual', label: t('settings.panelHeightManual') },
                  ]}
                  onChange={(val) => onPanelHeightModeChange(val as PanelHeightMode)}
                  {reducedMotion}
                />
              </div>

              <div class="dset-r">
                <span>{t('settings.panelWidth')}</span>
                <SelectMenu
                  label={t('settings.panelWidth')}
                  value={String(settings.panelWidth ?? 320)}
                  options={panelWidthOptions}
                  onChange={(val) => patch({ panelWidth: Number(val) })}
                />
              </div>
            </div>
          </div>
        {:else if activeCategory === 'readings'}
          <div>
            <div class="dset-l">{t('settings.usageDisplay')}</div>
            <div class="dset-card">
              <div class="dset-r">
                <span>{t('settings.showUsageAs')}</span>
                <SegmentedControl
                  ariaLabel={t('settings.showUsageAs')}
                  value={settings.usageDisplay}
                  options={[
                    { value: 'left', label: t('settings.usageLeft') },
                    { value: 'used', label: t('settings.usageUsed') },
                  ]}
                  onChange={(val) => patch({ usageDisplay: val as AppSettings['usageDisplay'] })}
                  {reducedMotion}
                />
              </div>

              <div class="dset-r">
                <span>{t('settings.accountDisplay')}</span>
                <SelectMenu
                  label={t('settings.accountDisplay')}
                  value={settings.accountDisplay ?? 'first'}
                  options={accountDisplayOptions}
                  onChange={(val) =>
                    patch({ accountDisplay: val as AppSettings['accountDisplay'] })}
                />
              </div>

              <div class="dset-r">
                <span>{t('settings.resetTimes')}</span>
                <SegmentedControl
                  ariaLabel={t('settings.resetTimes')}
                  value={settings.resetDisplay}
                  options={[
                    { value: 'countdown', label: t('settings.resetCountdown') },
                    { value: 'exact', label: t('settings.resetExact') },
                  ]}
                  onChange={(val) => patch({ resetDisplay: val as AppSettings['resetDisplay'] })}
                  {reducedMotion}
                />
              </div>

              <div class="dset-r">
                <span>{t('settings.alwaysShowPacing')}</span>
                <button
                  type="button"
                  class="dset-sw"
                  class:on={settings.alwaysShowPacing}
                  aria-label={t('settings.alwaysShowPacing')}
                  aria-pressed={settings.alwaysShowPacing}
                  onclick={() => patch({ alwaysShowPacing: !settings.alwaysShowPacing })}
                >
                  <i></i>
                </button>
              </div>
            </div>
          </div>

          <div>
            <div class="dset-l">{t('settings.notifications')}</div>
            <div class="dset-card">
              <div class="dset-r">
                <span>{t('settings.almostOut')}</span>
                <button
                  type="button"
                  class="dset-sw"
                  class:on={settings.notifications.almostOut}
                  aria-label={t('settings.almostOut')}
                  aria-pressed={settings.notifications.almostOut}
                  onclick={() => patchNotification('almostOut', !settings.notifications.almostOut)}
                >
                  <i></i>
                </button>
              </div>

              <div class="dset-r">
                <span>{t('settings.cuttingItClose')}</span>
                <button
                  type="button"
                  class="dset-sw"
                  class:on={settings.notifications.cuttingItClose}
                  aria-label={t('settings.cuttingItClose')}
                  aria-pressed={settings.notifications.cuttingItClose}
                  onclick={() =>
                    patchNotification('cuttingItClose', !settings.notifications.cuttingItClose)}
                >
                  <i></i>
                </button>
              </div>

              <div class="dset-r">
                <span>{t('settings.willRunOut')}</span>
                <button
                  type="button"
                  class="dset-sw"
                  class:on={settings.notifications.willRunOut}
                  aria-label={t('settings.willRunOut')}
                  aria-pressed={settings.notifications.willRunOut}
                  onclick={() =>
                    patchNotification('willRunOut', !settings.notifications.willRunOut)}
                >
                  <i></i>
                </button>
              </div>

              {#if notificationsNeedAttention}
                <div class="dset-r dset-perm-row" role="status">
                  <span class="dset-perm-lbl">
                    <Icon name="warning" size={13} strokeWidth={2.1} />
                    <span>
                      {settingsView.notificationPermission === 'denied'
                        ? t('settings.notificationsBlocked')
                        : t('settings.permissionRequired')}
                    </span>
                  </span>
                  <button
                    type="button"
                    class="dset-btn"
                    onclick={settingsView.notificationPermission === 'denied'
                      ? onOpenNotificationSettings
                      : onRequestNotifications}
                  >
                    {settingsView.notificationPermission === 'denied'
                      ? t('settings.openSettings')
                      : t('settings.allow')}
                  </button>
                </div>
              {/if}
            </div>
          </div>
        {:else if activeCategory === 'data'}
          <div>
            <div class="dset-l">{t('desk.settings.groupData')}</div>
            <div class="dset-card">
              <div class="dset-r">
                <span>{t('desk.settings.retentionShort')}</span>
                <SelectMenu
                  label={t('desk.settings.retentionShort')}
                  value={String(settings.analyticsRetentionDays ?? 365)}
                  options={retentionOptions}
                  onChange={(val) => patch({ analyticsRetentionDays: Number(val) })}
                />
              </div>

              <div class="dset-r">
                <span>{t('desk.settings.localRecords')}</span>
                <div class="dset-actions">
                  <span class="dset-sec">{formatExactTokens(totalRecordCount)}</span>
                  <button
                    type="button"
                    class="dset-btn danger"
                    disabled={clearing}
                    onclick={() => (clearConfirmOpen = true)}
                  >
                    {t('desk.settings.clearShort')}
                  </button>
                </div>
              </div>

              {#if storageError}
                <div class="dset-err" role="alert">{storageError}</div>
              {/if}
            </div>
          </div>

          <div>
            <div class="dset-l">{t('settings.advanced')}</div>
            <div class="dset-card">
              <div class="dset-r">
                <span>{t('settings.modelPricing')}</span>
                <div class="dset-actions">
                  {#if pricingStatus}
                    <span class="dset-sec">
                      {t('settings.modelPricingSummary', { count: pricingStatus.modelCount })}
                    </span>
                  {/if}
                  <button
                    type="button"
                    class="dset-btn"
                    disabled={refreshingPricing}
                    onclick={() => void handleRefreshPricing()}
                  >
                    {refreshingPricing
                      ? t('settings.modelPricingRefreshing')
                      : t('settings.modelPricingRefresh')}
                  </button>
                </div>
              </div>

              {#if pricingError}
                <div class="dset-err" role="alert">{pricingError}</div>
              {/if}

              <div class="dset-r">
                <span>{t('settings.logLevel')}</span>
                <SelectMenu
                  label={t('settings.logLevel')}
                  value={settings.logLevel}
                  options={logLevelOptions}
                  onChange={(val) => patch({ logLevel: val as AppSettings['logLevel'] })}
                />
              </div>

              <div class="dset-r">
                <span>{t('desk.settings.logFiles')}</span>
                <div class="dset-actions">
                  <button type="button" class="dset-btn" onclick={() => void handleCopyLogPath()}>
                    {t('settings.copyLogPath')}
                  </button>
                  <button type="button" class="dset-btn" onclick={() => void handleOpenLogFolder()}>
                    {revealLogLabel}
                  </button>
                </div>
              </div>

              {#if logActionError}
                <div class="dset-err" role="alert">{logActionError}</div>
              {/if}

              <div class="dset-r">
                <span>{t('common.resetAll')}</span>
                <button
                  type="button"
                  class="dset-btn danger"
                  disabled={resettingAll}
                  onclick={() => (resetConfirmOpen = true)}
                >
                  {t('settings.resetAllSettings')}
                </button>
              </div>
            </div>
          </div>
        {:else}
          <div>
            <div class="dset-l">{t('settings.updates')}</div>
            <div class="dset-card">
              <div class="dset-r">
                <span>{t('desk.settings.versionLabel')}</span>
                <div class="dset-actions">
                  <span class="dset-sec">{appVersion}</span>
                  {#if updateStatus?.available && updateStatus.version}
                    <button
                      type="button"
                      class="dset-btn primary"
                      disabled={installingUpdate}
                      onclick={() =>
                        updateStatus.installable ? onInstallUpdate() : onOpenUpdatePage()}
                    >
                      {updateStatus.version}
                    </button>
                  {/if}
                  <button
                    type="button"
                    class="dset-btn"
                    disabled={checkingUpdate}
                    onclick={onCheckForUpdates}
                  >
                    {checkingUpdate ? t('settings.checking') : t('desk.settings.checkUpdateShort')}
                  </button>
                </div>
              </div>

              <div class="dset-r">
                <span>{t('settings.autoCheckUpdates')}</span>
                <button
                  type="button"
                  class="dset-sw"
                  class:on={settings.autoCheckUpdates}
                  aria-label={t('settings.autoCheckUpdates')}
                  aria-pressed={settings.autoCheckUpdates}
                  onclick={() => patch({ autoCheckUpdates: !settings.autoCheckUpdates })}
                >
                  <i></i>
                </button>
              </div>

              <div class="dset-r">
                <span>{t('settings.updateSource')}</span>
                <SegmentedControl
                  ariaLabel={t('settings.updateSource')}
                  value={customUpdateSource ? 'custom' : 'default'}
                  options={[
                    { value: 'default', label: t('desk.settings.updateDefaultShort') },
                    { value: 'custom', label: t('desk.settings.updateCustomShort') },
                  ]}
                  onChange={selectUpdateSourceMode}
                  {reducedMotion}
                />
              </div>

              {#if customUpdateSource}
                <div class="dset-r dset-stack">
                  <div class="dset-url-editor">
                    <input
                      type="url"
                      class="dset-inp"
                      aria-label={t('settings.updateSourceAria')}
                      placeholder={t('settings.updateSourcePlaceholder')}
                      bind:value={updateEndpointDraft}
                      oninput={() => (updateEndpointInvalid = false)}
                      onkeydown={(event) => {
                        if (event.key === 'Enter') {
                          event.preventDefault();
                          saveCustomUpdateEndpoint();
                        }
                      }}
                    />
                    <button
                      type="button"
                      class="dset-btn"
                      disabled={updateEndpointDraft.trim() === (settings.updateEndpoint ?? '')}
                      onclick={saveCustomUpdateEndpoint}
                    >
                      {t('common.save')}
                    </button>
                  </div>
                  {#if updateEndpointInvalid}
                    <span class="dset-err-inline" role="alert">
                      {t('settings.updateSourceInvalid')}
                    </span>
                  {/if}
                </div>
              {/if}

              {#if updateError}
                {@const localizedErr = translateUpdateFailure(updateError)}
                <div class="dset-err" role="alert">{localizedErr.message}</div>
              {/if}
            </div>
          </div>
        {/if}
      </div>
    {/key}
  </div>
</div>

{#if clearConfirmOpen}
  <ConfirmationSheet
    title={t('desk.settings.clearConfirmTitle')}
    message={t('desk.settings.clearConfirmMessage')}
    confirmLabel={t('desk.settings.clearConfirmAction')}
    pending={clearing}
    onConfirm={() => void confirmClearHistory()}
    onCancel={() => (clearConfirmOpen = false)}
  />
{/if}

{#if resetConfirmOpen}
  <ConfirmationSheet
    title={t('confirm.resetSettingsTitle')}
    message={t('confirm.resetSettingsMessage')}
    confirmLabel={t('common.resetAll')}
    pending={resettingAll}
    onConfirm={() => void confirmResetAllSettings()}
    onCancel={() => (resetConfirmOpen = false)}
  />
{/if}

<style>
  .dset-split {
    display: grid;
    min-height: 0;
    flex: 1;
    grid-template-columns: 196px minmax(0, 1fr);
    column-gap: 20px;
    padding: 16px 0 0 24px;
  }

  .dset-list {
    position: relative;
    display: flex;
    align-self: start;
    flex-direction: column;
    gap: 2px;
    padding: 5px;
    border-radius: 11px;
    background: var(--desk-card);
  }

  .dset-nav-pill {
    position: absolute;
    top: 0;
    right: 5px;
    left: 5px;
    border-radius: 8px;
    background: var(--desk-subcard);
    box-shadow: inset 0 0 0 1px var(--separator);
    pointer-events: none;
    transition:
      transform 220ms cubic-bezier(0.22, 1, 0.36, 1),
      height 180ms cubic-bezier(0.22, 1, 0.36, 1);
  }

  .dset-nav-pill.no-anim {
    transition: none;
  }

  .dset-nav-btn {
    position: relative;
    z-index: 1;
    display: flex;
    width: 100%;
    height: 34px;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 0 10px;
    border: 0;
    border-radius: 8px;
    color: var(--secondary);
    background: transparent;
    font: inherit;
    font-size: 12.5px;
    font-weight: 500;
    text-align: left;
    cursor: pointer;
    transition:
      color 120ms ease,
      background-color 120ms ease;
  }

  .dset-nav-btn:hover:not(.on) {
    color: var(--text);
    background: var(--desk-card-hover);
  }

  .dset-nav-btn.on {
    color: var(--text);
    font-weight: 600;
  }

  .dset-list:not(.has-pill) .dset-nav-btn.on {
    background: var(--desk-subcard);
    box-shadow: inset 0 0 0 1px var(--separator);
  }

  .dset-warn-ic {
    display: inline-flex;
    color: var(--warning, #f59e0b);
  }

  .dset-upd-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--meter-fill);
  }

  .dset-detail {
    padding: 0 24px 24px 0;
    overflow-y: auto;
  }

  @keyframes dset-detail-in {
    from {
      opacity: 0;
      transform: translateY(3px);
    }
    to {
      opacity: 1;
      transform: none;
    }
  }

  .dset-detail-inner {
    display: flex;
    max-width: 620px;
    flex-direction: column;
    gap: 16px;
  }

  .dset-detail-anim {
    animation: dset-detail-in 150ms cubic-bezier(0.22, 1, 0.36, 1) both;
  }

  .dset-callout {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 12px;
    border: 1px solid var(--separator);
    border-radius: 9px;
    background: var(--desk-card);
    font-size: 12px;
  }

  .dset-callout.warn {
    color: var(--warning, #f59e0b);
  }

  .dset-l {
    padding: 0 4px 6px;
    color: var(--secondary);
    font-size: 11.5px;
    font-weight: 600;
  }

  .dset-card {
    overflow: hidden;
    border-radius: 11px;
    background: var(--desk-card);
  }

  .dset-card > * + * {
    border-top: 1px solid var(--separator);
  }

  .dset-r {
    display: flex;
    min-height: 42px;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    padding: 0 16px;
    font-size: 12.5px;
  }

  .dset-stack {
    flex-direction: column;
    align-items: stretch;
    justify-content: center;
    gap: 6px;
    padding: 10px 16px;
  }

  .dset-perm-row {
    background: color-mix(in srgb, var(--warning, #f59e0b) 8%, transparent);
  }

  .dset-perm-lbl {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--warning, #f59e0b);
    font-size: 12px;
    font-weight: 500;
  }

  .dset-actions {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-shrink: 0;
  }

  .dset-sec {
    color: var(--secondary);
    font-size: 12px;
    font-variant-numeric: tabular-nums;
  }

  .dset-sw {
    position: relative;
    width: 30px;
    height: 17px;
    flex-shrink: 0;
    padding: 0;
    border: 0;
    border-radius: 99px;
    background: var(--meter-track);
    cursor: pointer;
    transition: background-color 150ms ease;
  }

  .dset-sw i {
    position: absolute;
    top: 2px;
    left: 2px;
    width: 13px;
    height: 13px;
    border-radius: 50%;
    background: #fff;
    box-shadow: 0 1px 2px rgba(0, 0, 0, 0.28);
    transition: transform 150ms cubic-bezier(0.22, 1, 0.36, 1);
  }

  .dset-sw.on {
    background: var(--meter-fill);
  }

  .dset-sw.on i {
    transform: translateX(13px);
  }

  .dset-btn {
    display: inline-flex;
    height: 26px;
    align-items: center;
    padding: 0 10px;
    border: 1px solid var(--separator);
    border-radius: 7px;
    color: var(--text);
    background: var(--desk-subcard);
    font: inherit;
    font-size: 11.5px;
    font-weight: 500;
    line-height: 1;
    cursor: pointer;
    white-space: nowrap;
    transition:
      background-color 120ms ease,
      color 120ms ease;
  }

  .dset-btn:hover:not(:disabled) {
    background: var(--desk-card-hover);
  }

  .dset-btn:disabled {
    opacity: 0.55;
    cursor: default;
  }

  .dset-btn.primary {
    border-color: transparent;
    color: #fff;
    background: var(--meter-fill);
  }

  .dset-btn.danger {
    color: var(--meter-critical, #ef4444);
    border-color: color-mix(in srgb, var(--meter-critical, #ef4444) 28%, var(--separator));
  }

  .dset-btn.danger:hover:not(:disabled) {
    background: color-mix(in srgb, var(--meter-critical, #ef4444) 11%, transparent);
  }

  .dset-kbd-btn {
    display: inline-flex;
    height: 26px;
    max-width: 150px;
    align-items: center;
    padding: 0 10px;
    overflow: hidden;
    border: 1px solid var(--separator);
    border-radius: 7px;
    color: var(--text);
    background: var(--desk-subcard);
    font-family: ui-monospace, 'Cascadia Mono', Consolas, monospace;
    font-size: 11.5px;
    line-height: 1;
    text-overflow: ellipsis;
    white-space: nowrap;
    cursor: pointer;
  }

  .dset-kbd-btn:hover {
    background: var(--desk-card-hover);
  }

  .dset-kbd-btn.recording {
    border-color: var(--meter-fill);
    color: var(--meter-fill);
  }

  .dset-icon-btn {
    display: inline-grid;
    width: 26px;
    height: 26px;
    padding: 0;
    border: 1px solid var(--separator);
    border-radius: 7px;
    color: var(--secondary);
    background: var(--desk-subcard);
    cursor: pointer;
    place-items: center;
  }

  .dset-icon-btn:hover {
    color: var(--text);
    background: var(--desk-card-hover);
  }

  .dset-url-editor {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .dset-inp {
    min-width: 0;
    flex: 1;
    height: 26px;
    padding: 0 9px;
    border: 1px solid var(--separator);
    border-radius: 7px;
    color: var(--text);
    background: var(--desk-subcard);
    font: inherit;
    font-size: 11.5px;
    outline: none;
  }

  .dset-inp:focus {
    border-color: var(--meter-fill);
  }

  .dset-err {
    padding: 7px 16px;
    color: var(--error);
    font-size: 11.5px;
  }

  .dset-err-inline {
    color: var(--error);
    font-size: 11px;
  }
</style>
