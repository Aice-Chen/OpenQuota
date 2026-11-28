import { cleanup, fireEvent, render, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ProviderCatalogIndex } from './metrics';
import { i18n, translateBackendText } from './i18n.svelte';
import {
  resolveAccountCapsuleLabel,
  selectDisplayedAccountId,
  type AccountCapsuleInfo,
} from './multiAccount';
import { withAccountName, withProviderName } from './providerNames';
import ProviderAccountsSection from './ProviderAccountsSection.svelte';
import Dashboard from './Dashboard.svelte';
import { settingsState } from '../test/appFixtures';
import type { BootstrapState, ProviderCatalog, UsageViewState } from './types';

const backendMocks = vi.hoisted(() => ({
  addProviderAccount: vi.fn(),
  pickAccountFolder: vi.fn(),
  removeProviderAccount: vi.fn(),
}));

vi.mock('./backend', async () => {
  const actual = await vi.importActual<typeof import('./backend')>('./backend');
  return {
    ...actual,
    addProviderAccount: backendMocks.addProviderAccount,
    pickAccountFolder: backendMocks.pickAccountFolder,
    removeProviderAccount: backendMocks.removeProviderAccount,
  };
});

function sampleCatalog(): ProviderCatalog {
  return {
    providers: [
      {
        id: 'antigravity',
        displayName: 'Antigravity',
        shortName: 'A',
        fallbackEnabled: false,
        dynamicQuotas: true,
        localUsageSourceNote: null,
        links: [],
        metrics: [],
      },
      {
        id: 'antigravity@1234abcd',
        displayName: 'Antigravity',
        shortName: 'A',
        fallbackEnabled: false,
        dynamicQuotas: true,
        localUsageSourceNote: null,
        links: [],
        metrics: [],
      },
    ],
    apiKeyProviderIds: [],
    multiAccountProviderIds: ['antigravity'],
    removableProviderIds: ['antigravity@1234abcd'],
  };
}

describe('M3 multi-account catalog capabilities and UI', () => {
  afterEach(() => {
    cleanup();
  });

  beforeEach(() => {
    backendMocks.addProviderAccount.mockReset();
    backendMocks.pickAccountFolder.mockReset();
    backendMocks.removeProviderAccount.mockReset();
    i18n.setPreference('en');
  });

  it('picks a Cage profile folder in plain text when folderImportProviderIds includes the provider', async () => {
    const claudeCatalog: ProviderCatalog = {
      providers: [
        {
          id: 'claude',
          displayName: 'Claude',
          shortName: 'Cl',
          fallbackEnabled: true,
          dynamicQuotas: true,
          localUsageSourceNote: null,
          links: [],
          metrics: [],
        },
      ],
      apiKeyProviderIds: [],
      multiAccountProviderIds: ['claude'],
      folderImportProviderIds: ['claude'],
      removableProviderIds: [],
    };
    const index = new ProviderCatalogIndex(claudeCatalog);
    expect(index.supportsFolderImport('claude')).toBe(true);

    backendMocks.pickAccountFolder.mockResolvedValue('E:\\CageData\\Japan11');
    const fakeBootstrap = {
      catalog: claudeCatalog,
      usage: { providers: {} },
      settings: {} as BootstrapState['settings'],
    } as BootstrapState;
    backendMocks.addProviderAccount.mockResolvedValue(fakeBootstrap);

    const { getByRole, getByLabelText } = render(ProviderAccountsSection, {
      providerId: 'claude',
      providerName: 'Claude',
      canAddAccount: true,
      canRemoveAccount: false,
      catalog: index,
    });

    await fireEvent.click(getByRole('button', { name: 'Add' }));
    await fireEvent.click(getByRole('button', { name: 'Choose Cage Folder…' }));

    await waitFor(() => {
      const input = getByLabelText('Claude account credential') as HTMLInputElement;
      expect(input.value).toBe('E:\\CageData\\Japan11');
      expect(input.type).toBe('text');
    });

    await fireEvent.click(getByRole('button', { name: 'Add Account' }));
    await waitFor(() => {
      expect(backendMocks.addProviderAccount).toHaveBeenCalledWith(
        'claude',
        null,
        'E:\\CageData\\Japan11',
      );
    });
  });

  it('indexes multiAccountProviderIds and removableProviderIds without hardcoding', () => {
    const index = new ProviderCatalogIndex(sampleCatalog());
    expect(index.supportsMultiAccount('antigravity')).toBe(true);
    expect(index.isRemovable('antigravity')).toBe(false);
    expect(index.supportsMultiAccount('antigravity@1234abcd')).toBe(false);
    expect(index.isRemovable('antigravity@1234abcd')).toBe(true);
  });

  it('imports current sign-in or pasted credentials and invokes onAccountAdded', async () => {
    const fakeBootstrap = {
      catalog: sampleCatalog(),
      usage: { providers: {} },
      settings: {} as BootstrapState['settings'],
    } as BootstrapState;
    backendMocks.addProviderAccount.mockResolvedValue(fakeBootstrap);
    const onAccountAdded = vi.fn();

    const { getByRole, getByPlaceholderText } = render(ProviderAccountsSection, {
      providerId: 'antigravity',
      providerName: 'Antigravity',
      canAddAccount: true,
      canRemoveAccount: false,
      onAccountAdded,
    });

    await fireEvent.click(getByRole('button', { name: 'Add' }));
    await fireEvent.input(getByPlaceholderText('e.g. Work or Personal'), {
      target: { value: 'Work' },
    });
    await fireEvent.click(getByRole('button', { name: 'Import Current Sign-In' }));

    await waitFor(() => {
      expect(backendMocks.addProviderAccount).toHaveBeenCalledWith('antigravity', 'Work', null);
      expect(onAccountAdded).toHaveBeenCalledWith(fakeBootstrap);
    });
  });

  it('confirms before removing an added account card and invokes onAccountRemoved', async () => {
    const fakeBootstrap = {
      catalog: {
        ...sampleCatalog(),
        providers: [sampleCatalog().providers[0]],
        removableProviderIds: [],
      },
      usage: { providers: {} },
      settings: {} as BootstrapState['settings'],
    } as BootstrapState;
    backendMocks.removeProviderAccount.mockResolvedValue(fakeBootstrap);
    const onAccountRemoved = vi.fn();

    const { getByRole, getAllByRole } = render(ProviderAccountsSection, {
      providerId: 'antigravity@1234abcd',
      providerName: 'Work',
      canAddAccount: false,
      canRemoveAccount: true,
      onAccountRemoved,
    });

    await fireEvent.click(getByRole('button', { name: 'Remove Account' }));
    expect(backendMocks.removeProviderAccount).not.toHaveBeenCalled();

    const buttons = getAllByRole('button', { name: 'Remove Account' });
    await fireEvent.click(buttons[buttons.length - 1]);

    await waitFor(() => {
      expect(backendMocks.removeProviderAccount).toHaveBeenCalledWith('antigravity@1234abcd');
      expect(onAccountRemoved).toHaveBeenCalledWith(fakeBootstrap, 'antigravity@1234abcd');
    });
  });

  it('translates M3 multi-account backend errors in zh-CN', () => {
    i18n.setPreference('zhCn');
    expect(
      translateBackendText(
        'That account is already added. Sign in to another account first or paste different credentials.',
      ),
    ).toContain('已添加');
    expect(
      translateBackendText(
        'The pasted credential is invalid. Paste a Google refresh token (1//...) or valid Antigravity credential JSON.',
      ),
    ).toContain('凭据格式无效');
  });

  it('selects displayed account by first, active, or lowest non-exhausted quota', () => {
    const capsules: AccountCapsuleInfo[] = [
      {
        id: 'codex',
        label: 'Exhausted #1',
        remainingPercent: 0,
        activeAccount: false,
        hasError: false,
        refreshing: false,
        earliestResetMs: 2000,
      },
      {
        id: 'codex@11111111',
        label: 'Backup #2',
        remainingPercent: 42,
        activeAccount: false,
        hasError: false,
        refreshing: false,
        earliestResetMs: 3000,
      },
      {
        id: 'codex@22222222',
        label: 'Active #3',
        remainingPercent: 85,
        activeAccount: true,
        hasError: false,
        refreshing: false,
        earliestResetMs: 4000,
      },
    ];

    expect(selectDisplayedAccountId(capsules, 'first')).toBe('codex');
    expect(selectDisplayedAccountId(capsules, 'active')).toBe('codex@22222222');
    // Skips 0% exhausted #1 and picks tightest usable account (#2 at 42%)
    expect(selectDisplayedAccountId(capsules, 'lowestAvailable')).toBe('codex@11111111');
    // Manual capsule override wins
    expect(selectDisplayedAccountId(capsules, 'lowestAvailable', 'codex')).toBe('codex');
  });

  it('decouples primary account names from agent card names', () => {
    const index = new ProviderCatalogIndex(sampleCatalog());
    let settings = settingsState.settings;

    // Renaming Account #1 via withAccountName only changes accountNames, leaving agent displayName intact
    settings = withAccountName(settings, 'antigravity', '主力号');
    expect(index.displayName('antigravity', settings.providerNames)).toBe('Antigravity');
    expect(
      resolveAccountCapsuleLabel('antigravity', 0, 'Antigravity', settings, undefined, index),
    ).toBe('主力号');

    // Renaming the Agent Card via withProviderName does not bleed into Account #1's capsule label
    let cardRenamed = withProviderName(settingsState.settings, 'antigravity', 'Google AGY');
    expect(index.displayName('antigravity', cardRenamed.providerNames)).toBe('Google AGY');
    expect(
      resolveAccountCapsuleLabel('antigravity', 0, 'Google AGY', cardRenamed, undefined, index),
    ).toBe('#1');

    // Clearing Account #1 name falls back cleanly to runtime label or #1
    cardRenamed = withAccountName(settings, 'antigravity', '');
    expect(
      resolveAccountCapsuleLabel('antigravity', 0, 'Antigravity', cardRenamed, undefined, index),
    ).toBe('#1');
  });

  it('slides the account capsule selection pill smoothly across single-row and multi-row layouts', async () => {
    const fourAccountCatalog: ProviderCatalog = {
      ...sampleCatalog(),
      providers: [
        sampleCatalog().providers[0],
        sampleCatalog().providers[1],
        { ...sampleCatalog().providers[1], id: 'antigravity@5678efgh' },
        { ...sampleCatalog().providers[1], id: 'antigravity@9012ijkl' },
      ],
      removableProviderIds: [
        'antigravity@1234abcd',
        'antigravity@5678efgh',
        'antigravity@9012ijkl',
      ],
    };
    const index = new ProviderCatalogIndex(fourAccountCatalog);
    const settings = {
      ...settingsState.settings,
      accountDisplay: 'first' as const,
      accountNames: {
        antigravity: 'Family',
        'antigravity@1234abcd': 'Personal',
        'antigravity@5678efgh': 'Studio',
        'antigravity@9012ijkl': 'Backup',
      },
      providers: fourAccountCatalog.providers.map((provider) => ({
        id: provider.id,
        enabled: true,
        detected: true,
        expanded: false,
        metrics: [],
      })),
    };
    const viewState: UsageViewState = {
      providers: Object.fromEntries(
        fourAccountCatalog.providers.map((provider) => [
          provider.id,
          {
            snapshot: {
              providerId: provider.id,
              plan: 'Ultra',
              quotas: [],
              valueMetrics: [],
              statusMetrics: [],
              notices: [],
              usage: {
                today: null,
                yesterday: null,
                last30Days: null,
                daily: [],
                unknownModels: [],
              },
              warnings: [],
              refreshedAt: '2026-04-20T00:00:00.000Z',
            },
            source: 'live' as const,
            stale: false,
            refreshing: false,
            error: null,
            errorKind: null,
            lastAttemptAt: null,
          },
        ]),
      ),
    };

    const { container, getByRole } = render(Dashboard, {
      viewState,
      settings,
      now: Date.parse('2026-04-20T00:01:00.000Z'),
      catalog: index,
      renamableProviderIds: [],
      onSettingsChange: vi.fn(),
      onCustomizationChange: vi.fn(),
      onReorderStart: vi.fn(),
      onReorderEnd: vi.fn(),
      onCustomize: vi.fn(),
      onOpenProviderCustomize: vi.fn(),
      onRenameProvider: vi.fn(),
      onRenameAccount: vi.fn(),
      onShare: vi.fn(),
      onShareTotal: vi.fn(),
      onRefresh: vi.fn(),
      onOpenProviderLink: vi.fn(),
      onContentMorph: vi.fn(),
      reducedMotion: false,
      updateStatus: null,
      installingUpdate: false,
      updateProgress: null,
      updateError: null,
      onInstallUpdate: vi.fn(),
      onOpenUpdatePage: vi.fn(),
    });

    const selection = container.querySelector<HTMLElement>('.account-capsules__selection');
    expect(selection).not.toBeNull();
    expect(selection?.getAttribute('style')).toContain(
      'translate3d(calc(0 * (100% + 3px)), calc(0 * (100% + 3px)), 0)',
    );

    await fireEvent.click(getByRole('tab', { name: /Personal/ }));
    expect(selection?.getAttribute('style')).toContain(
      'translate3d(calc(1 * (100% + 3px)), calc(0 * (100% + 3px)), 0)',
    );

    await fireEvent.click(getByRole('tab', { name: /Backup/ }));
    expect(selection?.getAttribute('style')).toContain(
      'translate3d(calc(1 * (100% + 3px)), calc(1 * (100% + 3px)), 0)',
    );
  });

  it('renders the active account dot directly to the right of the account name in roster', () => {
    const index = new ProviderCatalogIndex(sampleCatalog());
    const settings = {
      ...settingsState.settings,
      accountNames: {
        antigravity: '家庭',
        'antigravity@1234abcd': '个人',
      },
      providers: sampleCatalog().providers.map((provider) => ({
        id: provider.id,
        enabled: true,
        detected: true,
        expanded: false,
        metrics: [],
      })),
    };
    const viewState: UsageViewState = {
      providers: {
        antigravity: {
          snapshot: {
            providerId: 'antigravity',
            plan: 'Ultra',
            quotas: [],
            valueMetrics: [],
            statusMetrics: [],
            notices: [],
            usage: {
              today: null,
              yesterday: null,
              last30Days: null,
              daily: [],
              unknownModels: [],
            },
            warnings: [],
            refreshedAt: '2026-04-20T00:00:00.000Z',
          },
          source: 'live',
          stale: false,
          refreshing: false,
          error: null,
          errorKind: null,
          lastAttemptAt: null,
          activeAccount: true,
        },
      },
    };

    const { container } = render(ProviderAccountsSection, {
      providerId: 'antigravity',
      providerName: 'Antigravity',
      canAddAccount: true,
      canRemoveAccount: false,
      settings,
      viewState,
      catalog: index,
    });

    const rows = container.querySelectorAll('.accounts-roster-row');
    expect(rows.length).toBe(2);
    const activeIdentity = rows[0]?.querySelector('.accounts-roster-identity');
    expect(activeIdentity?.querySelector('.accounts-roster-name')?.textContent).toBe('家庭');
    expect(activeIdentity?.querySelector('.accounts-active-dot')).not.toBeNull();
    expect(rows[1]?.querySelector('.accounts-active-dot')).toBeNull();
    // Both initial account and added account expose remove buttons in multi-account roster
    expect(rows[0]?.querySelector('.danger-trigger.compact')).not.toBeNull();
    expect(rows[1]?.querySelector('.danger-trigger.compact')).not.toBeNull();
  });

  it('shows a single recognized initial account in the roster with a remove entry and hides when unrecognized', async () => {
    const singleCatalog: ProviderCatalog = {
      providers: [sampleCatalog().providers[0]],
      apiKeyProviderIds: [],
      multiAccountProviderIds: ['antigravity'],
      removableProviderIds: [],
    };
    const index = new ProviderCatalogIndex(singleCatalog);

    // Unrecognized initial placeholder: roster stays hidden
    const unrecognizedSettings = {
      ...settingsState.settings,
      providers: [
        {
          id: 'antigravity',
          enabled: false,
          detected: false,
          expanded: false,
          metrics: [],
        },
      ],
    };
    const emptyRender = render(ProviderAccountsSection, {
      providerId: 'antigravity',
      providerName: 'Antigravity',
      canAddAccount: true,
      canRemoveAccount: false,
      settings: unrecognizedSettings,
      viewState: { providers: {} },
      catalog: index,
    });
    expect(emptyRender.container.querySelectorAll('.accounts-roster-row').length).toBe(0);
    cleanup();

    // Recognized initial account: roster shows row + delete button
    const recognizedSettings = {
      ...settingsState.settings,
      accountNames: { antigravity: '家庭' },
      providers: [
        {
          id: 'antigravity',
          enabled: true,
          detected: true,
          expanded: false,
          metrics: [],
        },
      ],
    };
    const fakeBootstrap = {
      catalog: singleCatalog,
      usage: { providers: {} },
      settings: {} as BootstrapState['settings'],
    } as BootstrapState;
    backendMocks.removeProviderAccount.mockResolvedValue(fakeBootstrap);
    const onAccountRemoved = vi.fn();

    const { container, getByRole } = render(ProviderAccountsSection, {
      providerId: 'antigravity',
      providerName: 'Antigravity',
      canAddAccount: true,
      canRemoveAccount: false,
      settings: recognizedSettings,
      viewState: { providers: {} },
      catalog: index,
      onAccountRemoved,
    });

    const rows = container.querySelectorAll('.accounts-roster-row');
    expect(rows.length).toBe(1);
    await fireEvent.click(getByRole('button', { name: 'Remove 家庭?' }));
    await fireEvent.click(getByRole('button', { name: 'Remove Account' }));

    await waitFor(() => {
      expect(backendMocks.removeProviderAccount).toHaveBeenCalledWith('antigravity');
      expect(onAccountRemoved).toHaveBeenCalledWith(fakeBootstrap, 'antigravity');
    });
  });
});
