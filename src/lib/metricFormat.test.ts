import { afterEach, describe, expect, it } from 'vitest';
import { i18n } from './i18n.svelte';
import {
  formatMetricNumber,
  formatMetricValue,
  formatSpendValue,
  totalSpendRingCenter,
} from './metricFormat';

afterEach(() => {
  i18n.setPreference('system');
});

describe('shared metric formatting', () => {
  it('keeps row values compact and tooltip values exact', () => {
    expect(formatMetricNumber(2059.07, 'dollars', 'row')).toBe('$2.1K');
    expect(formatMetricNumber(2059.07, 'dollars', 'full')).toBe('$2,059.07');
    expect(formatMetricValue(1_506_025_363, 'count', 'row', 'tokens')).toBe('1.5B tokens');
    expect(formatMetricValue(1_506_025_363, 'count', 'full', 'tokens')).toBe(
      '1,506,025,363 tokens',
    );
  });

  it('formats total spend consistently across its surfaces as single-line primary values', () => {
    i18n.setPreference('zhCn');
    expect(formatSpendValue(2059.07, 'cost')).toBe('$2.1K');
    expect(formatSpendValue(2059.07, 'cost', 'full')).toBe('$2,059.07');
    expect(totalSpendRingCenter(795, 'cost')).toBe('$795');
    expect(totalSpendRingCenter(2059.07, 'cost')).toBe('$2.1K');
    expect(totalSpendRingCenter(17.5, 'costPerMillion')).toBe('$17.50');
    expect(totalSpendRingCenter(461_800_000, 'tokens')).toBe('461.8M');
  });
});
