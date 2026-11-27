import { describe, expect, it } from 'vitest';
import { reorderFlip, slideEasing, slideMotion, springEasing, springMotion } from './motion';

describe('shared motion profile', () => {
  it('matches the normalized endpoints of the shared spring', () => {
    expect(springEasing(0)).toBe(0);
    expect(springEasing(1)).toBe(1);
    expect(springEasing(0.55)).toBeGreaterThan(1);
  });

  it('uses the shared response and disables movement for reduced motion', () => {
    expect(reorderFlip(false).duration).toBe(630);
    expect(reorderFlip(true).duration).toBe(0);
    expect(reorderFlip(false).easing).toBe(springEasing);
    expect(reorderFlip).toBe(springMotion);
  });

  it('stays finite throughout the animation', () => {
    const samples: number[] = [];
    for (let step = 0; step <= 100; step += 1) {
      const value = springEasing(step / 100);
      samples.push(value);
      expect(Number.isFinite(value)).toBe(true);
    }
    expect(Math.min(...samples)).toBeGreaterThanOrEqual(0);
    expect(Math.max(...samples)).toBeLessThan(1.02);
  });

  it('uses a strictly monotonic critically-damped curve for vertical slide morphs', () => {
    expect(slideEasing(0)).toBe(0);
    expect(slideEasing(1)).toBe(1);
    expect(slideMotion(false).duration).toBe(320);
    expect(slideMotion(true).duration).toBe(0);
    let previous = 0;
    for (let step = 1; step <= 100; step += 1) {
      const value = slideEasing(step / 100);
      expect(value).toBeGreaterThan(previous);
      expect(value).toBeLessThanOrEqual(1);
      previous = value;
    }
  });
});
