<script lang="ts">
  import { flip } from 'svelte/animate';
  import type { AppSettings, ProviderLayout } from './types';
  import type { ProviderCatalogIndex } from './metrics';
  import Icon from './Icon.svelte';
  import { t } from './i18n.svelte';
  import ProviderIcon from './ProviderIcon.svelte';
  import { reorderFlip } from './motion';
  import {
    familyAccountLayouts,
    familyPrimaryProviders,
    providerFamily,
    reorderProviderFamilies,
    withFamilyEnabled,
  } from './multiAccount';
  import { pointerReorder } from './pointerReorder';

  interface Props {
    settings: AppSettings;
    catalog: ProviderCatalogIndex;
    onOpen: (providerId: string) => void;
    onChange: (settings: AppSettings) => void;
    onReorderStart: () => void;
    onReorderEnd: (moved: boolean, cancelled?: boolean) => void;
    onSettings: () => void;
    reducedMotion: boolean;
  }
  let {
    settings,
    catalog,
    onOpen,
    onChange,
    onReorderStart,
    onReorderEnd,
    onSettings,
    reducedMotion,
  }: Props = $props();
  const providerDisplayName = (id: string) => catalog.displayName(id, settings.providerNames);
  function toggleProvider(provider: ProviderLayout, enabled: boolean) {
    onChange(withFamilyEnabled(settings, providerFamily(provider.id), enabled));
  }
  function reorder(draggedId: string, targetId: string) {
    const next = reorderProviderFamilies(settings, catalog, draggedId, targetId);
    if (next) onChange(next);
  }
</script>

<section class="screen customize-screen" aria-label={t('common.customize')}>
  <div class="customize-list" role="list">
    {#each familyPrimaryProviders(settings, catalog, false) as provider (provider.id)}
      {@const accountCount = familyAccountLayouts(settings, catalog, provider.id).length}
      <div
        role="listitem"
        class:inactive={!provider.enabled}
        class="provider-list-row"
        data-reorder-group={provider.enabled ? 'customize-providers' : undefined}
        data-reorder-id={provider.enabled ? provider.id : undefined}
        use:pointerReorder={{
          id: provider.id,
          group: 'customize-providers',
          label: providerDisplayName(provider.id),
          disabled: !provider.enabled,
          gripOnly: true,
          touchGripOnly: true,
          onReorder: (targetId) => reorder(provider.id, targetId),
          onStart: onReorderStart,
          onEnd: onReorderEnd,
        }}
        animate:flip={reorderFlip(reducedMotion)}
      >
        <span
          class="reorder-grip"
          data-reorder-handle
          data-reorder-touch-handle
          role="button"
          tabindex={provider.enabled ? 0 : undefined}
          aria-label={t('dashboard.moveItem', { name: providerDisplayName(provider.id) })}
          aria-describedby="reorder-instructions"
          aria-keyshortcuts="Alt+ArrowUp Alt+ArrowDown"
          ><Icon name="grip-lines" size={16} strokeWidth={2} /></span
        >
        <button class="provider-list-main" type="button" onclick={() => onOpen(provider.id)}
          ><ProviderIcon providerId={provider.id} /><span
            ><b>{providerDisplayName(provider.id)}</b><small
              >{accountCount > 1
                ? t('customize.accountsAndMetricsCount', {
                    accounts: accountCount,
                    count: provider.metrics.length,
                  })
                : t('customize.metricsCount', { count: provider.metrics.length })}</small
            ></span
          ></button
        >
        <label class="switch"
          ><input
            aria-label={t('customize.enableProvider', { id: provider.id })}
            type="checkbox"
            checked={provider.enabled}
            onchange={(event) => toggleProvider(provider, event.currentTarget.checked)}
          /><span></span></label
        >
        <button
          class="chevron"
          type="button"
          aria-label={t('customize.customizeProvider', { id: provider.id })}
          onclick={() => onOpen(provider.id)}
          ><Icon name="chevron-right" size={13} strokeWidth={2.2} /></button
        >
      </div>
    {/each}
  </div>
  <button
    class="screen-cross-link"
    type="button"
    aria-label={t('common.settings')}
    onclick={onSettings}
  >
    <Icon name="gear" size={17} />
    <span><b>{t('common.settings')}</b><small>{t('customize.settingsSubtitle')}</small></span>
    <Icon name="chevron-right" size={13} strokeWidth={2.2} />
  </button>
</section>

<style>
  :global {
    .provider-list-row {
      display: flex;
      min-height: 42px;
      align-items: center;
      gap: 10px;
      padding: 9px 12px;
      border-top: 1px solid var(--separator);
    }

    .provider-list-row:first-child {
      border-top: 0;
    }

    .provider-list-row.inactive {
      opacity: 0.55;
    }

    .reorder-grip {
      position: relative;
      color: var(--tertiary);
      cursor: grab;
      font-size: 16px;
    }

    .reorder-grip::after {
      position: absolute;
      inset: -10px -8px;
      content: '';
    }

    .provider-list-main {
      display: flex;
      min-width: 0;
      flex: 1;
      align-items: center;
      flex-direction: row;
      gap: 10px;
      padding: 4px;
      border: 0;
      color: var(--text);
      background: none;
      text-align: left;
    }

    .provider-list-main > span {
      display: flex;
      min-width: 0;
      flex-direction: column;
    }

    .provider-list-row > .provider-icon {
      color: var(--text);
    }

    .provider-list-main b {
      font-size: 13.5px;
      font-weight: 600;
      line-height: 18px;
    }

    .provider-list-main small {
      color: var(--secondary);
      font-size: 11px;
      line-height: 15px;
    }

    .switch input {
      position: absolute;
    }

    .switch span {
      width: 28px;
      height: 16px;
    }

    .chevron {
      font-size: 18px;
    }
  }
</style>
