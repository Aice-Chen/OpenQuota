<script lang="ts">
  import { tick } from 'svelte';
  import { addProviderAccount, pickAccountFolder, removeProviderAccount } from './backend';
  import Icon from './Icon.svelte';
  import { t, translateBackendText } from './i18n.svelte';
  import type { ProviderCatalogIndex } from './metrics';
  import {
    buildFamilyAccountCapsules,
    familyAccountLayouts,
    moveFamilyAccount,
  } from './multiAccount';
  import ProviderIcon from './ProviderIcon.svelte';
  import { accountCustomName } from './providerNames';
  import type { AppSettings, BootstrapState, UsageViewState } from './types';

  interface Props {
    providerId: string;
    providerName: string;
    canAddAccount: boolean;
    canRemoveAccount: boolean;
    settings?: AppSettings;
    viewState?: UsageViewState;
    catalog?: ProviderCatalogIndex;
    onSettingsChange?: (settings: AppSettings) => void;
    onRenameAccount?: (accountId: string) => void;
    onAccountAdded?: (bootstrap: BootstrapState) => void;
    onAccountRemoved?: (bootstrap: BootstrapState, removedId: string) => void;
  }

  let {
    providerId,
    providerName,
    canAddAccount,
    canRemoveAccount,
    settings,
    viewState,
    catalog,
    onSettingsChange,
    onRenameAccount,
    onAccountAdded,
    onAccountRemoved,
  }: Props = $props();

  let open = $state(false);
  let label = $state('');
  let credential = $state('');
  let revealCredential = $state(false);
  let pendingAction = $state<'import' | 'browse' | 'paste' | 'remove' | null>(null);
  let confirmingRemovalId = $state<string | null>(null);
  let error = $state<string | null>(null);
  let editorToggle = $state<HTMLButtonElement>();
  let removeTrigger = $state<HTMLButtonElement>();
  let removeCancelButton = $state<HTMLButtonElement>();
  const supportsFolderImport = $derived(Boolean(catalog?.supportsFolderImport(providerId)));
  const isPathCredential = $derived(
    supportsFolderImport && /^(?:[a-zA-Z]:[\\/]|\\\\|\/|~[\\/]|\.[\\/])/.test(credential.trim()),
  );

  const familyAccounts = $derived.by(() => {
    if (!settings || !catalog) return [];
    const familyLayout = settings.providers.find((item) => item.id === providerId);
    if (!familyLayout) return [];
    const accounts = familyAccountLayouts(settings, catalog, providerId);
    if (accounts.length === 0) return [];
    const emptyUsage: UsageViewState = viewState ?? { providers: {} };
    if (accounts.length === 1) {
      const primary = accounts[0];
      const primaryView = emptyUsage.providers[primary.id];
      const hasRecognizedAccount =
        primary.detected ||
        Boolean(primaryView?.snapshot) ||
        Boolean(settings.accountNames?.[primary.id]?.trim());
      if (!hasRecognizedAccount) return [];
    }
    return buildFamilyAccountCapsules(
      accounts,
      familyLayout,
      providerName,
      settings,
      emptyUsage,
      catalog,
    ).map((capsule) => {
      const hasRemark = Boolean(accountCustomName(settings, capsule.id));
      const fullEmail = emptyUsage.providers[capsule.id]?.accountEmail?.trim();
      return {
        ...capsule,
        label: hasRemark ? capsule.label : fullEmail || capsule.label,
      };
    });
  });

  function isRosterAccountRemovable(accountId: string): boolean {
    if (catalog?.isRemovable(accountId)) return true;
    if (accountId !== providerId) return false;
    if (familyAccounts.some((item) => item.id !== providerId && catalog?.isRemovable(item.id))) {
      return true;
    }
    return familyAccounts.length === 1;
  }

  function errorMessage(cause: unknown, fallback: string) {
    if (typeof cause === 'string') return translateBackendText(cause);
    if (cause instanceof Error && cause.message) return translateBackendText(cause.message);
    return fallback;
  }

  function resetAddEditor() {
    label = '';
    credential = '';
    revealCredential = false;
    error = null;
  }

  function toggleOpen() {
    open = !open;
    if (open) resetAddEditor();
  }

  function moveAccount(accountId: string, direction: -1 | 1) {
    if (!settings || !onSettingsChange) return;
    const next = moveFamilyAccount(settings, providerId, accountId, direction);
    if (next !== settings) onSettingsChange(next);
  }

  async function importCurrentAccount() {
    if (pendingAction) return;
    pendingAction = 'import';
    error = null;
    try {
      const bootstrap = await addProviderAccount(providerId, label.trim() || null, null);
      resetAddEditor();
      open = false;
      onAccountAdded?.(bootstrap);
      await tick();
      editorToggle?.focus();
    } catch (cause) {
      error = errorMessage(cause, t('accounts.addFailed'));
    } finally {
      pendingAction = null;
    }
  }

  async function browseFolder() {
    if (pendingAction) return;
    pendingAction = 'browse';
    error = null;
    try {
      const selected = await pickAccountFolder();
      if (selected) {
        credential = selected;
        revealCredential = true;
      }
    } catch (cause) {
      error = errorMessage(cause, t('accounts.addFailed'));
    } finally {
      pendingAction = null;
    }
  }

  async function addPastedAccount() {
    const trimmedCredential = credential.trim();
    if (!trimmedCredential || pendingAction) return;
    pendingAction = 'paste';
    error = null;
    try {
      const bootstrap = await addProviderAccount(
        providerId,
        label.trim() || null,
        trimmedCredential,
      );
      resetAddEditor();
      open = false;
      onAccountAdded?.(bootstrap);
      await tick();
      editorToggle?.focus();
    } catch (cause) {
      error = errorMessage(cause, t('accounts.addFailed'));
    } finally {
      pendingAction = null;
    }
  }

  async function requestRemoval(targetId: string) {
    if (pendingAction || confirmingRemovalId === targetId) return;
    confirmingRemovalId = targetId;
    error = null;
    await tick();
    removeCancelButton?.focus();
  }

  async function cancelRemoval() {
    if (pendingAction) return;
    confirmingRemovalId = null;
    await tick();
    removeTrigger?.focus();
  }

  function handleRemovalKeydown(event: KeyboardEvent) {
    if (event.key !== 'Escape' || pendingAction) return;
    event.preventDefault();
    event.stopPropagation();
    void cancelRemoval();
  }

  async function confirmRemove(targetId: string) {
    if (pendingAction) return;
    pendingAction = 'remove';
    error = null;
    try {
      const bootstrap = await removeProviderAccount(targetId);
      confirmingRemovalId = null;
      onAccountRemoved?.(bootstrap, targetId);
    } catch (cause) {
      error = errorMessage(cause, t('accounts.removeFailed'));
    } finally {
      pendingAction = null;
    }
  }
</script>

{#if canAddAccount}
  <section class="accounts-section" aria-label={t('accounts.sectionAria', { name: providerName })}>
    <h2>{t('accounts.heading')}</h2>
    <div class="accounts-card">
      {#if familyAccounts.length >= 1}
        <div class="accounts-roster" role="list">
          {#each familyAccounts as account, index (account.id)}
            <div class="accounts-roster-item" role="listitem">
              <div class="accounts-roster-row">
                <span class="accounts-roster-identity">
                  <span class="accounts-roster-name">{account.label}</span>
                  {#if account.activeAccount}
                    <i class="accounts-active-dot" title={t('accounts.activeBadge')}></i>
                  {/if}
                </span>
                <span
                  class="accounts-roster-pct"
                  class:exhausted={account.remainingPercent !== null &&
                    account.remainingPercent <= 0}
                >
                  {account.remainingPercent !== null ? `${account.remainingPercent}%` : ''}
                </span>
                <div class="accounts-roster-actions">
                  <button
                    class="icon-action"
                    type="button"
                    disabled={index === 0 || pendingAction !== null}
                    aria-label={t('accounts.moveUp', { name: account.label })}
                    onclick={() => moveAccount(account.id, -1)}
                  >
                    <Icon name="chevron-up" size={12} strokeWidth={2.2} />
                  </button>
                  <button
                    class="icon-action"
                    type="button"
                    disabled={index === familyAccounts.length - 1 || pendingAction !== null}
                    aria-label={t('accounts.moveDown', { name: account.label })}
                    onclick={() => moveAccount(account.id, 1)}
                  >
                    <Icon name="chevron-down" size={12} strokeWidth={2.2} />
                  </button>
                  {#if onRenameAccount}
                    <button
                      class="icon-action"
                      type="button"
                      disabled={pendingAction !== null}
                      aria-label={t('rename.nameFor', { name: account.label })}
                      onclick={() => onRenameAccount(account.id)}
                    >
                      <Icon name="edit" size={12} strokeWidth={2} />
                    </button>
                  {:else}
                    <span class="accounts-action-spacer" aria-hidden="true"></span>
                  {/if}
                  {#if isRosterAccountRemovable(account.id)}
                    <button
                      class="danger-trigger compact"
                      type="button"
                      disabled={pendingAction !== null || confirmingRemovalId === account.id}
                      aria-label={t('accounts.removeConfirmTitle', { name: account.label })}
                      onclick={() => void requestRemoval(account.id)}
                    >
                      <Icon name="close" size={11} strokeWidth={2.2} />
                    </button>
                  {:else}
                    <span class="accounts-action-spacer" aria-hidden="true"></span>
                  {/if}
                </div>
              </div>
              {#if confirmingRemovalId === account.id}
                <div
                  class="accounts-remove-confirm"
                  role="group"
                  aria-labelledby={`remove-account-title-${account.id}`}
                  aria-describedby={`remove-account-message-${account.id}`}
                >
                  <strong id={`remove-account-title-${account.id}`}
                    >{t('accounts.removeConfirmTitle', { name: account.label })}</strong
                  >
                  <span id={`remove-account-message-${account.id}`}
                    >{t('accounts.removeConfirmMessage')}</span
                  >
                  <div class="accounts-remove-actions">
                    <button
                      bind:this={removeCancelButton}
                      type="button"
                      disabled={pendingAction !== null}
                      onkeydown={handleRemovalKeydown}
                      onclick={() => void cancelRemoval()}>{t('common.cancel')}</button
                    >
                    <button
                      class="destructive"
                      type="button"
                      disabled={pendingAction !== null}
                      onkeydown={handleRemovalKeydown}
                      onclick={() => void confirmRemove(account.id)}
                      >{pendingAction === 'remove'
                        ? t('accounts.removing')
                        : t('accounts.removeButton')}</button
                    >
                  </div>
                  {#if error}<div class="ui-inline-alert ui-inline-alert--error" role="alert">
                      <Icon name="alert-circle" size={13} strokeWidth={2.1} /><span>{error}</span>
                    </div>{/if}
                </div>
              {/if}
            </div>
          {/each}
        </div>
      {/if}
      <div class="accounts-summary" class:with-divider={familyAccounts.length >= 1}>
        <ProviderIcon {providerId} size={18} />
        <div class="accounts-summary-text">
          <span class="accounts-title">{t('accounts.addTitle')}</span>
          <small>{t('accounts.addSubtitle')}</small>
        </div>
        <button bind:this={editorToggle} type="button" onclick={toggleOpen}
          >{open ? t('common.done') : t('common.add')}</button
        >
      </div>
      {#if open}
        <div class="accounts-editor">
          <label class="accounts-field">
            <span>{t('accounts.labelLabel')}</span>
            <input
              type="text"
              maxlength="48"
              bind:value={label}
              autocomplete="off"
              placeholder={t('accounts.labelPlaceholder')}
              disabled={pendingAction !== null}
            />
          </label>
          <div class="accounts-actions">
            <button
              class="primary"
              type="button"
              disabled={pendingAction !== null}
              onclick={() => void importCurrentAccount()}
              >{pendingAction === 'import'
                ? t('accounts.importing')
                : t('accounts.importCurrent')}</button
            >
          </div>
          <div class="accounts-divider">
            <span
              >{supportsFolderImport
                ? t('accounts.orImportFolderOrToken')
                : t('accounts.orPasteToken')}</span
            >
          </div>
          {#if supportsFolderImport}
            <div class="accounts-actions">
              <button
                class="folder-browse"
                type="button"
                disabled={pendingAction !== null}
                onclick={() => void browseFolder()}
              >
                <Icon name="folder" size={13} strokeWidth={1.9} />
                <span
                  >{pendingAction === 'browse'
                    ? t('accounts.browsingFolder')
                    : t('accounts.browseCageFolder')}</span
                >
              </button>
            </div>
          {/if}
          <div class="accounts-credential-input">
            <input
              type={revealCredential || isPathCredential ? 'text' : 'password'}
              bind:value={credential}
              autocomplete="off"
              spellcheck="false"
              placeholder={t('accounts.credentialPlaceholder')}
              aria-label={t('accounts.credentialAria', { name: providerName })}
              disabled={pendingAction !== null}
            />
            {#if !isPathCredential}
              <button
                class="field-icon"
                type="button"
                aria-label={revealCredential
                  ? t('accounts.hideCredential')
                  : t('accounts.showCredential')}
                onclick={() => (revealCredential = !revealCredential)}
              >
                <Icon name={revealCredential ? 'eye-off' : 'eye'} size={15} />
              </button>
            {/if}
          </div>
          <div class="accounts-actions">
            <button
              type="button"
              disabled={!credential.trim() || pendingAction !== null}
              onclick={() => void addPastedAccount()}
              >{pendingAction === 'paste'
                ? t('accounts.adding')
                : t('accounts.addWithCredential')}</button
            >
          </div>
          {#if error}<div class="ui-inline-alert ui-inline-alert--error" role="alert">
              <Icon name="alert-circle" size={13} strokeWidth={2.1} /><span>{error}</span>
            </div>{/if}
        </div>
      {/if}
    </div>
  </section>
{/if}

{#if canRemoveAccount}
  <section class="accounts-section" aria-label={t('accounts.sectionAria', { name: providerName })}>
    <h2>{t('accounts.removeHeading')}</h2>
    <div class="accounts-card">
      <div class="accounts-summary">
        <ProviderIcon {providerId} size={18} />
        <span class="accounts-title">{providerName}</span>
        <button
          bind:this={removeTrigger}
          class="danger-trigger"
          type="button"
          disabled={pendingAction !== null || confirmingRemovalId === providerId}
          aria-expanded={confirmingRemovalId === providerId}
          onclick={() => void requestRemoval(providerId)}>{t('accounts.removeButton')}</button
        >
      </div>
      {#if confirmingRemovalId === providerId}
        <div
          class="accounts-remove-confirm"
          role="group"
          aria-labelledby={`remove-account-title-${providerId}`}
          aria-describedby={`remove-account-message-${providerId}`}
        >
          <strong id={`remove-account-title-${providerId}`}
            >{t('accounts.removeConfirmTitle', { name: providerName })}</strong
          >
          <span id={`remove-account-message-${providerId}`}
            >{t('accounts.removeConfirmMessage')}</span
          >
          <div class="accounts-remove-actions">
            <button
              bind:this={removeCancelButton}
              type="button"
              disabled={pendingAction !== null}
              onkeydown={handleRemovalKeydown}
              onclick={() => void cancelRemoval()}>{t('common.cancel')}</button
            >
            <button
              class="destructive"
              type="button"
              disabled={pendingAction !== null}
              onkeydown={handleRemovalKeydown}
              onclick={() => void confirmRemove(providerId)}
              >{pendingAction === 'remove'
                ? t('accounts.removing')
                : t('accounts.removeButton')}</button
            >
          </div>
          {#if error}<div class="ui-inline-alert ui-inline-alert--error" role="alert">
              <Icon name="alert-circle" size={13} strokeWidth={2.1} /><span>{error}</span>
            </div>{/if}
        </div>
      {/if}
    </div>
  </section>
{/if}

<style>
  .accounts-section {
    margin-bottom: 14px;
  }

  .accounts-section h2 {
    margin: 0 8px 5px;
    color: var(--secondary);
    font-size: 11px;
    font-weight: 600;
  }

  .accounts-card {
    overflow: hidden;
    border-radius: 12px;
    background: var(--card);
  }

  .accounts-roster-item + .accounts-roster-item {
    border-top: 1px solid var(--separator);
  }

  .accounts-roster-row {
    display: grid;
    min-height: 38px;
    grid-template-columns: minmax(0, 1fr) 38px 94px;
    align-items: center;
    column-gap: 8px;
    padding: 6px 10px 6px 12px;
  }

  .accounts-roster-identity {
    display: flex;
    min-width: 0;
    align-items: center;
    gap: 6px;
  }

  .accounts-active-dot {
    display: block;
    width: 6px;
    height: 6px;
    flex: 0 0 6px;
    border-radius: 50%;
    background: var(--meter-fill);
  }

  .accounts-roster-name {
    min-width: 0;
    flex: 0 1 auto;
    overflow: hidden;
    font-size: 12px;
    font-weight: 500;
    line-height: 16px;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .accounts-roster-pct {
    color: var(--secondary);
    font-size: 11px;
    line-height: 16px;
    text-align: right;
    font-variant-numeric: tabular-nums;
  }

  .accounts-roster-pct.exhausted {
    color: var(--error);
  }

  .accounts-roster-actions {
    display: grid;
    grid-template-columns: repeat(4, 22px);
    align-items: center;
    gap: 2px;
  }

  .accounts-action-spacer {
    width: 22px;
    height: 22px;
  }

  .accounts-summary {
    display: flex;
    min-height: 44px;
    align-items: center;
    gap: 10px;
    padding: 8px 12px;
  }

  .accounts-summary.with-divider {
    border-top: 1px solid var(--separator);
  }

  .accounts-summary-text {
    display: flex;
    min-width: 0;
    flex: 1;
    flex-direction: column;
    gap: 1px;
  }

  .accounts-title {
    min-width: 0;
    flex: 1;
    overflow: hidden;
    font-size: 12px;
    font-weight: 600;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .accounts-summary-text small {
    color: var(--secondary);
    font-size: 10px;
    line-height: 13px;
  }

  button {
    padding: 4px 8px;
    border: 0;
    border-radius: 6px;
    color: var(--text);
    background: var(--button-hover);
    font-size: 10px;
  }

  button.icon-action {
    display: grid;
    width: 22px;
    height: 22px;
    padding: 0;
    color: var(--secondary);
    background: transparent;
    place-items: center;
  }

  button.icon-action:hover:not(:disabled) {
    color: var(--text);
    background: var(--button-hover);
  }

  button.icon-action:disabled {
    opacity: 0.35;
  }

  button.danger-trigger {
    color: var(--error);
    background: color-mix(in srgb, var(--error) 10%, transparent);
    font-weight: 600;
  }

  button.danger-trigger.compact {
    display: grid;
    width: 22px;
    height: 22px;
    padding: 0;
    place-items: center;
  }

  .accounts-editor {
    display: grid;
    gap: 9px;
    padding: 11px 12px 12px;
    border-top: 1px solid var(--separator);
    background: color-mix(in srgb, var(--card) 75%, var(--tray));
  }

  .accounts-field {
    display: grid;
    gap: 4px;
  }

  .accounts-field > span {
    color: var(--secondary);
    font-size: 10px;
  }

  .accounts-field input,
  .accounts-credential-input input {
    min-width: 0;
    height: 28px;
    box-sizing: border-box;
    padding: 4px 8px;
    border: 1px solid var(--separator);
    border-radius: 7px;
    color: var(--text);
    background: var(--tray);
    font: inherit;
    font-size: 11px;
    outline: none;
  }

  .accounts-field input:focus,
  .accounts-credential-input input:focus {
    border-color: var(--meter-fill);
    box-shadow: 0 0 0 2px color-mix(in srgb, var(--meter-fill) 20%, transparent);
  }

  .accounts-divider {
    color: var(--secondary);
    font-size: 10px;
  }

  .accounts-credential-input {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .accounts-credential-input input {
    flex: 1;
  }

  .accounts-credential-input .field-icon {
    display: grid;
    width: 26px;
    height: 26px;
    padding: 0;
    color: var(--secondary);
    background: transparent;
    place-items: center;
  }

  .accounts-credential-input .field-icon:hover:not(:disabled) {
    background: var(--button-hover);
  }

  .accounts-actions {
    display: flex;
    justify-self: start;
    align-items: center;
    gap: 7px;
  }

  .accounts-actions button {
    min-height: 26px;
    padding: 5px 10px;
  }

  .accounts-actions .primary {
    color: white;
    background: var(--meter-fill);
    font-weight: 600;
  }

  .accounts-actions .folder-browse {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font-weight: 500;
  }

  .accounts-remove-confirm {
    display: grid;
    gap: 6px;
    padding: 10px 12px 12px;
    border-top: 1px solid var(--separator);
    background: color-mix(in srgb, var(--meter-critical) 8%, transparent);
    font-size: 10px;
  }

  .accounts-remove-confirm > span {
    color: var(--secondary);
    line-height: 14px;
  }

  .accounts-remove-actions {
    display: flex;
    gap: 7px;
  }

  .accounts-remove-actions button {
    min-height: 26px;
    padding: 5px 10px;
  }

  .accounts-remove-actions .destructive {
    color: var(--tray);
    background: var(--error);
    font-weight: 600;
  }
</style>
