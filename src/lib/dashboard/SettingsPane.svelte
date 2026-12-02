<script lang="ts">
  import { clearAnalyticsData, getAnalyticsStorageStats } from '../backend';
  import ConfirmationSheet from '../ConfirmationSheet.svelte';
  import { t, translateBackendText } from '../i18n.svelte';
  import type { DesktopPlatform } from '../platform';
  import type {
    AnalyticsStorageStats,
    AppSettings,
    SettingsViewState,
    UpdateStatus,
  } from '../types';
  import { formatExactTokens } from './dashboardHelpers';

  interface Props {
    settingsView: SettingsViewState;
    platform: DesktopPlatform;
    appVersion: string;
    checkingUpdate: boolean;
    installingUpdate: boolean;
    updateStatus: UpdateStatus | null;
    onSaveSettings: (next: AppSettings) => void;
    onRequestNotifications: () => void;
    onCheckForUpdates: () => void;
    onInstallUpdate: () => void;
    onOpenUpdatePage: () => void;
    onOpenLogFolder: () => Promise<void>;
    onShowToast: (message: string) => void;
    onHistoryCleared: () => void;
  }

  let {
    settingsView,
    platform,
    appVersion,
    checkingUpdate,
    installingUpdate,
    updateStatus,
    onSaveSettings,
    onRequestNotifications,
    onCheckForUpdates,
    onInstallUpdate,
    onOpenUpdatePage,
    onOpenLogFolder,
    onShowToast,
    onHistoryCleared,
  }: Props = $props();

  const settings = $derived(settingsView.settings);

  let storageStats = $state<AnalyticsStorageStats | null>(null);
  let clearConfirmOpen = $state(false);
  let clearing = $state(false);
  let storageError = $state<string | null>(null);

  const RETENTION_OPTIONS = [
    [30, 'desk.settings.ret30'],
    [90, 'desk.settings.ret90'],
    [180, 'desk.settings.ret180'],
    [365, 'desk.settings.ret365'],
    [0, 'desk.settings.retInf'],
  ] as const;

  const REFRESH_OPTIONS = [
    [60, '1m'],
    [120, '2m'],
    [300, '5m'],
    [900, '15m'],
  ] as const;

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

  const paceAlertsEnabled = $derived(
    settings.notifications.almostOut ||
      settings.notifications.cuttingItClose ||
      settings.notifications.willRunOut,
  );

  function togglePaceAlerts() {
    const nextEnabled = !paceAlertsEnabled;
    if (nextEnabled && settingsView.notificationPermission === 'prompt') {
      onRequestNotifications();
    }
    onSaveSettings({
      ...settings,
      notifications: {
        almostOut: nextEnabled,
        cuttingItClose: nextEnabled,
        willRunOut: nextEnabled,
      },
    });
  }

  const totalRecordCount = $derived(
    storageStats ? storageStats.totalRollupRows + storageStats.totalQuotaObservations : 0,
  );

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
</script>

<div>
  <div class="dset-l">{t('settings.appearance')}</div>
  <div class="dset-card">
    <div class="dset-r">
      <span>{t('desk.settings.theme')}</span>
      <div class="dset-seg">
        {#each [['system', t('settings.themeSystem')], ['light', t('settings.themeLight')], ['dark', t('settings.themeDark')]] as [val, lbl] (val)}
          <button
            type="button"
            class:on={settings.theme === val}
            onclick={() =>
              settings.theme !== val &&
              onSaveSettings({ ...settings, theme: val as AppSettings['theme'] })}
          >
            {lbl}
          </button>
        {/each}
      </div>
    </div>

    <div class="dset-r">
      <span>{t('settings.language')}</span>
      <div class="dset-seg">
        {#each [['system', t('settings.themeSystem')], ['zhCn', '简体中文'], ['en', 'English']] as [val, lbl] (val)}
          <button
            type="button"
            class:on={settings.language === val}
            onclick={() =>
              settings.language !== val &&
              onSaveSettings({ ...settings, language: val as AppSettings['language'] })}
          >
            {lbl}
          </button>
        {/each}
      </div>
    </div>

    <div class="dset-r">
      <span>{t('settings.density')}</span>
      <div class="dset-seg">
        {#each [['default', t('settings.densityDefault')], ['compact', t('settings.densityCompact')]] as [val, lbl] (val)}
          <button
            type="button"
            class:on={settings.density === val}
            onclick={() =>
              settings.density !== val &&
              onSaveSettings({ ...settings, density: val as AppSettings['density'] })}
          >
            {lbl}
          </button>
        {/each}
      </div>
    </div>
  </div>
</div>

<div>
  <div class="dset-l">{t('desk.settings.groupReadings')}</div>
  <div class="dset-card">
    <div class="dset-r">
      <span>{t('desk.settings.quotaValue')}</span>
      <div class="dset-seg">
        {#each [['left', t('trayUsage.left')], ['used', t('trayUsage.used')]] as [val, lbl] (val)}
          <button
            type="button"
            class:on={settings.usageDisplay === val}
            onclick={() =>
              settings.usageDisplay !== val &&
              onSaveSettings({ ...settings, usageDisplay: val as AppSettings['usageDisplay'] })}
          >
            {lbl}
          </button>
        {/each}
      </div>
    </div>

    <div class="dset-r">
      <span>{t('desk.settings.resetTime')}</span>
      <div class="dset-seg">
        {#each [['countdown', t('desk.settings.resetCountdown')], ['exact', t('desk.settings.resetExact')]] as [val, lbl] (val)}
          <button
            type="button"
            class:on={settings.resetDisplay === val}
            onclick={() =>
              settings.resetDisplay !== val &&
              onSaveSettings({ ...settings, resetDisplay: val as AppSettings['resetDisplay'] })}
          >
            {lbl}
          </button>
        {/each}
      </div>
    </div>

    <div class="dset-r">
      <span>{t('desk.settings.paceAlert')}</span>
      <button
        type="button"
        class="dset-sw"
        class:on={paceAlertsEnabled}
        aria-label={t('desk.settings.paceAlert')}
        aria-pressed={paceAlertsEnabled}
        onclick={togglePaceAlerts}
      >
        <i></i>
      </button>
    </div>

    <div class="dset-r">
      <span>{t('desk.settings.trayRing')}</span>
      <button
        type="button"
        class="dset-sw"
        class:on={settings.showTotalSpend}
        aria-label={t('desk.settings.trayRing')}
        aria-pressed={settings.showTotalSpend}
        onclick={() => onSaveSettings({ ...settings, showTotalSpend: !settings.showTotalSpend })}
      >
        <i></i>
      </button>
    </div>
  </div>
</div>

<div>
  <div class="dset-l">{t('desk.settings.groupWindow')}</div>
  <div class="dset-card">
    <div class="dset-r">
      <span>{t('desk.settings.refreshInterval')}</span>
      <div class="dset-seg">
        {#each REFRESH_OPTIONS as [sec, lbl] (sec)}
          <button
            type="button"
            class:on={settings.refreshIntervalSeconds === sec}
            onclick={() =>
              settings.refreshIntervalSeconds !== sec &&
              onSaveSettings({ ...settings, refreshIntervalSeconds: sec })}
          >
            {lbl}
          </button>
        {/each}
      </div>
    </div>

    {#if platform === 'windows'}
      <div class="dset-r">
        <span>{t('desk.settings.miniHub')}</span>
        <button
          type="button"
          class="dset-sw"
          class:on={Boolean(settings.miniHubEnabled)}
          aria-label={t('desk.settings.miniHub')}
          aria-pressed={Boolean(settings.miniHubEnabled)}
          onclick={() => onSaveSettings({ ...settings, miniHubEnabled: !settings.miniHubEnabled })}
        >
          <i></i>
        </button>
      </div>
    {/if}

    <div class="dset-r">
      <span>{t('settings.launchAtLogin')}</span>
      <button
        type="button"
        class="dset-sw"
        class:on={settings.launchAtLogin}
        aria-label={t('settings.launchAtLogin')}
        aria-pressed={settings.launchAtLogin}
        onclick={() => onSaveSettings({ ...settings, launchAtLogin: !settings.launchAtLogin })}
      >
        <i></i>
      </button>
    </div>
  </div>
</div>

<div>
  <div class="dset-l">{t('desk.settings.groupData')}</div>
  <div class="dset-card">
    <div class="dset-r">
      <span>{t('desk.settings.retentionShort')}</span>
      <div class="dset-seg">
        {#each RETENTION_OPTIONS as [days, key] (days)}
          {@const currentDays = settings.analyticsRetentionDays ?? 365}
          <button
            type="button"
            class:on={currentDays === days}
            onclick={() =>
              currentDays !== days && onSaveSettings({ ...settings, analyticsRetentionDays: days })}
          >
            {t(key)}
          </button>
        {/each}
      </div>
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
  <div class="dset-l">{t('desk.settings.groupAbout')}</div>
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
            onclick={() => (updateStatus.installable ? onInstallUpdate() : onOpenUpdatePage())}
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
          {checkingUpdate ? t('app.updating') : t('desk.settings.checkUpdateShort')}
        </button>
        <button type="button" class="dset-btn" onclick={() => void onOpenLogFolder()}>
          {t('desk.settings.logsShort')}
        </button>
      </div>
    </div>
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

<style>
  .dset-l {
    padding: 0 4px 5px;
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
    min-height: 40px;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    padding: 0 14px;
    font-size: 12.5px;
  }

  .dset-actions {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .dset-sec {
    color: var(--secondary);
  }

  .dset-seg {
    display: inline-flex;
    gap: 2px;
    padding: 2px;
    border-radius: 8px;
    background: var(--desk-seg-bg);
  }

  .dset-seg button {
    height: 22px;
    padding: 0 9px;
    border: 0;
    border-radius: 6px;
    color: var(--secondary);
    background: transparent;
    font-size: 11.5px;
    cursor: pointer;
    white-space: nowrap;
  }

  .dset-seg button:hover {
    color: var(--text);
  }

  .dset-seg button.on {
    color: var(--text);
    background: var(--desk-elevated);
    box-shadow: 0 1px 2px rgba(0, 0, 0, 0.16);
    font-weight: 600;
  }

  .dset-sw {
    position: relative;
    width: 28px;
    height: 16px;
    flex-shrink: 0;
    padding: 0;
    border: 0;
    border-radius: 99px;
    background: var(--meter-track);
    cursor: pointer;
    transition: background-color 140ms ease;
  }

  .dset-sw i {
    position: absolute;
    top: 2px;
    left: 2px;
    width: 12px;
    height: 12px;
    border-radius: 50%;
    background: #fff;
    box-shadow: 0 1px 2px rgba(0, 0, 0, 0.28);
    transition: left 140ms ease;
  }

  .dset-sw.on {
    background: var(--meter-fill);
  }

  .dset-sw.on i {
    left: 14px;
  }

  .dset-btn {
    display: inline-flex;
    height: 24px;
    align-items: center;
    padding: 0 9px;
    border: 0;
    border-radius: 6px;
    color: var(--secondary);
    background: var(--desk-seg-bg);
    font-size: 11.5px;
    font-weight: 500;
    cursor: pointer;
  }

  .dset-btn:hover:not(:disabled) {
    color: var(--text);
    background: var(--button-hover);
  }

  .dset-btn.primary {
    color: #fff;
    background: var(--meter-fill);
  }

  .dset-btn.danger:hover:not(:disabled) {
    color: var(--meter-critical);
    background: color-mix(in srgb, var(--meter-critical) 12%, transparent);
  }

  .dset-err {
    padding: 6px 14px;
    color: var(--error);
    font-size: 11.5px;
  }
</style>
