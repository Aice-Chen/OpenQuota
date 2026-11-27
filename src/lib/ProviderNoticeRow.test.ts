import { cleanup, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it } from 'vitest';
import ProviderNoticeRow from './ProviderNoticeRow.svelte';

afterEach(() => {
  cleanup();
});

describe('ProviderNoticeRow', () => {
  it('renders a compact warning status without hiding its retry context', () => {
    render(ProviderNoticeRow, {
      notice: {
        id: 'rateLimited',
        title: 'Live usage paused',
        message: 'Retrying in about 5 minutes',
        tone: 'warning',
      },
    });

    const row = screen.getByRole('status');
    expect(row).toHaveClass('ui-callout', 'ui-callout--warning');
    expect(row).toHaveTextContent('Live usage pausedRetrying in about 5 minutes');
  });

  it('renders informational notices with the soft info callout variant', () => {
    render(ProviderNoticeRow, {
      notice: {
        id: 'cageSubscriptionPending',
        title: 'Subscription limits pending',
        message: 'Start and unlock Cage to sync subscription limits',
        tone: 'info',
      },
    });

    const row = screen.getByRole('status');
    expect(row).toHaveClass('ui-callout', 'ui-callout--info');
    expect(row).toHaveTextContent(
      'Subscription limits pendingStart and unlock Cage to sync subscription limits',
    );
  });
});
