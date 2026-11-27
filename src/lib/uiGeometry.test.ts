import { describe, expect, it } from 'vitest';
import baseCss from '../styles/base.css?raw';
import layoutCss from '../styles/layout.css?raw';
import componentCss from '../styles/components.css?raw';
import tokensCss from '../styles/tokens.css?raw';
import tauriConfigSource from '../../src-tauri/tauri.conf.json?raw';
import { coLocatedComponentCss } from './uiStyleSources';

const css = `${layoutCss}\n${componentCss}\n${coLocatedComponentCss}`;

const tauriConfig = JSON.parse(tauriConfigSource) as {
  app: {
    windows: Array<{
      width: number;
      height: number;
      minHeight: number;
      minWidth: number;
      maxWidth: number;
      resizable: boolean;
    }>;
  };
};

describe('popover geometry contract', () => {
  it('keeps system resize borders locked and exposes only the native vertical grip', () => {
    expect(tauriConfig.app.windows[0]).toMatchObject({
      width: 320,
      height: 800,
      minWidth: 320,
      maxWidth: 520,
      minHeight: 240,
      resizable: false,
    });
    expect(css).toMatch(/\.panel-resize-dragger\s*{[^}]*height: 10px;[^}]*cursor: ns-resize;/s);
    expect(css).toMatch(/\.panel-resize-dragger::after\s*{[^}]*width: 36px;[^}]*height: 4px;/s);
  });

  it('lets the webview shrink below its nominal width without creating horizontal focus scroll', () => {
    expect(componentCss).toMatch(
      /html,\s*body,\s*#app,\s*\.popover\s*{[^}]*width: 100%;[^}]*min-width: 0;[^}]*max-width: var\(--panel-width, 320px\);/s,
    );
    expect(css).not.toMatch(/\.popover\s*{[^}]*\n\s*width: 320px;/s);
    expect(css).not.toMatch(/max-width:\s*320px\s*;/);
  });

  it('keeps regular-density spacing and chrome dimensions', () => {
    expect(css).toMatch(/\.content\s*{[^}]*padding: 8px 14px 12px;/s);
    expect(css).toMatch(/\.content\s*{[^}]*overflow-y: auto;[^}]*scrollbar-width: none;/s);
    expect(css).toMatch(/\.content::-webkit-scrollbar\s*{[^}]*width: 0;[^}]*height: 0;/s);
    expect(css).toMatch(/\.provider-card\s*{[^}]*border-radius: 12px;/s);
    expect(css).not.toContain('.provider-card--pending');
    expect(css).toMatch(
      /\.provider-warning::after,[\s\S]*right: 0;[\s\S]*left: auto;[\s\S]*transform-origin: top right;/,
    );
    expect(css).toMatch(
      /\.total-card__info::after,[\s\S]*right: auto;[\s\S]*left: 0;[\s\S]*transform-origin: top left;/,
    );
    expect(css).toContain('max-width: min(190px, calc(100vw - 24px))');
    expect(css).toMatch(/\.metric\s*{[^}]*padding: 7px 9px;/s);
    expect(css).toMatch(/\.meter\s*{[^}]*height: 5px;/s);
    expect(css).toMatch(/\.app-top-bar\s*{[^}]*min-height: 44px;/s);
    expect(css).toMatch(/\.footer\s*{[^}]*min-height: 48px;/s);
    expect(css).toMatch(/\.header-expand-toggle\s*{[^}]*width: 24px;[^}]*height: 18px;/s);
  });

  it('uses spring sliding indicator on account capsules and suppresses dark chrome smudge in light mode', () => {
    expect(css).toMatch(
      /\.account-capsules__selection\s*{[^}]*transition:\s*transform var\(--motion-spring\);/s,
    );
    expect(css).toMatch(
      /\.footer\s*{[^}]*background:\s*var\(--tray\);[^}]*box-shadow:\s*var\(--chrome-edge-shadow-bottom\);/s,
    );
    expect(tokensCss).toMatch(
      /:root\[data-theme='light'\]\s*{[^}]*--chrome-edge-shadow-top:\s*none;[^}]*--chrome-edge-shadow-bottom:\s*none;/s,
    );
    expect(componentCss).toMatch(
      /\.metric__heading\s*{[^}]*min-height:\s*18px;[^}]*align-items:\s*center;/s,
    );
    expect(css).toMatch(/\.metric__heading \.pace-warning\s*{[^}]*line-height:\s*16px;/s);
  });

  it('defines unified 3-level semantic alert tokens and callout/inline-alert containers', () => {
    expect(tokensCss).toContain('--info:');
    expect(tokensCss).toContain('--info-bg:');
    expect(tokensCss).toContain('--info-border:');
    expect(tokensCss).toContain('--warning-border:');
    expect(tokensCss).toContain('--error-border:');
    expect(componentCss).toMatch(
      /\.ui-callout--info\s*{[^}]*border-color:\s*var\(--info-border\);/s,
    );
    expect(componentCss).toMatch(
      /\.ui-callout--warning\s*{[^}]*border-color:\s*var\(--warning-border\);/s,
    );
    expect(componentCss).toMatch(
      /\.ui-callout--error\s*{[^}]*border-color:\s*var\(--error-border\);/s,
    );
    expect(componentCss).toMatch(
      /\.ui-inline-alert--error\s*{[^}]*border-color:\s*var\(--error-border\);/s,
    );
  });

  it('shows the provider focus ring only when keyboard focus should be visible', () => {
    expect(css).toMatch(
      /\.provider-section:focus-visible\s*{[^}]*outline: 2px solid var\(--meter-fill\);[^}]*outline-offset: 2px;/s,
    );
    expect(css).not.toMatch(/\.provider-section:focus\s*{/);
  });

  it('keeps shared rules below component-owned styles regardless of bundle order', () => {
    expect(tokensCss).toContain('@layer tokens, base, shared;');
    expect(baseCss).toContain('@layer base');
    expect(layoutCss).toContain('@layer shared');
    expect(componentCss).toContain('@layer shared');
    expect(coLocatedComponentCss).not.toContain('@layer shared');
  });

  it('keeps reorder handles reachable on touch and hybrid-pointer devices', () => {
    expect(css).toContain('@media (hover: none), (pointer: coarse), (any-pointer: coarse)');
    expect(css).toMatch(/\.metric-reorder-handle\s*{[^}]*width: 44px;[^}]*height: 44px;/s);
    expect(css).toMatch(
      /\.drag-grip::after,[\s\S]*\.reorder-grip::after\s*{[^}]*width: 44px;[^}]*height: 44px;/,
    );
  });

  it('keeps compact rows aligned and compact controls genuinely dense', () => {
    expect(css).toMatch(/:root\[data-density='compact'\] \.usage-row\s*{[^}]*padding: 3px 8px;/s);
    expect(css).toMatch(/:root\[data-density='compact'\] \.trend-row\s*{[^}]*padding: 5px 8px;/s);
    expect(css).toMatch(
      /:root\[data-density='compact'\] \.total-spend-section \+ \.provider-reorder-shell\s*{[^}]*margin-top: 8px;[^}]*margin-bottom: 0;/s,
    );
    expect(css).toMatch(
      /:root\[data-density='compact'\] \.select-menu__trigger\s*{[^}]*min-height: 26px;/s,
    );
    expect(css).toMatch(
      /:root\[data-density='compact'\] \.screen-cross-link\s*{[^}]*min-height: 42px;/s,
    );
    expect(css).toMatch(
      /:root\[data-density='compact'\] \.spend-ring\s*{[^}]*width: 82px;[^}]*height: 82px;/s,
    );
  });

  it('keeps drag depth on painted surfaces instead of darkening transparent headers', () => {
    const layerRule = css.match(/\.pointer-reorder-layer\s*{([^}]*)}/s)?.[1] ?? '';
    const liftRule = css.match(/\.pointer-reorder-lift\s*{([^}]*)}/s)?.[1] ?? '';
    expect(layerRule).toContain('position: fixed');
    expect(layerRule).toContain('inset: 0');
    expect(layerRule).toContain('isolation: isolate');
    expect(liftRule).toContain('position: absolute');
    expect(liftRule).toContain('color: var(--text)');
    expect(liftRule).toContain('opacity: 1');
    expect(liftRule).not.toContain('box-shadow');
    expect(css).toMatch(
      /\.pointer-reorder-lift\.provider-section > \.provider-card,[\s\S]*box-shadow: 0 8px 28px rgba\(0, 0, 0, 0\.18\);/,
    );
  });
});
