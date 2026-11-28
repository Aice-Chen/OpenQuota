<script lang="ts">
  import { onMount } from 'svelte';
  import { getPricingStatus, refreshPricing, type PanelHeightMode } from './backend';
  import Icon from './Icon.svelte';
  import { t, translateBackendText, translateUpdateFailure } from './i18n.svelte';
  import type { DesktopPlatform } from './platform';
  import SelectMenu from './SelectMenu.svelte';
  import type {
    AppSettings,
    NotificationPreferences,
    PricingStatus,
    SettingsViewState,
    UpdateFailure,
  } from './types';

  interface Props {
    settingsView: SettingsViewState;
    platform: DesktopPlatform;
    panelHeightMode: PanelHeightMode;
    onChange: (settings: AppSettings) => void;
    onPanelHeightModeChange: (mode: PanelHeightMode) => void;
    onRequestNotifications: () => void;
    onOpenNotificationSettings: () => void;
    updateError: UpdateFailure | null;
    checkingUpdate: boolean;
    onCheckForUpdates: () => void;
    onCustomize: () => void;
    onCopyLogPath: () => Promise<void>;
    onOpenLogFolder: () => Promise<void>;
    onResetAllSettings: () => void;
  }
  let {
    settingsView,
    platform,
    panelHeightMode,
    onChange,
    onPanelHeightModeChange,
    onRequestNotifications,
    onOpenNotificationSettings,
    updateError,
    checkingUpdate,
    onCheckForUpdates,
    onCustomize,
    onCopyLogPath,
    onOpenLogFolder,
    onResetAllSettings,
  }: Props = $props();
  let recording = $state(false);
  let logActionError = $state<string | null>(null);
  let pricingStatus = $state<PricingStatus | null>(null);
  let refreshingPricing = $state(false);
  let pricingMessage = $state<string | null>(null);
  let pricingError = $state<string | null>(null);
  let customUpdateSource = $state(false);
  let updateEndpointDraft = $state('');
  let updateEndpointInvalid = $state(false);
  let lastSavedUpdateEndpoint: string | null | undefined;
  const settings = $derived(settingsView.settings);

  onMount(() => {
    void getPricingStatus()
      .then((status) => {
        if (status && typeof status.modelCount === 'number') {
          pricingStatus = status;
        }
      })
      .catch(() => undefined);
  });

  async function handleRefreshPricing() {
    if (refreshingPricing) return;
    refreshingPricing = true;
    pricingError = null;
    pricingMessage = null;
    try {
      const updated = await refreshPricing();
      pricingStatus = updated;
      pricingMessage = t('settings.modelPricingUpdated', { count: updated.modelCount });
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

  function patch(value: Partial<AppSettings>) {
    onChange({ ...settings, ...value });
  }
  function patchNotification(key: keyof NotificationPreferences, enabled: boolean) {
    patch({ notifications: { ...settings.notifications, [key]: enabled } });
    if (enabled && settingsView.notificationPermission === 'prompt') onRequestNotifications();
  }
  async function copyLogPath() {
    try {
      await onCopyLogPath();
      logActionError = null;
    } catch {
      logActionError = t('error.copyLogPathFailed');
    }
  }
  async function revealLogFile() {
    try {
      await onOpenLogFolder();
      logActionError = null;
    } catch {
      logActionError = t('error.revealLogFailed');
    }
  }
  function record(event: KeyboardEvent) {
    if (!recording) return;
    if (event.key === 'Tab') {
      recording = false;
      return;
    }
    event.preventDefault();
    event.stopPropagation();
    if (event.key === 'Escape') {
      recording = false;
      return;
    }
    if (event.key === 'Delete' || event.key === 'Backspace') {
      patch({ globalShortcut: null });
      recording = false;
      return;
    }
    if (
      !(event.ctrlKey || event.altKey || event.metaKey) ||
      ['Control', 'Alt', 'Meta', 'Shift'].includes(event.key)
    )
      return;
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
    recording = false;
  }
</script>

<section class="screen settings-screen" aria-label={t('common.settings')}>
  {#if settingsView.integrationError}<div
      class="ui-callout ui-callout--warning settings-top-alert"
      role="alert"
    >
      <span class="ui-callout__icon" aria-hidden="true"
        ><Icon name="warning" size={14} strokeWidth={2} /></span
      >
      <span class="ui-callout__body"
        ><strong>{translateBackendText(settingsView.integrationError)}</strong></span
      >
    </div>{/if}

  {#if settingsView.platformSummary}<div class="settings-section">
      <h2>{t('settings.linux')}</h2>
      <div class="setting-row">
        <span
          ><b>{t('settings.desktopIntegration')}</b><small>{settingsView.platformSummary}</small
          ></span
        >
      </div>
    </div>{/if}

  <div class="settings-section">
    <h2>{t('settings.general')}</h2>
    <label class="setting-row"
      ><span><b>{t('settings.showTotalSpend')}</b></span><input
        type="checkbox"
        checked={settings.showTotalSpend}
        onchange={(event) => patch({ showTotalSpend: event.currentTarget.checked })}
      /></label
    >
    <div class="setting-row">
      <span><b>{t('settings.refreshInterval')}</b></span><SelectMenu
        label={t('settings.refreshInterval')}
        value={String(settings.refreshIntervalSeconds ?? 300)}
        options={[
          { value: '60', label: t('settings.refreshMinutes', { minutes: 1 }) },
          { value: '180', label: t('settings.refreshMinutes', { minutes: 3 }) },
          { value: '300', label: t('settings.refreshMinutes', { minutes: 5 }) },
          { value: '600', label: t('settings.refreshMinutes', { minutes: 10 }) },
          { value: '900', label: t('settings.refreshMinutes', { minutes: 15 }) },
          { value: '1800', label: t('settings.refreshMinutes', { minutes: 30 }) },
        ]}
        onChange={(value) => patch({ refreshIntervalSeconds: Number(value) })}
      />
    </div>
    <label class="setting-row"
      ><span><b>{t('settings.launchAtLogin')}</b></span><input
        type="checkbox"
        checked={settings.launchAtLogin}
        onchange={(event) => patch({ launchAtLogin: event.currentTarget.checked })}
      /></label
    >
    <div class="setting-row">
      <span><b>{t('settings.globalShortcut')}</b></span>
      <div class="shortcut-field">
        <button
          class:recording
          type="button"
          aria-pressed={recording}
          aria-describedby="shortcut-recording-help"
          data-tooltip={t('settings.shortcutTooltip')}
          onclick={() => (recording = !recording)}
          onkeydown={record}
          onblur={() => (recording = false)}
          >{recording
            ? t('settings.typeShortcut')
            : (settings.globalShortcut ?? t('settings.recordShortcut'))}</button
        >{#if settings.globalShortcut}<button
            class="shortcut-clear"
            type="button"
            aria-label={t('settings.clearShortcut')}
            onclick={() => patch({ globalShortcut: null })}
            ><Icon name="close" size={10} strokeWidth={2.2} /></button
          >{/if}
      </div>
      <small id="shortcut-recording-help" class="sr-only">{t('settings.shortcutHelp')}</small>
    </div>
  </div>

  <div class="settings-section">
    <h2>{t('settings.appearance')}</h2>
    <div class="setting-row">
      <span><b>{t('settings.language')}</b></span><SelectMenu
        label={t('settings.language')}
        value={settings.language ?? 'system'}
        options={[
          { value: 'system', label: t('settings.languageSystem') },
          { value: 'zhCn', label: t('settings.languageZhCn') },
          { value: 'en', label: t('settings.languageEn') },
        ]}
        onChange={(value) => patch({ language: value as AppSettings['language'] })}
      />
    </div>
    {#if platform === 'macos'}
      <div class="setting-row">
        <span><b>{t('settings.iconStyle')}</b></span><SelectMenu
          label={t('settings.iconStyle')}
          value={settings.menuBarStyle}
          options={[
            { value: 'text', label: t('settings.iconStyleText') },
            { value: 'bars', label: t('settings.iconStyleBars') },
          ]}
          onChange={(value) => patch({ menuBarStyle: value as AppSettings['menuBarStyle'] })}
        />
      </div>
    {/if}
    <div class="setting-row">
      <span><b>{t('settings.theme')}</b></span><SelectMenu
        label={t('settings.theme')}
        value={settings.theme}
        options={[
          { value: 'system', label: t('settings.themeSystem') },
          { value: 'light', label: t('settings.themeLight') },
          { value: 'dark', label: t('settings.themeDark') },
        ]}
        onChange={(value) => patch({ theme: value as AppSettings['theme'] })}
      />
    </div>
    <div class="setting-row">
      <span><b>{t('settings.density')}</b></span><SelectMenu
        label={t('settings.density')}
        value={settings.density}
        options={[
          { value: 'default', label: t('settings.densityDefault') },
          { value: 'compact', label: t('settings.densityCompact') },
        ]}
        onChange={(value) => patch({ density: value as AppSettings['density'] })}
      />
    </div>
    <label class="setting-row"
      ><span><b>{t('settings.reduceAnimations')}</b></span><input
        type="checkbox"
        checked={settings.reduceAnimations}
        onchange={(event) => patch({ reduceAnimations: event.currentTarget.checked })}
      /></label
    >
    {#if settingsView.trayAvailable}
      <div class="setting-row">
        <span><b>{t('settings.windowMode')}</b></span><SelectMenu
          label={t('settings.windowMode')}
          value={settings.windowMode}
          options={[
            { value: 'popup', label: t('settings.windowModePopup') },
            { value: 'floating', label: t('settings.windowModeFloating') },
          ]}
          onChange={(value) => patch({ windowMode: value as AppSettings['windowMode'] })}
        />
      </div>
      {#if platform === 'windows'}
        <label class="setting-row"
          ><span><b>{t('settings.miniHub')}</b></span><input
            type="checkbox"
            checked={Boolean(settings.miniHubEnabled)}
            onchange={(event) => patch({ miniHubEnabled: event.currentTarget.checked })}
          /></label
        >
      {/if}
    {/if}
    <div class="setting-row">
      <span><b>{t('settings.panelHeight')}</b></span><SelectMenu
        label={t('settings.panelHeight')}
        value={panelHeightMode}
        options={[
          { value: 'automatic', label: t('settings.panelHeightAutomatic') },
          { value: 'manual', label: t('settings.panelHeightManual') },
        ]}
        onChange={(value) => onPanelHeightModeChange(value as PanelHeightMode)}
      />
    </div>
    <div class="setting-row">
      <span><b>{t('settings.panelWidth')}</b></span><SelectMenu
        label={t('settings.panelWidth')}
        value={String(settings.panelWidth ?? 320)}
        options={[
          { value: '320', label: t('settings.panelWidthCompact') },
          { value: '360', label: t('settings.panelWidthStandard') },
          { value: '400', label: t('settings.panelWidthWide') },
          { value: '460', label: t('settings.panelWidthExtraWide') },
        ]}
        onChange={(value) => patch({ panelWidth: Number(value) })}
      />
    </div>
    <div class="setting-row">
      <span><b>{t('settings.timeFormat')}</b></span><SelectMenu
        label={t('settings.timeFormat')}
        value={settings.timeFormat}
        options={[
          { value: 'system', label: t('settings.timeFormatAuto') },
          { value: 'twelveHour', label: t('settings.timeFormat12') },
          { value: 'twentyFourHour', label: t('settings.timeFormat24') },
        ]}
        onChange={(value) => patch({ timeFormat: value as AppSettings['timeFormat'] })}
      />
    </div>
  </div>

  <div class="settings-section">
    <h2>{t('settings.usageDisplay')}</h2>
    <div class="setting-row">
      <span><b>{t('settings.showUsageAs')}</b></span><SelectMenu
        label={t('settings.showUsageAs')}
        value={settings.usageDisplay}
        options={[
          { value: 'left', label: t('settings.usageLeft') },
          { value: 'used', label: t('settings.usageUsed') },
        ]}
        onChange={(value) => patch({ usageDisplay: value as AppSettings['usageDisplay'] })}
      />
    </div>
    <div class="setting-row">
      <span><b>{t('settings.accountDisplay')}</b></span><SelectMenu
        label={t('settings.accountDisplay')}
        value={settings.accountDisplay ?? 'first'}
        options={[
          { value: 'first', label: t('settings.accountDisplayFirst') },
          { value: 'lowestAvailable', label: t('settings.accountDisplayLowest') },
          { value: 'active', label: t('settings.accountDisplayActive') },
        ]}
        onChange={(value) => patch({ accountDisplay: value as AppSettings['accountDisplay'] })}
      />
    </div>
    <div class="setting-row">
      <span><b>{t('settings.resetTimes')}</b></span><SelectMenu
        label={t('settings.resetTimes')}
        value={settings.resetDisplay}
        options={[
          { value: 'countdown', label: t('settings.resetCountdown') },
          { value: 'exact', label: t('settings.resetExact') },
        ]}
        onChange={(value) => patch({ resetDisplay: value as AppSettings['resetDisplay'] })}
      />
    </div>
    <label class="setting-row"
      ><span
        ><b>{t('settings.alwaysShowPacing')}</b><i
          class="setting-info"
          data-tooltip={t('settings.alwaysShowPacingTooltip')}
          aria-label={t('settings.alwaysShowPacingTooltip')}
          ><Icon name="about" size={12} strokeWidth={1.8} /></i
        ></span
      ><input
        type="checkbox"
        checked={settings.alwaysShowPacing}
        onchange={(event) => patch({ alwaysShowPacing: event.currentTarget.checked })}
      /></label
    >
  </div>

  <div class="settings-section">
    <h2>
      {t('settings.notifications')}
      {#if notificationsNeedAttention}<span class="permission-warning" aria-hidden="true"
          ><Icon name="warning" size={12} strokeWidth={2.1} /></span
        >{/if}
    </h2>
    <label class="setting-row"
      ><span
        ><b>{t('settings.almostOut')}</b><i
          class="setting-info"
          data-tooltip={t('settings.almostOutTooltip')}
          aria-label={t('settings.almostOutTooltip')}
          ><Icon name="about" size={12} strokeWidth={1.8} /></i
        ></span
      ><input
        type="checkbox"
        checked={settings.notifications.almostOut}
        onchange={(event) => patchNotification('almostOut', event.currentTarget.checked)}
      /></label
    >
    <label class="setting-row"
      ><span
        ><b>{t('settings.cuttingItClose')}</b><i
          class="setting-info"
          data-tooltip={t('settings.cuttingItCloseTooltip')}
          aria-label={t('settings.cuttingItCloseTooltip')}
          ><Icon name="about" size={12} strokeWidth={1.8} /></i
        ></span
      ><input
        type="checkbox"
        checked={settings.notifications.cuttingItClose}
        onchange={(event) => patchNotification('cuttingItClose', event.currentTarget.checked)}
      /></label
    >
    <label class="setting-row"
      ><span
        ><b>{t('settings.willRunOut')}</b><i
          class="setting-info"
          data-tooltip={t('settings.willRunOutTooltip')}
          aria-label={t('settings.willRunOutTooltip')}
          ><Icon name="about" size={12} strokeWidth={1.8} /></i
        ></span
      ><input
        type="checkbox"
        checked={settings.notifications.willRunOut}
        onchange={(event) => patchNotification('willRunOut', event.currentTarget.checked)}
      /></label
    >
    {#if notificationsNeedAttention}
      <div class="notification-actions">
        <div class="ui-callout ui-callout--warning" role="status">
          <span class="ui-callout__icon" aria-hidden="true"
            ><Icon name="warning" size={14} strokeWidth={2} /></span
          >
          <span class="ui-callout__body"
            ><strong
              >{settingsView.notificationPermission === 'denied'
                ? t('settings.notificationsBlocked')
                : t('settings.permissionRequired')}</strong
            ><small
              >{settingsView.notificationPermission === 'denied'
                ? t('settings.enableNotificationsSystem')
                : t('settings.allowNotificationsAbove')}</small
            ></span
          >
          <span class="ui-callout__actions">
            <button
              type="button"
              onclick={settingsView.notificationPermission === 'denied'
                ? onOpenNotificationSettings
                : onRequestNotifications}
              >{settingsView.notificationPermission === 'denied'
                ? t('settings.openSettings')
                : t('settings.allow')}</button
            >
          </span>
        </div>
      </div>
    {/if}
  </div>

  <div class="settings-section">
    <h2>{t('settings.advanced')}</h2>
    <div class="setting-row">
      <span
        ><b>{t('settings.modelPricing')}</b>{#if pricingStatus}<small
            >{t('settings.modelPricingSummary', { count: pricingStatus.modelCount })}</small
          >{/if}</span
      ><button
        class="secondary-button"
        type="button"
        disabled={refreshingPricing}
        onclick={() => void handleRefreshPricing()}
        >{refreshingPricing
          ? t('settings.modelPricingRefreshing')
          : t('settings.modelPricingRefresh')}</button
      >
    </div>
    {#if pricingMessage}<div class="settings-alert-slot">
        <div class="ui-inline-alert ui-inline-alert--info" role="status">
          <Icon name="about" size={13} strokeWidth={2.1} /><span>{pricingMessage}</span>
        </div>
      </div>{/if}
    {#if pricingError}<div class="settings-alert-slot">
        <div class="ui-inline-alert ui-inline-alert--error" role="alert">
          <Icon name="alert-circle" size={13} strokeWidth={2.1} /><span>{pricingError}</span>
        </div>
      </div>{/if}
    <div class="setting-row">
      <span><b>{t('settings.logLevel')}</b></span><SelectMenu
        label={t('settings.logLevel')}
        value={settings.logLevel}
        options={[
          { value: 'error', label: t('settings.logError') },
          { value: 'warn', label: t('settings.logWarn') },
          { value: 'info', label: t('settings.logInfo') },
          { value: 'debug', label: t('settings.logDebug') },
        ]}
        onChange={(value) => patch({ logLevel: value as AppSettings['logLevel'] })}
      />
    </div>
    <div class="setting-row setting-row--button">
      <button class="secondary-button settings-wide-button" type="button" onclick={copyLogPath}
        >{t('settings.copyLogPath')}</button
      >
    </div>
    <div class="setting-row setting-row--button">
      <button class="secondary-button settings-wide-button" type="button" onclick={revealLogFile}
        >{revealLogLabel}</button
      >
    </div>
    {#if logActionError}<div class="settings-alert-slot">
        <div class="ui-inline-alert ui-inline-alert--error" role="alert">
          <Icon name="alert-circle" size={13} strokeWidth={2.1} /><span>{logActionError}</span>
        </div>
      </div>{/if}
    <div class="setting-row setting-row--button">
      <button
        class="secondary-button settings-wide-button settings-reset-button"
        type="button"
        onclick={onResetAllSettings}>{t('settings.resetAllSettings')}</button
      >
    </div>
  </div>

  <div class="settings-section">
    <h2>{t('settings.updates')}</h2>
    <label class="setting-row"
      ><span><b>{t('settings.autoCheckUpdates')}</b></span><input
        type="checkbox"
        checked={settings.autoCheckUpdates}
        onchange={(event) => patch({ autoCheckUpdates: event.currentTarget.checked })}
      /></label
    >
    <div class="setting-row">
      <span><b>{t('settings.updateSource')}</b></span><SelectMenu
        label={t('settings.updateSource')}
        value={customUpdateSource ? 'custom' : 'default'}
        options={[
          { value: 'default', label: t('settings.updateSourceDefault') },
          { value: 'custom', label: t('settings.updateSourceCustom') },
        ]}
        onChange={selectUpdateSourceMode}
      />
    </div>
    {#if customUpdateSource}
      <div class="setting-row setting-row--stack">
        <div class="update-source-editor">
          <input
            type="url"
            class="update-source-input"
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
            class="secondary-button"
            onclick={saveCustomUpdateEndpoint}
            disabled={updateEndpointDraft.trim() === (settings.updateEndpoint ?? '')}
            >{t('common.save')}</button
          >
        </div>
        <small class:update-source-error={updateEndpointInvalid}
          >{updateEndpointInvalid
            ? t('settings.updateSourceInvalid')
            : t('settings.updateSourceHint')}</small
        >
      </div>
    {/if}
    <div class="setting-row setting-row--button">
      <button
        type="button"
        class="secondary-button settings-wide-button"
        disabled={checkingUpdate}
        onclick={onCheckForUpdates}
        >{checkingUpdate ? t('settings.checking') : t('app.checkForUpdates')}</button
      >
    </div>
    {#if updateError}{@const localizedUpdateError = translateUpdateFailure(updateError)}
      <div class="settings-alert-slot">
        <div class="ui-callout ui-callout--error" role="alert">
          <span class="ui-callout__icon" aria-hidden="true"
            ><Icon name="alert-circle" size={14} strokeWidth={2} /></span
          >
          <span class="ui-callout__body"
            ><b>{localizedUpdateError.message}</b><small>{localizedUpdateError.action}</small></span
          >
        </div>
      </div>{/if}
  </div>

  <button
    class="screen-cross-link"
    type="button"
    aria-label={t('common.customize')}
    onclick={onCustomize}
  >
    <Icon name="sliders" size={17} />
    <span><b>{t('common.customize')}</b><small>{t('settings.customizeSubtitle')}</small></span>
    <Icon name="chevron-right" size={13} strokeWidth={2.2} />
  </button>
</section>

<style>
  :global {
    .settings-top-alert {
      margin-bottom: 10px;
    }

    .settings-section {
      margin-bottom: 14px;
      overflow: visible;
      background: transparent;
    }

    .setting-row {
      display: flex;
      min-height: 40px;
      align-items: center;
      justify-content: space-between;
      gap: 10px;
      padding: 9px 12px;
      border: 0;
      background: var(--card);
      font-size: 13px;
    }

    .settings-section > h2 + .setting-row {
      border-radius: 12px 12px 0 0;
    }

    .settings-section > .setting-row:last-child,
    .settings-section > .settings-alert-slot:last-child {
      border-radius: 0 0 12px 12px;
    }

    .settings-section > h2 + .setting-row:last-child {
      border-radius: 12px;
    }

    .setting-row > span {
      display: flex;
      min-width: 0;
      flex-direction: column;
      gap: 1px;
    }

    .setting-row b {
      font-weight: 400;
    }

    .setting-row .select-menu__trigger {
      font-size: 13px;
    }

    .setting-row small {
      color: var(--secondary);
      font-size: 11px;
      line-height: 15px;
    }

    input[type='checkbox'] {
      width: 28px;
      height: 16px;
      flex: 0 0 auto;
      margin: 0;
      appearance: none;
      border-radius: 9px;
      background: var(--meter-track);
      cursor: pointer;
      transition: background-color 160ms ease;
    }

    input[type='checkbox']::after {
      display: block;
      width: 12px;
      height: 12px;
      margin: 2px;
      border-radius: 50%;
      background: white;
      box-shadow: 0 1px 2px rgba(0, 0, 0, 0.3);
      content: '';
      transition: transform 160ms ease;
    }

    input[type='checkbox']:checked {
      background: var(--meter-fill);
    }

    input[type='checkbox']:checked::after {
      transform: translateX(12px);
    }

    input[type='checkbox']:focus-visible {
      outline: 2px solid var(--meter-fill);
      outline-offset: 2px;
    }

    .settings-reset-button {
      color: var(--error);
    }

    .shortcut-field {
      display: flex;
      align-items: center;
      gap: 3px;
    }

    .shortcut-field button {
      max-width: 115px;
      padding: 4px 7px;
      overflow: hidden;
      border: 1px solid var(--separator);
      border-radius: 6px;
      color: var(--secondary);
      background: var(--tray);
      font-family: ui-monospace, monospace;
      font-size: 12px;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .shortcut-field button.recording {
      border-color: var(--meter-fill);
      color: var(--text);
    }

    .shortcut-field button.shortcut-clear {
      display: grid;
      width: 24px;
      height: 24px;
      padding: 0;
      color: var(--secondary);
      font-family: inherit;
      place-items: center;
    }

    .shortcut-field button.shortcut-clear:hover,
    .shortcut-field button.shortcut-clear:focus-visible {
      outline: none;
      color: var(--text);
      background: var(--button-hover);
    }

    .secondary-button {
      flex: 0 0 auto;
      padding: 4px 8px;
      border: 1px solid var(--separator);
      border-radius: 6px;
      color: var(--text);
      background: var(--tray);
      font-size: 12px;
      font-weight: 500;
    }

    .secondary-button:disabled {
      opacity: 0.55;
    }

    .permission-warning {
      display: inline-flex;
      align-items: center;
      margin-left: 4px;
      color: var(--warning);
      vertical-align: -1.5px;
    }

    .settings-alert-slot {
      padding: 2px 12px 10px;
      background: var(--card);
    }

    .version-row {
      margin: 0;
      padding: 3px 0 8px;
      color: var(--tertiary);
      font-size: 10px;
      text-align: center;
    }

    .setting-row > span:has(.setting-info) {
      align-items: center;
      flex-direction: row;
      gap: 6px;
    }

    .setting-info {
      display: inline-grid;
      flex: 0 0 auto;
      color: var(--secondary);
      font-style: normal;
      place-items: center;
    }

    .setting-row--button {
      display: block;
    }

    .setting-row--stack {
      display: flex;
      flex-direction: column;
      align-items: stretch;
      gap: 6px;
    }

    .update-source-editor {
      display: flex;
      align-items: center;
      gap: 6px;
    }

    .update-source-input {
      min-width: 0;
      flex: 1;
      padding: 4px 8px;
      border: 1px solid var(--separator);
      border-radius: 6px;
      color: var(--text);
      background: var(--tray);
      font-size: 11px;
    }

    .update-source-input:focus-visible {
      border-color: var(--meter-fill);
      outline: none;
    }

    .update-source-error {
      color: var(--error);
    }

    .settings-wide-button {
      width: 100%;
      min-height: 28px;
      font-size: 12px;
    }

    .notification-actions {
      padding: 8px 12px 10px;
      border-top: 1px solid var(--separator);
      border-radius: 0 0 12px 12px;
      background: var(--card);
    }

    :root[data-density='compact'] .setting-row {
      gap: 8px;
      padding-right: 10px;
      padding-left: 10px;
    }

    :root[data-density='compact'] .settings-alert-slot {
      padding: 2px 10px 8px;
    }

    :root[data-density='compact'] .screen-cross-link {
      min-height: 42px;
      margin-top: 8px;
    }
  }
</style>
