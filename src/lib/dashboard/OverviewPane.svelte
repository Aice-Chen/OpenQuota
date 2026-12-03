<script lang="ts">
  import { tick } from 'svelte';
  import { flip } from 'svelte/animate';
  import { slide } from 'svelte/transition';
  import Icon from '../Icon.svelte';
  import {
    t,
    translateBackendText,
    translateLinkLabel,
    translateMetricLabel,
  } from '../i18n.svelte';
  import type { ProviderCatalogIndex } from '../metrics';
  import { reorderFlip, slideMotion } from '../motion';
  import {
    familyPrimaryProviders,
    providerFamily,
    reorderFamilyAccounts,
    reorderProviderFamilies,
  } from '../multiAccount';
  import { pointerReorder } from '../pointerReorder';
  import ProviderIcon from '../ProviderIcon.svelte';
  import { withAccountName } from '../providerNames';
  import QuotaMetric from '../QuotaMetric.svelte';
  import ResetCreditsDetail from '../ResetCreditsDetail.svelte';
  import type { AppSettings, MetricLayout, MetricSection, UsageViewState } from '../types';
  import {
    buildQuotaSections,
    type AccountBarItem,
    type DashboardTooltipData,
    type QuotaAccountRowModel,
  } from './dashboardHelpers';

  interface Props {
    viewState: UsageViewState;
    catalog: ProviderCatalogIndex;
    settings: AppSettings;
    now: number;
    reducedMotion?: boolean;
    onSaveSettings?: (next: AppSettings) => void;
    onSaveCustomization?: (next: AppSettings) => void;
    onReorderStart?: () => void;
    onReorderEnd?: (moved: boolean, cancelled?: boolean) => void;
    onToggleUsageDisplay: () => void;
    onToggleResetDisplay: () => void;
    onOpenProviderLink: (providerId: string, linkIndex: number) => void;
    onRefreshAccount: (providerId: string) => void;
    onNavigateServices: (providerId?: string) => void;
    onHoverTip?: (event: MouseEvent, tip: DashboardTooltipData | null) => void;
    onLeaveTip?: () => void;
  }

  let {
    viewState,
    catalog,
    settings,
    now,
    reducedMotion = false,
    onSaveSettings,
    onSaveCustomization,
    onReorderStart,
    onReorderEnd,
    onToggleUsageDisplay,
    onToggleResetDisplay,
    onOpenProviderLink,
    onRefreshAccount,
    onNavigateServices,
    onHoverTip,
    onLeaveTip,
  }: Props = $props();

  let expandedAccounts = $state<Record<string, boolean>>({});
  let editingAccountId = $state<string | null>(null);
  let remarkDraft = $state('');
  let remarkInputEl = $state<HTMLInputElement>();
  let cancellingRemark = false;
  let activeMetricDragAccountId = $state<string | null>(null);

  let activeResetPop = $state<{
    accountId: string;
    title: string;
    top: number;
    left: number;
  } | null>(null);

  const sections = $derived(buildQuotaSections(settings, catalog, viewState, now));

  const liveResetDetail = $derived.by(() => {
    const active = activeResetPop;
    if (!active) return null;
    for (const fam of sections) {
      const acc = fam.accounts.find((a) => a.accountId === active.accountId);
      if (acc?.resetCredits) {
        return {
          ...active,
          count: acc.resetCredits.count,
          expiries: acc.resetCredits.expiriesAt,
        };
      }
    }
    return null;
  });

  function toggleAccount(accountId: string) {
    expandedAccounts = {
      ...expandedAccounts,
      [accountId]: !expandedAccounts[accountId],
    };
  }

  function toggleFamily(accountIds: string[]) {
    const allOpen = accountIds.every((id) => Boolean(expandedAccounts[id]));
    const next = { ...expandedAccounts };
    for (const id of accountIds) {
      next[id] = !allOpen;
    }
    expandedAccounts = next;
  }

  async function beginEditRemark(acc: QuotaAccountRowModel) {
    cancellingRemark = false;
    editingAccountId = acc.accountId;
    remarkDraft = acc.customRemark;
    await tick();
    remarkInputEl?.focus();
    remarkInputEl?.select();
  }

  function commitEditRemark(accountId: string) {
    if (cancellingRemark) {
      cancellingRemark = false;
      return;
    }
    if (editingAccountId !== accountId) return;
    const next = withAccountName(settings, accountId, remarkDraft);
    editingAccountId = null;
    if (next !== settings) {
      onSaveSettings?.(next);
    }
  }

  function handleRemarkKeydown(event: KeyboardEvent, accountId: string) {
    if (event.key === 'Enter') {
      event.preventDefault();
      event.stopPropagation();
      commitEditRemark(accountId);
    } else if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      cancellingRemark = true;
      editingAccountId = null;
    }
  }

  function reorderFamily(draggedFamilyId: string, targetFamilyId: string) {
    const next = reorderProviderFamilies(settings, catalog, draggedFamilyId, targetFamilyId);
    if (next) onSaveCustomization?.(next);
  }

  function reorderAccount(familyId: string, draggedAccountId: string, targetAccountId: string) {
    const next = reorderFamilyAccounts(settings, familyId, draggedAccountId, targetAccountId);
    if (next) onSaveCustomization?.(next);
  }

  function reorderAccountMetric(familyId: string, draggedMetricId: string, targetId: string) {
    const primary =
      familyPrimaryProviders(settings, catalog, true).find(
        (item) => providerFamily(item.id) === familyId,
      ) ?? settings.providers.find((item) => item.metrics.some((m) => m.id === draggedMetricId));
    if (!primary || draggedMetricId === targetId) return;

    const metrics: MetricLayout[] = [...primary.metrics];
    const from = metrics.findIndex((m) => m.id === draggedMetricId);
    if (from < 0) return;

    if (targetId.startsWith('section:')) {
      const section = targetId.slice('section:'.length) as MetricSection;
      const [source] = metrics.splice(from, 1);
      const moved: MetricLayout = { ...source, section };
      const lastInSection = metrics.reduce(
        (last, m, idx) => (m.section === section ? idx : last),
        -1,
      );
      const insertAt =
        lastInSection >= 0 ? lastInSection + 1 : section === 'alwaysVisible' ? 0 : metrics.length;
      metrics.splice(insertAt, 0, moved);
    } else {
      const to = metrics.findIndex((m) => m.id === targetId);
      if (to < 0) return;
      const targetSection = metrics[to].section;
      const [source] = metrics.splice(from, 1);
      metrics.splice(to, 0, { ...source, section: targetSection });
    }

    onSaveCustomization?.({
      ...settings,
      providers: settings.providers.map((item) =>
        item.id === primary.id ? { ...primary, metrics } : item,
      ),
    });
  }

  function computeResetPopoverPosition(anchor: HTMLElement): { top: number; left: number } {
    const rect = anchor.getBoundingClientRect();
    const popWidth = 250;
    const estHeight = 164;
    const left = Math.round(
      Math.max(12, Math.min(window.innerWidth - popWidth - 12, rect.right - popWidth)),
    );
    const top =
      rect.bottom + estHeight + 12 <= window.innerHeight
        ? Math.round(rect.bottom + 6)
        : Math.max(12, Math.round(rect.top - estHeight - 6));
    return { top, left };
  }

  function toggleResetPopover(anchor: HTMLElement, familyName: string, acc: QuotaAccountRowModel) {
    if (activeResetPop?.accountId === acc.accountId) {
      activeResetPop = null;
      return;
    }
    const { top, left } = computeResetPopoverPosition(anchor);
    activeResetPop = {
      accountId: acc.accountId,
      title: `${familyName} · ${acc.accountName}`,
      top,
      left,
    };
  }

  function handleWindowPointerDown(event: MouseEvent) {
    if (!activeResetPop) return;
    const target = event.target;
    if (
      target instanceof Element &&
      (target.closest('.reset-credits-detail') || target.closest('.dq-kv-btn'))
    ) {
      return;
    }
    activeResetPop = null;
  }
  function handleWindowScroll(event: Event) {
    if (!activeResetPop) return;
    const target = event.target;
    if (target instanceof Element && target.closest('.reset-credits-detail')) return;
    activeResetPop = null;
  }

  function portalToDeskShell(node: HTMLElement) {
    const host = node.closest('.desk-win') ?? document.body;
    host.appendChild(node);
    return {
      destroy() {
        node.remove();
      },
    };
  }
</script>

<svelte:window onmousedown={handleWindowPointerDown} onscrollcapture={handleWindowScroll} />

{#snippet quotaCell(famId: string, accId: string, item: AccountBarItem)}
  {@const qLabel = translateMetricLabel(item.quota.label)}
  <div
    class="dq-qm-cell"
    class:dq-qm-cell--drag={item.draggable && Boolean(onSaveCustomization)}
    data-reorder-group={item.draggable ? `desk-quotas-metrics:${famId}:${accId}` : undefined}
    data-reorder-id={item.draggable ? item.id : undefined}
    use:pointerReorder={{
      id: item.id,
      group: `desk-quotas-metrics:${famId}:${accId}`,
      label: qLabel,
      disabled: !item.draggable || !onSaveCustomization,
      gripOnly: false,
      touchGripOnly: true,
      onReorder: (targetId) => reorderAccountMetric(famId, item.id, targetId),
      onStart: () => {
        activeMetricDragAccountId = accId;
        onReorderStart?.();
      },
      onEnd: (moved, cancelled) => {
        activeMetricDragAccountId = null;
        onReorderEnd?.(moved, cancelled);
      },
    }}
  >
    {#if item.draggable && onSaveCustomization}
      <span class="dq-qm-grip" data-reorder-handle data-reorder-touch-handle aria-hidden="true">
        <Icon name="grip-dots" size={11} />
      </span>
    {/if}
    <QuotaMetric
      quota={item.quota}
      {now}
      usageDisplay={settings.usageDisplay}
      resetDisplay={settings.resetDisplay}
      timeFormat={settings.timeFormat}
      alwaysShowPacing={settings.alwaysShowPacing}
      isSessionWindow={item.isSessionWindow}
      onToggleUsage={onToggleUsageDisplay}
      onToggleReset={onToggleResetDisplay}
    />
  </div>
{/snippet}

{#if sections.length === 0}
  <div class="dq-empty card">
    <span>{t('desk.quotas.empty')}</span>
    <button type="button" class="dq-ghost-btn" onclick={() => onNavigateServices()}>
      {t('desk.nav.services')}
    </button>
  </div>
{:else}
  {#each sections as fam (fam.familyId)}
    {@const multiAcc = fam.accounts.length > 1}
    {@const expandableIds = fam.accounts
      .filter((a) => a.secondaryBars.length > 0)
      .map((a) => a.accountId)}
    {@const allOpen =
      expandableIds.length > 0 && expandableIds.every((id) => Boolean(expandedAccounts[id]))}

    <section
      class="dq-fam"
      data-family-id={fam.familyId}
      data-reorder-group="desk-quotas-families"
      data-reorder-id={fam.familyId}
      use:pointerReorder={{
        id: fam.familyId,
        group: 'desk-quotas-families',
        label: fam.familyName,
        disabled: sections.length <= 1 || !onSaveCustomization,
        gripOnly: true,
        touchGripOnly: true,
        onReorder: (targetId) => reorderFamily(fam.familyId, targetId),
        onStart: onReorderStart,
        onEnd: onReorderEnd,
      }}
      animate:flip={reorderFlip(reducedMotion)}
    >
      <header class="dq-fam-h">
        <div
          class="dq-fam-drag"
          class:dq-fam-drag--enabled={sections.length > 1 && Boolean(onSaveCustomization)}
          data-reorder-handle={sections.length > 1 && onSaveCustomization ? '' : undefined}
          data-reorder-touch-handle={sections.length > 1 && onSaveCustomization ? '' : undefined}
        >
          {#if sections.length > 1 && onSaveCustomization}
            <span class="dq-fam-grip" aria-hidden="true">
              <Icon name="grip-dots" size={12} />
            </span>
          {/if}
          <ProviderIcon providerId={fam.familyId} size={15} />
          <span class="dq-fam-nm">{fam.familyName}</span>
        </div>

        <div class="dq-fam-r">
          {#if fam.links.length > 0}
            <div class="dq-fam-links">
              {#each fam.links as link, linkIdx (link.url)}
                <button
                  type="button"
                  class="dq-lnk"
                  onclick={() => onOpenProviderLink(fam.linkTargetProviderId, linkIdx)}
                >
                  <span>{translateLinkLabel(link.label)}</span>
                  <Icon name="external-link" size={11} strokeWidth={2} />
                </button>
              {/each}
            </div>
          {/if}
          {#if multiAcc && expandableIds.length > 0}
            <button
              type="button"
              class="dq-icon-btn"
              aria-expanded={allOpen}
              aria-label={fam.familyName}
              onclick={() => toggleFamily(expandableIds)}
            >
              <span class="dq-batch-chev" class:dq-batch-chev--open={allOpen}>
                <Icon name="chevron-down" size={12} strokeWidth={2.2} />
              </span>
            </button>
          {/if}
        </div>
      </header>

      <div class="dq-card">
        {#each fam.accounts as acc (acc.accountId)}
          {@const isDraggingMetrics = activeMetricDragAccountId === acc.accountId}
          {@const hasSub = acc.secondaryBars.length > 0 || isDraggingMetrics}
          {@const open = hasSub && Boolean(expandedAccounts[acc.accountId])}
          {@const isEditing = editingAccountId === acc.accountId}
          {@const canDragAcc = multiAcc && !isEditing && Boolean(onSaveCustomization)}

          <div
            class="dq-acc"
            data-account-id={acc.accountId}
            data-reorder-group={multiAcc ? `desk-quotas-accounts:${fam.familyId}` : undefined}
            data-reorder-id={multiAcc ? acc.accountId : undefined}
            use:pointerReorder={{
              id: acc.accountId,
              group: `desk-quotas-accounts:${fam.familyId}`,
              label: acc.accountName,
              disabled: !canDragAcc,
              gripOnly: true,
              touchGripOnly: true,
              onReorder: (targetId) => reorderAccount(fam.familyId, acc.accountId, targetId),
              onStart: onReorderStart,
              onEnd: onReorderEnd,
            }}
            animate:flip={reorderFlip(reducedMotion)}
          >
            <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
            <div
              class="dq-acc-head"
              class:dq-acc-head--exp={hasSub}
              role={hasSub ? 'button' : undefined}
              tabindex={hasSub ? 0 : undefined}
              aria-expanded={hasSub ? open : undefined}
              onclick={(e) => {
                if (!hasSub) return;
                if (e.target instanceof Element && e.target.closest('.dq-acc-stop')) return;
                toggleAccount(acc.accountId);
              }}
              onkeydown={(e) => {
                if (e.target !== e.currentTarget) return;
                if (hasSub && (e.key === 'Enter' || e.key === ' ')) {
                  e.preventDefault();
                  toggleAccount(acc.accountId);
                }
              }}
            >
              <div
                class="dq-acc-drag"
                class:dq-acc-drag--enabled={canDragAcc}
                data-reorder-handle={canDragAcc ? '' : undefined}
                data-reorder-touch-handle={canDragAcc ? '' : undefined}
              >
                {#if multiAcc && onSaveCustomization}
                  <span class="dq-acc-grip" aria-hidden="true">
                    <Icon name="grip-dots" size={12} />
                  </span>
                {/if}

                {#if isEditing}
                  <span
                    class="dq-acc-edit-wrap dq-acc-stop"
                    role="presentation"
                    onclick={(e) => e.stopPropagation()}
                  >
                    <span class="dq-acc-edit-sizer" aria-hidden="true"
                      >{remarkDraft || acc.defaultEmailLabel}&nbsp;</span
                    >
                    <input
                      bind:this={remarkInputEl}
                      class="dq-acc-edit-input"
                      type="text"
                      maxlength="48"
                      bind:value={remarkDraft}
                      placeholder={acc.defaultEmailLabel}
                      aria-label={t('rename.accountTitle')}
                      onkeydown={(e) => handleRemarkKeydown(e, acc.accountId)}
                      onblur={() => commitEditRemark(acc.accountId)}
                    />
                  </span>
                {:else if onSaveSettings}
                  <button
                    type="button"
                    class="dq-acc-name-pill dq-acc-stop"
                    class:is-remark={Boolean(acc.customRemark)}
                    onclick={(e) => {
                      e.stopPropagation();
                      void beginEditRemark(acc);
                    }}
                  >
                    {acc.accountName}
                  </button>
                {:else}
                  <strong class="dq-acc-name-static">{acc.accountName}</strong>
                {/if}

                {#if acc.plan}
                  <span class="dq-plan">{acc.plan}</span>
                {/if}
                {#if acc.activeAccount}
                  <i class="dq-act-dot" aria-hidden="true"></i>
                {/if}
              </div>

              <div class="dq-acc-meta">
                {#each acc.kvs as kv (kv.id)}
                  <span
                    class="dq-kv-tag dq-acc-stop"
                    class:dq-kv-tag--tip={Boolean(kv.tooltip)}
                    role="presentation"
                    onmouseenter={(e) => kv.tooltip && onHoverTip?.(e, kv.tooltip)}
                    onmouseleave={() => onLeaveTip?.()}
                  >
                    {#if kv.expiringSoon}
                      <i class="dq-kv-dot" aria-hidden="true"></i>
                    {/if}
                    <span>{kv.label}</span>
                    <b>{kv.shortValue}</b>
                  </span>
                {/each}

                {#if acc.resetCredits}
                  <button
                    type="button"
                    class="dq-kv-tag dq-kv-btn dq-acc-stop"
                    class:dq-kv-tag--zero={acc.resetCredits.severity === 'zero'}
                    class:dq-kv-btn--open={activeResetPop?.accountId === acc.accountId}
                    aria-haspopup="dialog"
                    aria-expanded={activeResetPop?.accountId === acc.accountId}
                    onclick={(e) => {
                      e.stopPropagation();
                      toggleResetPopover(e.currentTarget, fam.familyName, acc);
                    }}
                  >
                    <span class="dq-ticket-ic dq-ticket-ic--{acc.resetCredits.severity}">
                      <Icon name="ticket" size={12} strokeWidth={1.85} />
                    </span>
                    <span>{acc.resetCredits.label}</span>
                    <b>{acc.resetCredits.count}</b>
                  </button>
                {/if}

                {#if acc.secondaryBars.length > 0}
                  <span class="dq-chev-pill" aria-hidden="true">
                    <span class="dq-chev" class:dq-chev--open={open}>
                      <Icon name="chevron-right" size={11} strokeWidth={2.2} />
                    </span>
                  </span>
                {/if}
              </div>
            </div>

            {#if acc.error}
              <div class="dq-err-row" role="alert">
                <Icon name="alert-circle" size={13} strokeWidth={2} />
                <span>{translateBackendText(acc.error)}</span>
                <div class="dq-err-actions">
                  {#if acc.errorKind === 'authentication' || acc.errorKind === 'permission' || acc.errorKind === 'credentialStorage'}
                    <button
                      type="button"
                      class="dq-ghost-btn"
                      onclick={() => onNavigateServices(fam.familyId)}
                    >
                      {t('common.configure')}
                    </button>
                  {/if}
                  <button
                    type="button"
                    class="dq-ghost-btn"
                    disabled={acc.refreshing}
                    onclick={() => onRefreshAccount(acc.accountId)}
                  >
                    {acc.refreshing ? t('common.retrying') : t('common.retry')}
                  </button>
                </div>
              </div>
            {/if}

            {#if acc.primaryBars.length > 0 || (open && isDraggingMetrics)}
              <div class="dq-grid-50">
                {#if acc.primaryBars.length === 0}
                  <div
                    class="dq-empty-drop"
                    data-reorder-group={`desk-quotas-metrics:${fam.familyId}:${acc.accountId}`}
                    data-reorder-id="section:alwaysVisible"
                  >
                    {t('desk.quotas.dropAlwaysVisible')}
                  </div>
                {:else}
                  {#each acc.primaryBars as item (item.id)}
                    <div class="dq-qm-slot" animate:flip={reorderFlip(reducedMotion)}>
                      {@render quotaCell(fam.familyId, acc.accountId, item)}
                    </div>
                  {/each}
                {/if}
              </div>
            {/if}

            {#if open}
              <div class="dq-drawer" transition:slide={slideMotion(reducedMotion)}>
                <div class="dq-drawer-grid dq-grid-50">
                  {#if acc.secondaryBars.length === 0}
                    <div
                      class="dq-empty-drop"
                      data-reorder-group={`desk-quotas-metrics:${fam.familyId}:${acc.accountId}`}
                      data-reorder-id="section:onDemand"
                    >
                      {t('desk.quotas.dropOnDemand')}
                    </div>
                  {:else}
                    {#each acc.secondaryBars as item (item.id)}
                      <div class="dq-qm-slot" animate:flip={reorderFlip(reducedMotion)}>
                        {@render quotaCell(fam.familyId, acc.accountId, item)}
                      </div>
                    {/each}
                  {/if}
                </div>
              </div>
            {/if}
          </div>
        {/each}
      </div>
    </section>
  {/each}
{/if}

{#if liveResetDetail}
  <div use:portalToDeskShell>
    <ResetCreditsDetail
      title={liveResetDetail.title}
      count={liveResetDetail.count}
      expiries={liveResetDetail.expiries}
      {now}
      timeFormat={settings.timeFormat}
      top={liveResetDetail.top}
      left={liveResetDetail.left}
      providerId={liveResetDetail.accountId}
      onEnter={() => {}}
      onLeave={() => {}}
      onDismiss={() => (activeResetPop = null)}
    />
  </div>
{/if}

<style>
  .dq-empty {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 16px 18px;
    border-radius: 11px;
    background: var(--desk-card);
    color: var(--secondary);
    font-size: 12.5px;
  }

  .dq-fam {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .dq-fam-h {
    display: flex;
    min-height: 22px;
    align-items: center;
    gap: 7px;
    padding: 0 4px;
  }

  .dq-fam-drag {
    position: relative;
    display: inline-flex;
    align-items: center;
    gap: 7px;
    border-radius: 5px;
  }

  .dq-fam-drag--enabled {
    cursor: grab;
  }

  .dq-fam-grip {
    display: inline-flex;
    width: 0;
    overflow: hidden;
    align-items: center;
    color: var(--tertiary);
    opacity: 0;
    transition:
      width 140ms cubic-bezier(0.22, 1, 0.36, 1),
      opacity 140ms ease;
  }

  .dq-fam-h:hover .dq-fam-grip {
    width: 12px;
    opacity: 0.72;
  }

  .dq-fam-nm {
    font-size: 13.5px;
    font-weight: 600;
  }

  .dq-fam-r {
    display: flex;
    align-items: center;
    gap: 3px;
    margin-left: auto;
  }

  .dq-fam-links {
    display: flex;
    align-items: center;
    gap: 2px;
    opacity: 0;
    transition: opacity 130ms ease;
  }

  .dq-fam:hover .dq-fam-links,
  .dq-fam:focus-within .dq-fam-links {
    opacity: 1;
  }

  .dq-lnk {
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
    transition:
      color 120ms ease,
      background-color 120ms ease;
  }

  .dq-lnk:hover {
    color: var(--text);
    background: var(--button-hover);
  }

  .dq-batch-chev {
    display: inline-flex;
    transition: transform 220ms cubic-bezier(0.22, 1, 0.36, 1);
  }

  .dq-batch-chev--open {
    transform: rotate(-180deg);
  }

  .dq-card {
    overflow: hidden;
    border-radius: 11px;
    background: var(--desk-card);
  }

  .dq-acc + .dq-acc {
    border-top: 1px solid var(--separator);
  }

  .dq-acc-head {
    display: flex;
    min-height: 32px;
    align-items: center;
    gap: 8px;
    padding: 8px 16px 3px;
    font-size: 12.5px;
    transition: background-color 120ms ease;
  }

  .dq-acc-head--exp {
    cursor: pointer;
  }

  .dq-acc-head--exp:hover:not(:has(.dq-acc-stop:hover)) {
    background: rgba(128, 128, 136, 0.045);
  }

  .dq-acc-drag {
    position: relative;
    display: flex;
    min-width: 0;
    flex: 1;
    align-items: center;
    gap: 6px;
  }

  .dq-acc-grip {
    position: absolute;
    left: -13px;
    display: inline-flex;
    align-items: center;
    color: var(--tertiary);
    opacity: 0;
    transition: opacity 130ms ease;
  }

  .dq-acc-head:hover .dq-acc-grip {
    opacity: 0.65;
  }

  .dq-acc-name-pill {
    display: inline-flex;
    max-width: 240px;
    align-items: center;
    margin: 0 -5px;
    padding: 2px 5px;
    overflow: hidden;
    border: 0;
    border-radius: 5px;
    color: var(--text);
    background: transparent;
    font: inherit;
    font-size: 12.5px;
    font-weight: 500;
    text-overflow: ellipsis;
    white-space: nowrap;
    cursor: text;
    transition:
      background-color 120ms ease,
      color 120ms ease;
  }

  .dq-acc-name-pill.is-remark {
    font-weight: 600;
  }

  .dq-acc-name-pill:hover {
    background: var(--button-hover);
  }

  .dq-acc-name-static {
    overflow: hidden;
    font-weight: 600;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .dq-acc-edit-wrap {
    display: inline-grid;
    max-width: 240px;
    align-items: center;
    margin: 0 -5px;
  }

  .dq-acc-edit-sizer,
  .dq-acc-edit-input {
    grid-area: 1 / 1;
    min-width: 56px;
    max-width: 240px;
    box-sizing: border-box;
    padding: 1.5px 6px;
    font: inherit;
    font-size: 12.5px;
    font-weight: 550;
    line-height: 18px;
  }

  .dq-acc-edit-sizer {
    visibility: hidden;
    overflow: hidden;
    white-space: pre;
    pointer-events: none;
  }

  .dq-acc-edit-input {
    width: 100%;
    border: 1px solid var(--meter-fill);
    border-radius: 5px;
    outline: none;
    color: var(--text);
    background: var(--desk-subcard);
    box-shadow: 0 0 0 2px color-mix(in srgb, var(--meter-fill) 18%, transparent);
  }

  .dq-acc-edit-input::placeholder {
    color: var(--tertiary);
    font-weight: 450;
  }

  .dq-acc-meta {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    gap: 6px;
    margin-left: auto;
  }

  .dq-plan {
    display: inline-flex;
    height: 18px;
    flex-shrink: 0;
    align-items: center;
    padding: 0 6.5px;
    border-radius: 99px;
    color: var(--secondary);
    background: rgba(128, 128, 136, 0.13);
    font-size: 10.5px;
    font-weight: 500;
    line-height: 1;
  }

  .dq-act-dot {
    display: inline-block;
    width: 6px;
    height: 6px;
    flex-shrink: 0;
    border-radius: 50%;
    background: var(--meter-fill);
  }

  .dq-kv-tag {
    display: inline-flex;
    align-items: center;
    gap: 4.5px;
    padding: 2px 6.5px;
    border: 0;
    border-radius: 5px;
    color: var(--secondary);
    background: transparent;
    font: inherit;
    font-size: 11px;
    transition:
      color 120ms ease,
      background-color 120ms ease,
      opacity 120ms ease;
  }

  .dq-kv-btn {
    cursor: pointer;
  }

  .dq-kv-tag--tip:hover,
  .dq-kv-btn:hover,
  .dq-kv-btn--open {
    color: var(--text);
    background: var(--button-hover);
  }

  .dq-kv-tag b {
    color: var(--text);
    font-variant-numeric: tabular-nums;
    font-weight: 600;
  }

  .dq-kv-tag--zero {
    color: var(--tertiary);
    opacity: 0.72;
  }

  .dq-kv-tag--zero b {
    color: var(--tertiary);
    font-weight: 500;
  }

  .dq-kv-tag--zero:hover {
    opacity: 1;
  }

  .dq-ticket-ic {
    display: inline-flex;
    align-items: center;
    color: var(--meter-fill);
  }

  .dq-ticket-ic--zero {
    color: var(--tertiary);
  }

  .dq-ticket-ic--warning {
    color: var(--meter-warning);
  }

  .dq-ticket-ic--critical {
    color: var(--meter-critical);
  }

  .dq-kv-dot {
    width: 5px;
    height: 5px;
    border-radius: 50%;
    background: var(--meter-warning);
  }

  .dq-icon-btn,
  .dq-chev-pill {
    display: inline-grid;
    width: 20px;
    height: 20px;
    padding: 0;
    border: 0;
    border-radius: 5px;
    color: var(--tertiary);
    background: transparent;
    place-items: center;
    transition:
      color 120ms ease,
      background-color 120ms ease;
  }

  .dq-icon-btn {
    cursor: pointer;
  }

  .dq-icon-btn:hover,
  .dq-acc-head--exp:hover:not(:has(.dq-acc-stop:hover)) .dq-chev-pill {
    color: var(--text);
    background: var(--button-hover);
  }

  .dq-chev {
    display: inline-flex;
    transition: transform 200ms cubic-bezier(0.22, 1, 0.36, 1);
  }

  .dq-chev--open {
    transform: rotate(90deg);
  }

  .dq-err-row {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 6px 16px 10px;
    padding: 7px 10px;
    border: 1px solid var(--error-border);
    border-radius: 8px;
    color: var(--error);
    background: var(--error-bg);
    font-size: 11.5px;
  }

  .dq-err-row > span {
    min-width: 0;
    flex: 1;
  }

  .dq-err-actions {
    display: flex;
    flex-shrink: 0;
    gap: 5px;
  }

  .dq-ghost-btn {
    height: 23px;
    padding: 0 9px;
    border: 1px solid var(--separator);
    border-radius: 6px;
    color: var(--text);
    background: var(--desk-subcard);
    font-size: 11px;
    cursor: pointer;
  }

  .dq-ghost-btn:hover:not(:disabled) {
    background: var(--button-hover);
  }

  .dq-grid-50 {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    column-gap: 24px;
    row-gap: 10px;
    padding: 6px 16px 13px;
  }

  .dq-drawer {
    overflow: hidden;
    border-top: 1px solid var(--separator);
    background: var(--desk-drawer);
  }

  .dq-drawer-grid {
    padding: 11px 16px 13px;
  }

  .dq-qm-slot {
    min-width: 0;
  }

  .dq-qm-cell {
    position: relative;
    min-width: 0;
  }

  .dq-qm-grip {
    position: absolute;
    top: 2px;
    left: -13px;
    display: inline-flex;
    align-items: center;
    color: var(--tertiary);
    opacity: 0;
    cursor: grab;
    transition: opacity 130ms ease;
  }

  .dq-qm-cell--drag:hover .dq-qm-grip {
    opacity: 0.62;
  }

  .dq-empty-drop {
    grid-column: 1 / -1;
    display: grid;
    min-height: 38px;
    border: 1px dashed var(--separator);
    border-radius: 8px;
    color: var(--tertiary);
    font-size: 11px;
    place-items: center;
  }

  .dq-qm-cell :global(.metric) {
    gap: 5px;
    padding: 0;
  }

  .dq-qm-cell :global(.metric__heading) {
    min-height: 17px;
  }

  .dq-qm-cell :global(.metric__heading h2) {
    font-size: 12px;
    font-weight: 500;
  }

  .dq-qm-cell :global(.meter) {
    height: 4.5px;
  }

  .dq-qm-cell :global(.metric__reading) {
    min-height: 16px;
    font-size: 11px;
  }

  :global(.desk-win .reset-credits-detail) {
    z-index: 950;
    background: var(--desk-elevated);
    backdrop-filter: none;
  }

  :global(.desk-win[data-Reduced-motion] .dq-chev),
  :global(:root[data-reduced-motion] .dq-chev),
  :global(:root[data-reduced-motion] .dq-batch-chev) {
    transition: none;
  }
</style>
