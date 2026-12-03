<script lang="ts">
  import { flip } from 'svelte/animate';
  import Icon from '../Icon.svelte';
  import { t, translateLinkLabel, translateMetricLabel } from '../i18n.svelte';
  import type { ProviderCatalogIndex } from '../metrics';
  import { reorderFlip } from '../motion';
  import {
    familyAccountLayouts,
    familyPrimaryProviders,
    providerFamily,
    reorderProviderFamilies,
    resolveAccountDefaultIdentifier,
    withFamilyEnabled,
  } from '../multiAccount';
  import { pointerReorder } from '../pointerReorder';
  import ProviderAccountsSection from '../ProviderAccountsSection.svelte';
  import ProviderApiKeySection from '../ProviderApiKeySection.svelte';
  import ProviderIcon from '../ProviderIcon.svelte';
  import { accountCustomName, canRenameProvider } from '../providerNames';
  import type {
    AppSettings,
    BootstrapState,
    MetricLayout,
    ProviderLayout,
    UsageViewState,
  } from '../types';

  interface Props {
    settings: AppSettings;
    catalog: ProviderCatalogIndex;
    viewState: UsageViewState;
    renamableProviderIds: string[];
    selectedFamilyId: string | null;
    onSelectFamily: (familyId: string) => void;
    onSaveSettings: (next: AppSettings) => void;
    onSaveCustomization: (next: AppSettings) => void;
    onReorderStart: () => void;
    onReorderEnd: (moved: boolean, cancelled?: boolean) => void;
    onRenameProvider: (providerId: string) => void;
    onRenameAccount: (accountId: string) => void;
    onAccountAdded: (bootstrap: BootstrapState) => void;
    onAccountRemoved: (bootstrap: BootstrapState, removedId: string) => void;
    onOpenProviderLink: (providerId: string, linkIndex: number) => void;
    onShowToast: (message: string) => void;
    reducedMotion: boolean;
  }

  let {
    settings,
    catalog,
    viewState,
    renamableProviderIds,
    selectedFamilyId,
    onSelectFamily,
    onSaveSettings,
    onSaveCustomization,
    onReorderStart,
    onReorderEnd,
    onRenameProvider,
    onRenameAccount,
    onAccountAdded,
    onAccountRemoved,
    onOpenProviderLink,
    onShowToast,
    reducedMotion,
  }: Props = $props();

  const primaries = $derived(familyPrimaryProviders(settings, catalog, false));

  $effect(() => {
    if (primaries.length === 0) return;
    if (
      !selectedFamilyId ||
      !primaries.some((p) => providerFamily(p.id) === providerFamily(selectedFamilyId))
    ) {
      onSelectFamily(providerFamily(primaries[0].id));
    }
  });

  const activePrimary = $derived(
    primaries.find((p) => providerFamily(p.id) === providerFamily(selectedFamilyId ?? '')) ??
      primaries[0] ??
      null,
  );

  const activeFamilyId = $derived(activePrimary ? providerFamily(activePrimary.id) : null);
  const activeFamilyDef = $derived(activeFamilyId ? catalog.provider(activeFamilyId) : undefined);
  const activeFamilyName = $derived(
    activeFamilyId ? catalog.displayName(activeFamilyId, settings.providerNames) : '',
  );
  const isApiKeyProvider = $derived(
    activeFamilyId ? catalog.supportsApiKeyConfiguration(activeFamilyId) : false,
  );
  const isMultiAccountProvider = $derived(
    activeFamilyId ? catalog.supportsMultiAccount(activeFamilyId) : false,
  );

  const activeFamilyAccounts = $derived.by(() => {
    if (!activeFamilyId) return [];
    const layouts = familyAccountLayouts(settings, catalog, activeFamilyId, false);
    return layouts.map((acc, idx) => {
      const view = viewState.providers[acc.id];
      const customRemark = accountCustomName(settings, acc.id);
      const defaultLbl = resolveAccountDefaultIdentifier(
        acc.id,
        idx,
        activeFamilyName,
        view,
        catalog,
      );
      return {
        id: acc.id,
        name:
          customRemark ||
          (defaultLbl === activeFamilyName && layouts.length === 1 ? 'Default' : defaultLbl),
        plan: view?.snapshot?.plan ?? null,
        active: Boolean(view?.activeAccount ?? layouts.length === 1),
      };
    });
  });

  function toggleProviderEnabled(familyId: string, currentEnabled: boolean) {
    onSaveCustomization(withFamilyEnabled(settings, familyId, !currentEnabled));
  }

  function reorderFamily(draggedId: string, targetId: string) {
    const next = reorderProviderFamilies(settings, catalog, draggedId, targetId);
    if (next) onSaveCustomization(next);
  }

  function updateActiveProvider(nextProvider: ProviderLayout) {
    onSaveCustomization({
      ...settings,
      providers: settings.providers.map((item) =>
        item.id === nextProvider.id ? nextProvider : item,
      ),
    });
  }

  function metricMode(m: MetricLayout): 'pin' | 'exp' | 'hide' {
    if (!m.enabled) return 'hide';
    return m.section === 'alwaysVisible' ? 'pin' : 'exp';
  }

  function setMetricMode(metric: MetricLayout, mode: 'pin' | 'exp' | 'hide') {
    if (!activePrimary) return;
    const updated: MetricLayout =
      mode === 'hide'
        ? { ...metric, enabled: false }
        : {
            ...metric,
            enabled: true,
            section: mode === 'pin' ? 'alwaysVisible' : 'onDemand',
          };
    updateActiveProvider({
      ...activePrimary,
      metrics: activePrimary.metrics.map((item) => (item.id === metric.id ? updated : item)),
    });
  }

  function toggleTrayPin(metric: MetricLayout) {
    if (!activePrimary) return;
    const def = catalog.metric(metric.id);
    if (!def?.pinnable) return;
    if (!metric.pinned && activePrimary.metrics.filter((x) => x.pinned).length >= 2) {
      onShowToast(t('customize.maxStars'));
      return;
    }
    updateActiveProvider({
      ...activePrimary,
      metrics: activePrimary.metrics.map((item) =>
        item.id === metric.id ? { ...item, pinned: !item.pinned } : item,
      ),
    });
  }

  function reorderMetricItem(draggedId: string, targetId: string) {
    if (!activePrimary || draggedId === targetId) return;
    const metrics = [...activePrimary.metrics];
    const from = metrics.findIndex((m) => m.id === draggedId);
    const to = metrics.findIndex((m) => m.id === targetId);
    if (from < 0 || to < 0) return;
    const [moved] = metrics.splice(from, 1);
    metrics.splice(to, 0, moved);
    updateActiveProvider({ ...activePrimary, metrics });
  }

  function formatFeeUsd(targetId: string): string {
    const cents = settings.subscriptionMonthlyCents?.[targetId];
    if (!cents || cents <= 0) return '';
    const usd = cents / 100;
    return Number.isInteger(usd) ? String(usd) : usd.toFixed(2);
  }

  function saveFeeUsd(targetId: string, raw: string) {
    const parsed = Number(raw.trim());
    const nextMap = { ...(settings.subscriptionMonthlyCents ?? {}) };
    if (!raw.trim() || !Number.isFinite(parsed) || parsed <= 0) {
      if (!(targetId in nextMap)) return;
      delete nextMap[targetId];
    } else {
      const cents = Math.round(parsed * 100);
      if (nextMap[targetId] === cents) return;
      nextMap[targetId] = cents;
    }
    onSaveSettings({
      ...settings,
      subscriptionMonthlyCents: nextMap,
    });
  }
</script>

<div class="ds-srv">
  <div class="ds-list" role="listbox" aria-label={t('desk.nav.services')}>
    {#each primaries as p (p.id)}
      {@const fid = providerFamily(p.id)}
      {@const fname = catalog.displayName(fid, settings.providerNames)}
      <div
        role="option"
        tabindex="0"
        aria-selected={fid === activeFamilyId}
        class="ds-si"
        class:on={fid === activeFamilyId}
        class:off={!p.enabled}
        data-reorder-group="desk-services-list"
        data-reorder-id={p.id}
        use:pointerReorder={{
          id: p.id,
          group: 'desk-services-list',
          label: fname,
          gripOnly: true,
          touchGripOnly: true,
          onReorder: (targetId) => reorderFamily(p.id, targetId),
          onStart: onReorderStart,
          onEnd: onReorderEnd,
        }}
        animate:flip={reorderFlip(reducedMotion)}
        onclick={() => onSelectFamily(fid)}
        onkeydown={(e) => {
          if (e.key === 'Enter' || e.key === ' ') {
            e.preventDefault();
            onSelectFamily(fid);
          }
        }}
      >
        <span class="ds-grip" data-reorder-handle data-reorder-touch-handle aria-hidden="true">
          <Icon name="grip-dots" size={13} />
        </span>
        <span class="ds-fi"><ProviderIcon providerId={fid} size={14} /></span>
        <span class="ds-sn">{fname}</span>
        <button
          type="button"
          class="ds-sw sm"
          class:on={p.enabled}
          aria-label={fname}
          aria-pressed={p.enabled}
          onclick={(e) => {
            e.stopPropagation();
            toggleProviderEnabled(fid, p.enabled);
          }}
        >
          <i></i>
        </button>
      </div>
    {/each}
  </div>

  {#if activePrimary && activeFamilyId}
    {#key activePrimary.id}
      <div class="ds-detail" class:ds-detail-anim={!reducedMotion}>
        <div class="ds-head">
          <ProviderIcon providerId={activeFamilyId} size={18} />
          <strong class="ds-head-title">{activeFamilyName}</strong>
          {#if canRenameProvider(activePrimary.id, renamableProviderIds)}
            <button
              type="button"
              class="ds-icon-btn"
              aria-label={t('common.renameEllipsis')}
              onclick={() => onRenameProvider(activePrimary.id)}
            >
              <Icon name="edit" size={13} strokeWidth={1.9} />
            </button>
          {/if}
          {#if activeFamilyDef && activeFamilyDef.links.length > 0}
            <div class="ds-head-links">
              {#each activeFamilyDef.links as link, lIdx (link.url)}
                <button
                  type="button"
                  class="ds-lnk"
                  onclick={() => onOpenProviderLink(activePrimary.id, lIdx)}
                >
                  <span>{translateLinkLabel(link.label)}</span>
                  <Icon name="external-link" size={11} strokeWidth={2} />
                </button>
              {/each}
            </div>
          {/if}
        </div>

        {#if isApiKeyProvider}
          <div class="ds-embed">
            <ProviderApiKeySection providerId={activePrimary.id} providerName={activeFamilyName} />
          </div>
        {:else if isMultiAccountProvider}
          <div class="ds-embed">
            <ProviderAccountsSection
              providerId={activeFamilyId}
              providerName={activeFamilyName}
              canAddAccount={true}
              canRemoveAccount={catalog.isRemovable(activeFamilyId)}
              {settings}
              {viewState}
              {catalog}
              onSettingsChange={onSaveSettings}
              {onRenameAccount}
              {onAccountAdded}
              {onAccountRemoved}
            />
          </div>
        {:else if activeFamilyAccounts.length > 0}
          <div>
            <div class="ds-sec-l">{t('accounts.heading')}</div>
            <div class="ds-card ds-lst">
              {#each activeFamilyAccounts as acc (acc.id)}
                <div class="ds-row">
                  <div class="ds-row-l">
                    <strong>{acc.name}</strong>
                    {#if acc.plan}
                      <span class="ds-plan">{acc.plan}</span>
                    {/if}
                    {#if acc.active}
                      <i class="ds-act-dot" aria-hidden="true"></i>
                    {/if}
                  </div>
                  <div class="ds-row-r">
                    <span class="ds-ter">{t('desk.services.localSource')}</span>
                    <button
                      type="button"
                      class="ds-icon-btn"
                      aria-label={t('rename.nameFor', { name: acc.name })}
                      onclick={() => onRenameAccount(acc.id)}
                    >
                      <Icon name="edit" size={12} strokeWidth={1.9} />
                    </button>
                  </div>
                </div>
              {/each}
            </div>
          </div>
        {/if}

        <div>
          <div class="ds-sec-l">{t('desk.services.metricsTitle')}</div>
          <div class="ds-card ds-lst" role="list">
            {#each activePrimary.metrics as m (m.id)}
              {@const def = catalog.metric(m.id)}
              {@const mLabel = translateMetricLabel(def?.label ?? m.id)}
              {@const mode = metricMode(m)}
              <div
                role="listitem"
                class="ds-row"
                data-reorder-group={`desk-metrics:${activePrimary.id}`}
                data-reorder-id={m.id}
                use:pointerReorder={{
                  id: m.id,
                  group: `desk-metrics:${activePrimary.id}`,
                  label: mLabel,
                  gripOnly: true,
                  touchGripOnly: true,
                  onReorder: (targetId) => reorderMetricItem(m.id, targetId),
                  onStart: onReorderStart,
                  onEnd: onReorderEnd,
                }}
                animate:flip={reorderFlip(reducedMotion)}
              >
                <div class="ds-row-l">
                  <span
                    class="ds-grip"
                    data-reorder-handle
                    data-reorder-touch-handle
                    aria-hidden="true"
                  >
                    <Icon name="grip-dots" size={13} />
                  </span>
                  <span>{mLabel}</span>
                </div>
                <div class="ds-row-r">
                  {#if def?.pinnable}
                    <button
                      type="button"
                      class="ds-icon-btn"
                      class:pin-on={m.pinned}
                      aria-label={t('desk.services.trayPin')}
                      aria-pressed={m.pinned}
                      data-tooltip={t('desk.services.trayPin')}
                      onclick={() => toggleTrayPin(m)}
                    >
                      <Icon name="pin" size={13} strokeWidth={1.9} />
                    </button>
                  {/if}
                  <div class="ds-seg">
                    {#each [['pin', t('desk.services.modePin')], ['exp', t('desk.services.modeExp')], ['hide', t('desk.services.modeHide')]] as [k, lbl] (k)}
                      <button
                        type="button"
                        class:on={mode === k}
                        onclick={() => setMetricMode(m, k as 'pin' | 'exp' | 'hide')}
                      >
                        {lbl}
                      </button>
                    {/each}
                  </div>
                </div>
              </div>
            {/each}
          </div>
        </div>

        {#if !isApiKeyProvider && activeFamilyAccounts.length > 0}
          <div>
            <div class="ds-sec-l">{t('desk.services.subscriptionTitle')}</div>
            <div class="ds-card ds-lst">
              {#each activeFamilyAccounts as acc (acc.id)}
                <div class="ds-row">
                  <div class="ds-row-l">
                    <span>
                      {activeFamilyAccounts.length > 1
                        ? `${acc.name} · ${t('desk.services.monthlyFee')}`
                        : t('desk.services.monthlyFee')}
                    </span>
                    {#if activeFamilyAccounts.length > 1 && acc.plan}
                      <span class="ds-plan">{acc.plan}</span>
                    {/if}
                  </div>
                  <div class="ds-fee-wrap">
                    <span>$</span>
                    <input
                      type="number"
                      min="0"
                      max="10000"
                      step="1"
                      class="ds-inp"
                      aria-label={`${activeFamilyName} ${acc.name} ${t('desk.services.monthlyFee')}`}
                      value={formatFeeUsd(acc.id)}
                      onchange={(e) => saveFeeUsd(acc.id, e.currentTarget.value)}
                    />
                  </div>
                </div>
              {/each}
            </div>
          </div>
        {/if}
      </div>
    {/key}
  {/if}
</div>

<style>
  .ds-srv {
    display: grid;
    min-height: 0;
    flex: 1;
    grid-template-columns: 200px minmax(0, 1fr);
    column-gap: 20px;
    padding: 16px 0 0 24px;
  }

  @keyframes ds-detail-in {
    from {
      opacity: 0;
      transform: translateY(3px);
    }
    to {
      opacity: 1;
      transform: none;
    }
  }

  .ds-detail-anim {
    animation: ds-detail-in 150ms cubic-bezier(0.22, 1, 0.36, 1) both;
  }

  .ds-list {
    align-self: start;
    max-height: calc(100% - 16px);
    padding: 5px;
    border-radius: 11px;
    background: var(--desk-card);
    overflow-y: auto;
  }

  .ds-si {
    display: flex;
    height: 34px;
    align-items: center;
    gap: 7px;
    padding: 0 8px;
    border-radius: 8px;
    font-size: 12.5px;
    cursor: pointer;
  }

  .ds-si:hover {
    background: var(--desk-card-hover);
  }

  .ds-si.on {
    background: var(--desk-subcard);
    box-shadow: inset 0 0 0 1px var(--separator);
    font-weight: 600;
  }

  .ds-si.off .ds-sn,
  .ds-si.off .ds-fi {
    opacity: 0.45;
  }

  .ds-sn {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .ds-grip {
    display: inline-grid;
    color: var(--tertiary);
    cursor: grab;
  }

  .ds-sw {
    position: relative;
    width: 28px;
    height: 16px;
    flex-shrink: 0;
    margin-left: auto;
    padding: 0;
    border: 0;
    border-radius: 99px;
    background: var(--meter-track);
    cursor: pointer;
    transition: background-color 140ms ease;
  }

  .ds-sw i {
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

  .ds-sw.on {
    background: var(--meter-fill);
  }

  .ds-sw.on i {
    left: 14px;
  }

  .ds-sw.sm {
    width: 24px;
    height: 14px;
  }

  .ds-sw.sm i {
    width: 10px;
    height: 10px;
  }

  .ds-sw.sm.on i {
    left: 12px;
  }

  .ds-detail {
    display: flex;
    flex-direction: column;
    gap: 16px;
    padding: 0 24px 24px 0;
    overflow-y: auto;
  }

  .ds-head {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .ds-head-title {
    font-size: 15px;
    font-weight: 600;
  }

  .ds-head-links {
    display: flex;
    gap: 4px;
    margin-left: auto;
  }

  .ds-lnk {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    padding: 2px 6px;
    border: 0;
    border-radius: 5px;
    color: var(--tertiary);
    background: transparent;
    font-size: 11px;
    cursor: pointer;
  }

  .ds-lnk:hover {
    color: var(--text);
    background: var(--button-hover);
  }

  .ds-sec-l {
    padding: 0 4px 5px;
    color: var(--secondary);
    font-size: 11.5px;
    font-weight: 600;
  }

  .ds-card {
    overflow: hidden;
    border-radius: 11px;
    background: var(--desk-card);
  }

  .ds-lst > * + * {
    border-top: 1px solid var(--separator);
  }

  .ds-row {
    display: flex;
    min-height: 40px;
    align-items: center;
    justify-content: space-between;
    gap: 14px;
    padding: 0 14px;
    font-size: 12.5px;
  }

  .ds-row-l,
  .ds-row-r {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .ds-plan {
    display: inline-flex;
    height: 17px;
    align-items: center;
    padding: 0 6px;
    border-radius: 99px;
    color: var(--secondary);
    background: rgba(128, 128, 136, 0.13);
    font-size: 10.5px;
    font-weight: 500;
  }

  .ds-act-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--meter-fill);
  }

  .ds-ter {
    color: var(--tertiary);
    font-size: 11.5px;
  }

  .ds-icon-btn {
    display: inline-grid;
    width: 24px;
    height: 24px;
    padding: 0;
    border: 0;
    border-radius: 6px;
    color: var(--tertiary);
    background: transparent;
    cursor: pointer;
    place-items: center;
  }

  .ds-icon-btn:hover {
    color: var(--text);
    background: var(--button-hover);
  }

  .ds-icon-btn.pin-on {
    color: var(--meter-fill);
    background: color-mix(in srgb, var(--meter-fill) 13%, transparent);
  }

  .ds-seg {
    display: inline-flex;
    gap: 2px;
    padding: 2px;
    border-radius: 8px;
    background: var(--desk-seg-bg);
  }

  .ds-seg button {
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

  .ds-seg button:hover {
    color: var(--text);
  }

  .ds-seg button.on {
    color: var(--text);
    background: var(--desk-elevated);
    box-shadow: 0 1px 2px rgba(0, 0, 0, 0.16);
    font-weight: 600;
  }

  .ds-fee-wrap {
    display: flex;
    align-items: center;
    gap: 6px;
    color: var(--secondary);
  }

  .ds-inp {
    width: 78px;
    height: 26px;
    padding: 0 8px;
    border: 1px solid var(--separator);
    border-radius: 6px;
    color: var(--text);
    background: var(--desk-tray);
    font-size: 12px;
    text-align: right;
    outline: none;
  }

  .ds-inp:focus {
    border-color: var(--meter-fill);
  }

  .ds-embed :global(.accounts-section),
  .ds-embed :global(.api-key-section) {
    margin: 0;
  }

  .ds-embed :global(.accounts-section h2),
  .ds-embed :global(.api-key-section h2) {
    margin: 0;
    padding: 0 4px 5px;
    color: var(--secondary);
    font-size: 11.5px;
    font-weight: 600;
    text-transform: none;
    letter-spacing: 0;
  }

  .ds-embed :global(.accounts-card),
  .ds-embed :global(.api-key-card) {
    border-radius: 11px;
    background: var(--desk-card);
  }
</style>
