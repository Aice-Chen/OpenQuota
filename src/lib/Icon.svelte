<script lang="ts">
  type IconName =
    | 'about'
    | 'alert-circle'
    | 'app-window'
    | 'auto-height'
    | 'back'
    | 'check'
    | 'clear-filled'
    | 'close'
    | 'chevron-down'
    | 'chevron-left'
    | 'chevron-up'
    | 'chevron-right'
    | 'download'
    | 'folder'
    | 'gear'
    | 'flame-filled'
    | 'grip-dots'
    | 'grip-lines'
    | 'layers'
    | 'lock'
    | 'minihub'
    | 'nav-capacity'
    | 'nav-quotas'
    | 'nav-usage'
    | 'expand-panel'
    | 'pin'
    | 'pin-filled'
    | 'plus'
    | 'external-link'
    | 'eye'
    | 'eye-off'
    | 'edit'
    | 'power'
    | 'refresh'
    | 'reset'
    | 'share'
    | 'sliders'
    | 'star'
    | 'star-filled'
    | 'ticket'
    | 'trash'
    | 'trend-down'
    | 'trend-flat'
    | 'trend-up'
    | 'warning'
    | 'win-max'
    | 'win-min'
    | 'win-restore';

  interface Props {
    name: IconName;
    size?: number;
    strokeWidth?: number;
  }

  let { name, size = 16, strokeWidth = 1.8 }: Props = $props();
</script>

<svg
  class="symbol-icon"
  width={size}
  height={size}
  viewBox="0 0 24 24"
  fill="none"
  stroke="currentColor"
  stroke-width={strokeWidth}
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"
>
  {#if name === 'back'}
    <path d="m14.5 5-7 7 7 7" />
  {:else if name === 'chevron-left'}
    <path d="m14.5 5-7 7 7 7" />
  {:else if name === 'chevron-right'}
    <path d="m9.5 5 7 7-7 7" />
  {:else if name === 'folder'}
    <path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7Z" />
  {:else if name === 'chevron-down'}
    <path d="m6 9 6 6 6-6" />
  {:else if name === 'chevron-up'}
    <path d="m6 15 6-6 6 6" />
  {:else if name === 'reset'}
    <path d="M4 4v6h6" /><path d="M5.6 16.5a8 8 0 1 0 .6-9.5L4 10" />
  {:else if name === 'refresh'}
    <path d="M20 7v5h-5" /><path d="M4 17v-5h5" /><path
      d="M6.1 8a7 7 0 0 1 11.4-1L20 12M4 12l2.5 5a7 7 0 0 0 11.4-1"
    />
  {:else if name === 'sliders'}
    <path d="M4 7h5M15 7h5M4 17h9M17 17h3" /><circle cx="12" cy="7" r="3" /><circle
      cx="15"
      cy="17"
      r="2"
    />
  {:else if name === 'gear'}
    <circle cx="12" cy="12" r="3" /><path
      d="M19.4 15a1.7 1.7 0 0 0 .3 1.9l.1.1-2.8 2.8-.1-.1a1.7 1.7 0 0 0-1.9-.3 1.7 1.7 0 0 0-1 1.6v.2h-4V21a1.7 1.7 0 0 0-1-1.6 1.7 1.7 0 0 0-1.9.3l-.1.1L4.2 17l.1-.1a1.7 1.7 0 0 0 .3-1.9A1.7 1.7 0 0 0 3 14H2.8v-4H3a1.7 1.7 0 0 0 1.6-1 1.7 1.7 0 0 0-.3-1.9L4.2 7 7 4.2l.1.1a1.7 1.7 0 0 0 1.9.3A1.7 1.7 0 0 0 10 3V2.8h4V3a1.7 1.7 0 0 0 1 1.6 1.7 1.7 0 0 0 1.9-.3l.1-.1L19.8 7l-.1.1a1.7 1.7 0 0 0-.3 1.9 1.7 1.7 0 0 0 1.6 1h.2v4H21a1.7 1.7 0 0 0-1.6 1Z"
    />
  {:else if name === 'share'}
    <path d="M12 3v12M8 7l4-4 4 4" /><path d="M6 11H4v9h16v-9h-2" />
  {:else if name === 'external-link'}
    <path d="M14 5h5v5" /><path d="m19 5-8 8" /><path d="M17 13v6H5V7h6" />
  {:else if name === 'edit'}
    <path d="M4 20h4l11-11-4-4L4 16v4Z" /><path d="m13.5 6.5 4 4" />
  {:else if name === 'eye'}
    <path d="M2.5 12s3.5-6 9.5-6 9.5 6 9.5 6-3.5 6-9.5 6-9.5-6-9.5-6Z" /><circle
      cx="12"
      cy="12"
      r="2.5"
    />
  {:else if name === 'eye-off'}
    <path d="m3 3 18 18" /><path
      d="M10.6 6.2A10 10 0 0 1 12 6c6 0 9.5 6 9.5 6a16 16 0 0 1-2.1 2.8M6.1 6.1C3.8 7.7 2.5 12 2.5 12s3.5 6 9.5 6a9.7 9.7 0 0 0 4-.9"
    /><path d="M9.9 9.9a3 3 0 0 0 4.2 4.2" />
  {:else if name === 'lock'}
    <rect x="5" y="10" width="14" height="10" rx="2" /><path d="M8 10V7a4 4 0 0 1 8 0v3" />
  {:else if name === 'minihub'}
    <rect x="2.5" y="6.5" width="19" height="11" rx="5.5" /><circle
      cx="8.5"
      cy="12"
      r="2.2"
    /><circle cx="15.5" cy="12" r="2.2" />
  {:else if name === 'app-window'}
    <rect x="3" y="4" width="18" height="16" rx="3" /><path d="M3 9.5h18" /><path
      d="M7 6.8h.01M10 6.8h.01"
    />
  {:else if name === 'nav-quotas'}
    <rect x="3.5" y="3.5" width="7" height="7" rx="1.8" /><rect
      x="13.5"
      y="3.5"
      width="7"
      height="7"
      rx="1.8"
    /><rect x="3.5" y="13.5" width="7" height="7" rx="1.8" /><rect
      x="13.5"
      y="13.5"
      width="7"
      height="7"
      rx="1.8"
    />
  {:else if name === 'nav-usage'}
    <path d="M4 19h16M8 15v-4M12 15V7M16 15v-6" />
  {:else if name === 'nav-capacity'}
    <path d="M4.2 17.5a9 9 0 1 1 15.6 0" /><circle cx="12" cy="14" r="2" /><path
      d="m13.5 12.5 3.3-3.3"
    />
  {:else if name === 'download'}
    <path d="M12 3.5v11M7.5 10.5 12 15l4.5-4.5M4.5 19.5h15" />
  {:else if name === 'plus'}
    <path d="M12 5v14M5 12h14" />
  {:else if name === 'trash'}
    <path d="M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13" />
  {:else if name === 'trend-down'}
    <path d="m6 7 12 10M18 9v8h-8" />
  {:else if name === 'trend-up'}
    <path d="m6 17 12-10M10 7h8v8" />
  {:else if name === 'trend-flat'}
    <path d="M5 12h14" />
  {:else if name === 'win-min'}
    <path d="M4 12h16" />
  {:else if name === 'win-max'}
    <rect x="4.5" y="4.5" width="15" height="15" rx="2" />
  {:else if name === 'win-restore'}
    <rect x="4" y="7" width="13" height="13" rx="1.8" /><path
      d="M7 7V5.5A1.5 1.5 0 0 1 8.5 4h10A1.5 1.5 0 0 1 20 5.5v10a1.5 1.5 0 0 1-1.5 1.5H17"
    />
  {:else if name === 'expand-panel'}
    <path d="M15 4h5v5M9 20H4v-5M20 4l-6.2 6.2M4 20l6.2-6.2" />
  {:else if name === 'pin'}
    <path d="M9 3h6v4.2c0 1.7.7 3.1 2 4.3V13H7v-1.5c1.3-1.2 2-2.6 2-4.3V3Z" /><path d="M12 13v8" />
  {:else if name === 'pin-filled'}
    <path
      d="M8 2h8v5.2c0 1.5.7 2.8 2 3.8a1 1 0 0 1-.6 1.8H6.6A1 1 0 0 1 6 11c1.3-1 2-2.3 2-3.8V2Z"
      fill="currentColor"
      stroke="none"
    /><path d="M12 13v9" />
  {:else if name === 'about'}
    <circle cx="12" cy="12" r="9" /><path d="M12 11v6" /><path d="M12 7h.01" />
  {:else if name === 'auto-height'}
    <path d="M5 3.5h14M5 20.5h14" /><path
      d="M12 7.5v9M9.5 10 12 7.5 14.5 10M9.5 14 12 16.5 14.5 14"
    />
  {:else if name === 'alert-circle'}
    <circle cx="12" cy="12" r="9" /><path d="M12 8v4.5" /><path d="M12 16h.01" />
  {:else if name === 'power'}
    <path d="M12 2v10" /><path d="M7.1 5.4a8 8 0 1 0 9.8 0" />
  {:else if name === 'check'}
    <path d="m5 12 4 4L19 6" />
  {:else if name === 'clear-filled'}
    <circle cx="12" cy="12" r="9" fill="currentColor" stroke="none" /><path
      d="m9 9 6 6m0-6-6 6"
      stroke="var(--tray)"
      stroke-width="2"
    />
  {:else if name === 'close'}
    <path d="M6.5 6.5 17.5 17.5M17.5 6.5 6.5 17.5" />
  {:else if name === 'warning'}
    <path d="M12 3 2.8 20h18.4Z" /><path d="M12 9v4" /><path d="M12 17h.01" />
  {:else if name === 'flame-filled'}
    <path
      fill="currentColor"
      stroke="none"
      d="M13.7 2.3c.5 3.4-1 5-2.5 6.5-1.2 1.2-2.3 2.3-2.3 4.2 0 1.2.5 2.2 1.4 2.9-.1-1.9.8-3.4 2.3-4.7.2 1.7 1.2 2.8 2.1 3.8.8.9 1.4 1.8 1.4 3 0 2.2-1.8 4-4.1 4-4.5 0-8.1-3.5-8.1-7.8 0-3.7 2.1-6.2 4.4-8.4-.1 2.1.7 3.4 1.7 4.2.2-3.8 1.9-6.2 3.7-7.7Z"
    />
  {:else if name === 'grip-lines'}
    <path d="M7 8h10M7 12h10M7 16h10" />
  {:else if name === 'grip-dots'}
    <g fill="currentColor" stroke="none">
      <circle cx="9" cy="7" r="1.2" /><circle cx="15" cy="7" r="1.2" />
      <circle cx="9" cy="12" r="1.2" /><circle cx="15" cy="12" r="1.2" />
      <circle cx="9" cy="17" r="1.2" /><circle cx="15" cy="17" r="1.2" />
    </g>
  {:else if name === 'layers'}
    <path d="m12 3 9 4.5-9 4.5-9-4.5L12 3Z" /><path d="m3 12 9 4.5 9-4.5" /><path
      d="m3 16.5 9 4.5 9-4.5"
    />
  {:else if name === 'ticket'}
    <path
      d="M2.5 8.5a1.5 1.5 0 0 1 1.5-1.5h16a1.5 1.5 0 0 1 1.5 1.5v1.6a2 2 0 0 0 0 3.8v1.6a1.5 1.5 0 0 1-1.5 1.5H4a1.5 1.5 0 0 1-1.5-1.5v-1.6a2 2 0 0 0 0-3.8V8.5Z"
    /><path d="M14.5 7.5v9" stroke-dasharray="2 2" />
  {:else if name === 'star' || name === 'star-filled'}
    <path
      d="m12 3 2.8 5.7 6.2.9-4.5 4.4 1.1 6.2-5.6-2.9-5.6 2.9 1.1-6.2L3 9.6l6.2-.9Z"
      fill={name === 'star-filled' ? 'currentColor' : 'none'}
    />
  {/if}
</svg>

<style>
  .symbol-icon {
    display: block;
    flex: 0 0 auto;
    pointer-events: none;
  }
</style>
