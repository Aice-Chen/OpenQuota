<script lang="ts">
  import Icon from '../Icon.svelte';
  import { t, translateBackendText, translateLinkLabel } from '../i18n.svelte';
  import type { ProviderCatalogIndex } from '../metrics';
  import ProviderIcon from '../ProviderIcon.svelte';
  import QuotaMetric from '../QuotaMetric.svelte';
  import type { AppSettings, UsageViewState } from '../types';
  import { buildQuotaSections, type DashboardTooltipData } from './dashboardHelpers';

  interface Props {
    viewState: UsageViewState;
    catalog: ProviderCatalogIndex;
    settings: AppSettings;
    now: number;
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
    onToggleUsageDisplay,
    onToggleResetDisplay,
    onOpenProviderLink,
    onRefreshAccount,
    onNavigateServices,
    onHoverTip,
    onLeaveTip,
  }: Props = $props();

  let expandedAccounts = $state<Record<string, boolean>>({});

  const sections = $derived(buildQuotaSections(settings, catalog, viewState, now));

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
</script>

{#if sections.length === 0}
  <div class="dq-empty card">
    <span>{t('desk.quotas.empty')}</span>
    <button type="button" class="dq-ghost-btn" onclick={() => onNavigateServices()}>
      {t('desk.nav.services')}
    </button>
  </div>
{:else}
  {#each sections as fam (fam.familyId)}
    {@const singleAcc = fam.accounts.length === 1}
    {@const expandableIds = fam.accounts
      .filter((a) => a.secondaryBars.length > 0)
      .map((a) => a.accountId)}
    {@const allOpen =
      expandableIds.length > 0 && expandableIds.every((id) => Boolean(expandedAccounts[id]))}

    {#if singleAcc}
      {@const acc = fam.accounts[0]}
      {@const hasSub = acc.secondaryBars.length > 0}
      {@const open = hasSub && Boolean(expandedAccounts[acc.accountId])}
      <section class="dq-fam" data-family-id={fam.familyId}>
        <header class="dq-fam-h">
          <ProviderIcon providerId={fam.familyId} size={15} />
          <span class="dq-fam-nm">{fam.familyName}</span>
          {#if acc.plan}
            <span class="dq-plan">{acc.plan}</span>
          {/if}
          {#if acc.activeAccount}
            <i class="dq-act-dot" aria-hidden="true"></i>
          {/if}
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
            {#each acc.kvs as kv (kv.id)}
              <span
                class="dq-kv-tag"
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
            {#if hasSub}
              <button
                type="button"
                class="dq-chev-pill"
                aria-expanded={open}
                aria-label={fam.familyName}
                onclick={() => toggleAccount(acc.accountId)}
              >
                <span class="dq-chev" class:dq-chev--open={open}>
                  <Icon name="chevron-right" size={11} strokeWidth={2.2} />
                </span>
              </button>
            {/if}
          </div>
        </header>

        <div class="dq-card">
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

          {#if acc.primaryBars.length > 0}
            <div class="dq-grid-50 dq-grid-50--single">
              {#each acc.primaryBars as item (item.id)}
                <div class="dq-qm-cell">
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
              {/each}
            </div>
          {/if}

          {#if open}
            <div class="dq-drawer dq-grid-50">
              {#each acc.secondaryBars as item (item.id)}
                <div class="dq-qm-cell">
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
              {/each}
            </div>
          {/if}
        </div>
      </section>
    {:else}
      <section class="dq-fam" data-family-id={fam.familyId}>
        <header class="dq-fam-h">
          <ProviderIcon providerId={fam.familyId} size={15} />
          <span class="dq-fam-nm">{fam.familyName}</span>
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
            {#if expandableIds.length > 0}
              <button
                type="button"
                class="dq-icon-btn"
                aria-expanded={allOpen}
                aria-label={fam.familyName}
                onclick={() => toggleFamily(expandableIds)}
              >
                <Icon name={allOpen ? 'chevron-up' : 'chevron-down'} size={12} strokeWidth={2.2} />
              </button>
            {/if}
          </div>
        </header>

        <div class="dq-card">
          {#each fam.accounts as acc (acc.accountId)}
            {@const hasSub = acc.secondaryBars.length > 0}
            {@const open = hasSub && Boolean(expandedAccounts[acc.accountId])}
            <div class="dq-acc">
              <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
              <div
                class="dq-acc-head"
                class:dq-acc-head--exp={hasSub}
                role={hasSub ? 'button' : undefined}
                tabindex={hasSub ? 0 : undefined}
                aria-expanded={hasSub ? open : undefined}
                onclick={(e) => {
                  if (!hasSub) return;
                  if (e.target instanceof Element && e.target.closest('.dq-kv-tag')) return;
                  toggleAccount(acc.accountId);
                }}
                onkeydown={(e) => {
                  if (hasSub && (e.key === 'Enter' || e.key === ' ')) {
                    e.preventDefault();
                    toggleAccount(acc.accountId);
                  }
                }}
              >
                <strong>{acc.accountName}</strong>
                {#if acc.plan}
                  <span class="dq-plan">{acc.plan}</span>
                {/if}
                {#if acc.activeAccount}
                  <i class="dq-act-dot" aria-hidden="true"></i>
                {/if}
                <div class="dq-acc-meta">
                  {#each acc.kvs as kv (kv.id)}
                    <span
                      class="dq-kv-tag"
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
                  {#if hasSub}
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

              {#if acc.primaryBars.length > 0}
                <div class="dq-grid-50">
                  {#each acc.primaryBars as item (item.id)}
                    <div class="dq-qm-cell">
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
                  {/each}
                </div>
              {/if}

              {#if open}
                <div class="dq-drawer dq-grid-50">
                  {#each acc.secondaryBars as item (item.id)}
                    <div class="dq-qm-cell">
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
                  {/each}
                </div>
              {/if}
            </div>
          {/each}
        </div>
      </section>
    {/if}
  {/each}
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
    padding: 0 3px;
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
  }

  .dq-lnk:hover {
    color: var(--text);
    background: var(--button-hover);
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
    min-height: 30px;
    align-items: center;
    gap: 7px;
    padding: 9px 16px 3px;
    font-size: 12.5px;
  }

  .dq-acc-head--exp {
    cursor: pointer;
  }

  .dq-acc-meta {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-left: auto;
  }

  .dq-plan {
    display: inline-flex;
    height: 17px;
    flex-shrink: 0;
    align-items: center;
    padding: 0 6px;
    border-radius: 99px;
    color: var(--secondary);
    background: rgba(128, 128, 136, 0.13);
    font-size: 10.5px;
    font-weight: 500;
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
    padding: 1.5px 6px;
    border-radius: 5px;
    color: var(--secondary);
    font-size: 11px;
  }

  .dq-kv-tag--tip:hover {
    color: var(--text);
    background: var(--button-hover);
  }

  .dq-kv-tag b {
    color: var(--text);
    font-weight: 600;
  }

  .dq-kv-dot {
    width: 5px;
    height: 5px;
    border-radius: 50%;
    background: var(--meter-warning);
  }

  .dq-chev-pill {
    display: inline-flex;
    height: 20px;
    align-items: center;
    padding: 0 5px;
    border: 0;
    border-radius: 5px;
    color: var(--tertiary);
    background: transparent;
    cursor: pointer;
  }

  .dq-chev-pill:hover {
    color: var(--text);
    background: var(--button-hover);
  }

  .dq-chev {
    display: inline-grid;
    transition: transform 130ms ease;
  }

  .dq-chev--open {
    transform: rotate(90deg);
  }

  .dq-icon-btn {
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

  .dq-icon-btn:hover {
    color: var(--text);
    background: var(--button-hover);
  }

  .dq-grid-50 {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
    column-gap: 28px;
    row-gap: 10px;
    padding: 6px 16px 12px;
  }

  .dq-grid-50--single {
    padding-top: 11px;
  }

  .dq-qm-cell {
    min-width: 0;
  }

  .dq-qm-cell :global(.metric) {
    padding: 0;
  }

  .dq-drawer {
    padding: 10px 16px 12px;
    border-top: 1px dashed var(--separator);
    background: var(--desk-drawer);
  }

  .dq-err-row {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 6px 16px;
    padding: 7px 10px;
    border: 1px solid var(--error-border);
    border-radius: 8px;
    color: var(--error);
    background: var(--error-bg);
    font-size: 11.5px;
  }

  .dq-err-actions {
    display: flex;
    gap: 6px;
    margin-left: auto;
  }

  .dq-ghost-btn {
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

  .dq-ghost-btn:hover:not(:disabled) {
    color: var(--text);
    background: var(--button-hover);
  }
</style>
