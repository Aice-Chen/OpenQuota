<script lang="ts">
  import { onMount } from 'svelte';

  export interface SegmentedOption {
    value: string;
    label: string;
  }

  interface Props {
    options: ReadonlyArray<SegmentedOption>;
    value: string;
    onChange: (next: string) => void;
    ariaLabel?: string;
    role?: 'tablist' | 'group';
    surface?: 'subtle' | 'card';
    reducedMotion?: boolean;
  }

  let {
    options,
    value,
    onChange,
    ariaLabel,
    role = 'group',
    surface = 'subtle',
    reducedMotion = false,
  }: Props = $props();

  let rootEl = $state<HTMLDivElement>();
  let pillX = $state(0);
  let pillW = $state(0);
  let ready = $state(false);

  function syncPill() {
    if (!rootEl) {
      pillW = 0;
      return;
    }
    const activeBtn = rootEl.querySelector<HTMLElement>('button.on');
    if (activeBtn && activeBtn.offsetWidth > 0) {
      pillX = activeBtn.offsetLeft;
      pillW = activeBtn.offsetWidth;
      if (!ready) {
        requestAnimationFrame(() => {
          ready = true;
        });
      }
    } else {
      pillW = 0;
    }
  }

  $effect(() => {
    void value;
    void options;
    syncPill();
  });

  onMount(() => {
    syncPill();
    if (typeof ResizeObserver === 'undefined' || !rootEl) return;
    const ro = new ResizeObserver(() => syncPill());
    ro.observe(rootEl);
    return () => ro.disconnect();
  });
</script>

<div
  bind:this={rootEl}
  class="ui-seg"
  class:surface-card={surface === 'card'}
  class:has-pill={pillW > 0}
  {role}
  aria-label={ariaLabel}
>
  {#if pillW > 0}
    <i
      class="ui-seg-pill"
      class:no-anim={reducedMotion || !ready}
      style={`width:${pillW}px;transform:translateX(${pillX}px)`}
      aria-hidden="true"
    ></i>
  {/if}
  {#each options as opt (opt.value)}
    {@const active = opt.value === value}
    {#if role === 'tablist'}
      <button
        type="button"
        role="tab"
        class:on={active}
        aria-selected={active}
        onclick={() => !active && onChange(opt.value)}
      >
        {opt.label}
      </button>
    {:else}
      <button
        type="button"
        class:on={active}
        aria-pressed={active}
        onclick={() => !active && onChange(opt.value)}
      >
        {opt.label}
      </button>
    {/if}
  {/each}
</div>

<style>
  .ui-seg {
    position: relative;
    display: inline-flex;
    height: 26px;
    align-items: center;
    gap: 2px;
    padding: 2px;
    border-radius: 8px;
    background: var(--desk-seg-bg);
  }

  .ui-seg.surface-card {
    background: var(--desk-card);
  }

  .ui-seg-pill {
    position: absolute;
    top: 2px;
    bottom: 2px;
    left: 0;
    border-radius: 6px;
    background: var(--desk-elevated);
    box-shadow: 0 1px 2px rgba(0, 0, 0, 0.16);
    pointer-events: none;
    transition:
      transform 220ms cubic-bezier(0.22, 1, 0.36, 1),
      width 220ms cubic-bezier(0.22, 1, 0.36, 1);
  }

  .ui-seg-pill.no-anim {
    transition: none;
  }

  .ui-seg button {
    position: relative;
    z-index: 1;
    display: inline-flex;
    height: 22px;
    align-items: center;
    justify-content: center;
    padding: 0 9.5px;
    border: 0;
    border-radius: 6px;
    color: var(--secondary);
    background: transparent;
    font: inherit;
    font-size: 11.5px;
    line-height: 1;
    cursor: pointer;
    white-space: nowrap;
    transition: color 120ms ease;
  }

  .ui-seg button:hover {
    color: var(--text);
  }

  .ui-seg button.on {
    color: var(--text);
    font-weight: 600;
  }

  .ui-seg:not(.has-pill) button.on {
    background: var(--desk-elevated);
    box-shadow: 0 1px 2px rgba(0, 0, 0, 0.16);
  }
</style>
