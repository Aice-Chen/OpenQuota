<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { deleteProviderApiKey, getProviderApiKeyState, saveProviderApiKey } from './backend';
  import Icon from './Icon.svelte';
  import { t, translateBackendText } from './i18n.svelte';
  import ProviderIcon from './ProviderIcon.svelte';
  import type { ApiKeyStatus, ProviderApiKeyState } from './types';

  interface Props {
    providerId: string;
    providerName: string;
  }

  let { providerId, providerName }: Props = $props();
  let credentialState = $state<ProviderApiKeyState | null>(null);
  let supported = $state<boolean | null>(null);
  let open = $state(false);
  let overrideExternal = $state(false);
  let apiKey = $state('');
  let revealInput = $state(false);
  let saving = $state(false);
  let confirmingRemoval = $state(false);
  let error = $state<string | null>(null);
  let notice = $state<string | null>(null);
  let availabilityError = $state<string | null>(null);
  let editorToggle = $state<HTMLButtonElement>();
  let removeTrigger = $state<HTMLButtonElement>();
  let removeCancelButton = $state<HTMLButtonElement>();
  let mounted = true;
  let requestEpoch = 0;
  let loadedProviderId: string | null = null;
  const status = $derived<ApiKeyStatus>(credentialState?.status ?? 'notSet');
  const editable = $derived(status === 'notSet' || overrideExternal);
  const canClear = $derived(status === 'saved' || status === 'overrideActive');
  const sourceLabel = $derived(
    status === 'fromEnvironment'
      ? t('apiKey.fromEnvironment')
      : status === 'fromConfig'
        ? t('apiKey.fromConfig')
        : status === 'saved'
          ? t('apiKey.savedSecurely')
          : status === 'overrideActive'
            ? t('apiKey.customKey')
            : '',
  );

  function errorMessage(cause: unknown, fallback: string) {
    if (typeof cause === 'string') return translateBackendText(cause);
    if (cause instanceof Error && cause.message) return translateBackendText(cause.message);
    return fallback;
  }

  function displayValue(node: HTMLInputElement, value: string) {
    node.value = value;
    return {
      update(next: string) {
        node.value = next;
      },
    };
  }

  function resetEditor() {
    overrideExternal = false;
    apiKey = '';
    revealInput = false;
    confirmingRemoval = false;
    error = null;
    notice = null;
  }

  function toggleOpen() {
    open = !open;
    if (open) resetEditor();
  }

  async function save() {
    const value = apiKey.trim();
    if (!value || saving) return;
    const targetProviderId = providerId;
    const epoch = ++requestEpoch;
    saving = true;
    error = null;
    notice = null;
    try {
      const outcome = await saveProviderApiKey(targetProviderId, value);
      if (!mounted || epoch !== requestEpoch || providerId !== targetProviderId) return;
      credentialState = { providerId: outcome.providerId, status: outcome.status };
      availabilityError = null;
      resetEditor();
      notice = outcome.warning ?? null;
      await tick();
      if (mounted && providerId === targetProviderId) editorToggle?.focus();
    } catch (cause) {
      if (!mounted || epoch !== requestEpoch || providerId !== targetProviderId) return;
      error = errorMessage(cause, t('apiKey.saveFailed'));
    } finally {
      if (mounted && epoch === requestEpoch && providerId === targetProviderId) {
        saving = false;
      }
    }
  }

  async function remove() {
    if (saving) return;
    const targetProviderId = providerId;
    const epoch = ++requestEpoch;
    saving = true;
    error = null;
    notice = null;
    try {
      const outcome = await deleteProviderApiKey(targetProviderId);
      if (!mounted || epoch !== requestEpoch || providerId !== targetProviderId) return;
      credentialState = { providerId: outcome.providerId, status: outcome.status };
      availabilityError = null;
      resetEditor();
      notice = outcome.warning ?? null;
      await tick();
      if (mounted && providerId === targetProviderId) editorToggle?.focus();
    } catch (cause) {
      if (!mounted || epoch !== requestEpoch || providerId !== targetProviderId) return;
      error = errorMessage(cause, t('apiKey.removeFailed'));
    } finally {
      if (mounted && epoch === requestEpoch && providerId === targetProviderId) {
        saving = false;
      }
    }
  }

  async function requestRemoval() {
    if (saving || confirmingRemoval) return;
    confirmingRemoval = true;
    error = null;
    await tick();
    removeCancelButton?.focus();
  }

  async function cancelRemoval() {
    if (saving) return;
    confirmingRemoval = false;
    await tick();
    removeTrigger?.focus();
  }

  function handleRemovalKeydown(event: KeyboardEvent) {
    if (event.key !== 'Escape' || saving) return;
    event.preventDefault();
    event.stopPropagation();
    void cancelRemoval();
  }

  function loadState(targetProviderId: string, epoch: number) {
    credentialState = null;
    supported = null;
    availabilityError = null;
    void getProviderApiKeyState(targetProviderId)
      .then((next) => {
        if (!mounted || epoch !== requestEpoch || providerId !== targetProviderId) return;
        supported = next !== null;
        credentialState = next;
      })
      .catch((cause) => {
        if (!mounted || epoch !== requestEpoch || providerId !== targetProviderId) return;
        supported = true;
        availabilityError = errorMessage(cause, t('apiKey.storeUnavailable'));
      });
  }

  $effect(() => {
    const targetProviderId = providerId;
    if (loadedProviderId === targetProviderId) return;
    loadedProviderId = targetProviderId;
    const epoch = ++requestEpoch;
    saving = false;
    open = false;
    resetEditor();
    loadState(targetProviderId, epoch);
  });

  onMount(() => {
    return () => {
      mounted = false;
      requestEpoch += 1;
    };
  });
</script>

{#if supported}
  <section class="api-key-section" aria-label={t('apiKey.sectionAria', { name: providerName })}>
    <h2>{t('apiKey.heading')}</h2>
    <div class="api-key-card">
      <div class="api-key-summary">
        <ProviderIcon {providerId} size={18} />
        <span class="api-key-provider">{providerName}</span>
        <i class:missing={status === 'notSet'} aria-hidden="true"></i>
        <button bind:this={editorToggle} type="button" onclick={toggleOpen}
          >{open
            ? t('common.done')
            : status === 'notSet'
              ? t('common.add')
              : t('common.edit')}</button
        >
      </div>
      {#if availabilityError}
        <div class="ui-inline-alert ui-inline-alert--error availability-error" role="alert">
          <Icon name="alert-circle" size={13} strokeWidth={2.1} /><span>{availabilityError}</span>
        </div>
      {/if}
      {#if open}
        <div class="api-key-editor">
          {#key `${status}:${editable}`}
            {#if editable}
              <div class="api-key-input">
                <input
                  type={revealInput ? 'text' : 'password'}
                  bind:value={apiKey}
                  autocomplete="off"
                  spellcheck="false"
                  placeholder={t('apiKey.placeholder')}
                  aria-label={t('apiKey.inputAria', { name: providerName })}
                  disabled={saving}
                />
                <button
                  class="field-icon"
                  type="button"
                  aria-label={revealInput ? t('apiKey.hide') : t('apiKey.show')}
                  onclick={() => (revealInput = !revealInput)}
                >
                  <Icon name={revealInput ? 'eye-off' : 'eye'} size={15} />
                </button>
              </div>
              <div class="api-key-actions">
                <button
                  class="primary"
                  type="button"
                  disabled={!apiKey.trim() || saving}
                  onclick={save}>{saving ? t('common.saving') : t('common.save')}</button
                >
                {#if overrideExternal}
                  <button type="button" disabled={saving} onclick={resetEditor}
                    >{t('common.cancel')}</button
                  >
                {/if}
              </div>
            {:else}
              <div class="api-key-input api-key-readonly">
                {#if canClear}
                  <button
                    bind:this={removeTrigger}
                    class="field-icon clear-icon"
                    type="button"
                    disabled={saving || confirmingRemoval}
                    aria-controls={`remove-api-key-${providerId}`}
                    aria-expanded={confirmingRemoval}
                    aria-label={t('apiKey.removeAria')}
                    title={t('apiKey.removeAria')}
                    onclick={() => void requestRemoval()}
                  >
                    <Icon name="clear-filled" size={16} strokeWidth={1.8} />
                  </button>
                {/if}
                <input
                  class="api-key-source-field"
                  type="text"
                  use:displayValue={sourceLabel}
                  aria-label={t('apiKey.sourceAria', { name: providerName })}
                  disabled
                />
              </div>
              {#if confirmingRemoval}
                <div
                  id={`remove-api-key-${providerId}`}
                  class="api-key-remove-confirm"
                  role="group"
                  aria-labelledby={`remove-api-key-title-${providerId}`}
                  aria-describedby={`remove-api-key-message-${providerId}`}
                >
                  <strong id={`remove-api-key-title-${providerId}`}
                    >{t('apiKey.removeTitle')}</strong
                  >
                  <span id={`remove-api-key-message-${providerId}`}
                    >{t('apiKey.removeMessage')}</span
                  >
                  <div class="api-key-remove-actions">
                    <button
                      bind:this={removeCancelButton}
                      type="button"
                      disabled={saving}
                      onkeydown={handleRemovalKeydown}
                      onclick={() => void cancelRemoval()}>{t('common.cancel')}</button
                    >
                    <button
                      class="destructive"
                      type="button"
                      disabled={saving}
                      onkeydown={handleRemovalKeydown}
                      onclick={() => void remove()}
                      >{saving ? t('apiKey.removing') : t('apiKey.removeButton')}</button
                    >
                  </div>
                </div>
              {/if}
              {#if status === 'fromEnvironment' || status === 'fromConfig'}
                <label class="api-key-override">
                  <input type="checkbox" bind:checked={overrideExternal} disabled={saving} />
                  {t('apiKey.overrideLabel')}
                </label>
              {/if}
            {/if}
          {/key}
          {#if error}<div class="ui-inline-alert ui-inline-alert--error" role="alert">
              <Icon name="alert-circle" size={13} strokeWidth={2.1} /><span>{error}</span>
            </div>{/if}
          {#if notice}<div class="ui-inline-alert ui-inline-alert--info" role="status">
              <Icon name="about" size={13} strokeWidth={2.1} /><span>{notice}</span>
            </div>{/if}
        </div>
      {/if}
    </div>
  </section>
{/if}

<style>
  .api-key-section {
    margin-bottom: 14px;
  }

  .api-key-section h2 {
    margin: 0 8px 5px;
    color: var(--secondary);
    font-size: 11px;
    font-weight: 600;
  }

  .api-key-card {
    overflow: hidden;
    border-radius: 12px;
    background: var(--card);
  }

  .api-key-summary {
    display: flex;
    min-height: 42px;
    align-items: center;
    gap: 10px;
    padding: 8px 12px;
  }

  .api-key-provider {
    min-width: 0;
    flex: 1;
    font-size: 13px;
    font-weight: 600;
  }

  .api-key-summary i {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: #34c759;
  }

  .api-key-summary i.missing {
    background: var(--meter-critical);
  }

  button {
    padding: 4px 8px;
    border: 0;
    border-radius: 6px;
    color: var(--text);
    background: var(--button-hover);
    font-size: 10px;
  }

  .api-key-editor {
    display: grid;
    gap: 9px;
    padding: 11px 12px 12px;
    border-top: 1px solid var(--separator);
    background: color-mix(in srgb, var(--card) 75%, var(--tray));
  }

  .api-key-input {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .api-key-input input {
    min-width: 0;
    height: 28px;
    flex: 1;
    padding: 4px 8px;
    border: 1px solid var(--separator);
    border-radius: 7px;
    color: var(--text);
    background: var(--tray);
    font: inherit;
    font-size: 11px;
    outline: none;
  }

  .api-key-source-field:disabled {
    opacity: 1;
    color: var(--secondary);
    -webkit-text-fill-color: var(--secondary);
  }

  .api-key-input input:focus {
    border-color: var(--meter-fill);
    box-shadow: 0 0 0 2px color-mix(in srgb, var(--meter-fill) 20%, transparent);
  }

  .api-key-input .field-icon {
    display: grid;
    width: 26px;
    height: 26px;
    padding: 0;
    color: var(--secondary);
    background: transparent;
    place-items: center;
  }

  .api-key-input .field-icon:hover:not(:disabled) {
    background: var(--button-hover);
  }

  .api-key-actions {
    display: flex;
    justify-self: start;
    align-items: center;
    gap: 7px;
  }

  .api-key-actions button {
    min-height: 26px;
    padding: 5px 10px;
  }

  .api-key-readonly {
    gap: 4px;
  }

  .api-key-actions .primary {
    min-width: 56px;
    padding-inline: 12px;
    color: white;
    background: var(--meter-fill);
    font-weight: 600;
  }

  .api-key-readonly .clear-icon {
    width: 18px;
    height: 18px;
    flex: 0 0 18px;
    padding: 0;
  }

  .api-key-override {
    display: flex;
    align-items: center;
    gap: 7px;
    color: var(--secondary);
    font-size: 10px;
  }

  .api-key-remove-confirm {
    display: grid;
    gap: 6px;
    padding: 9px;
    border-radius: 8px;
    background: color-mix(in srgb, var(--meter-critical) 8%, transparent);
    font-size: 10px;
  }

  .api-key-remove-confirm > span {
    color: var(--secondary);
    line-height: 14px;
  }

  .api-key-remove-actions {
    display: flex;
    gap: 7px;
  }

  .api-key-remove-actions button {
    min-height: 26px;
    padding: 5px 10px;
  }

  .api-key-remove-actions .destructive {
    color: var(--tray);
    background: var(--error);
    font-weight: 600;
  }

  .availability-error {
    margin: 0 12px 11px;
  }
</style>
