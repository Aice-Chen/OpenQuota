const SPRING_RESPONSE_SECONDS = 0.42;
const SPRING_DAMPING = 0.8;
const SPRING_SETTLE_RESPONSES = 1.5;
const SLIDE_DURATION_MS = 320;
const SLIDE_CRITICAL_OMEGA = 6.5;
const TAU = Math.PI * 2;

function springStep(progress: number) {
  const clamped = Math.min(1, Math.max(0, progress));
  const responseTime = clamped * SPRING_SETTLE_RESPONSES;
  const dampedFrequency = Math.sqrt(1 - SPRING_DAMPING ** 2);
  const phase = TAU * dampedFrequency * responseTime;
  const envelope = Math.exp(-SPRING_DAMPING * TAU * responseTime);
  return 1 - envelope * (Math.cos(phase) + (SPRING_DAMPING / dampedFrequency) * Math.sin(phase));
}

const springEnd = springStep(1);

/** SwiftUI-style response 0.42 / damping 0.80 spring, normalized to finish exactly at 1. */
export function springEasing(progress: number) {
  if (progress <= 0) return 0;
  if (progress >= 1) return 1;
  return springStep(progress) / springEnd;
}

export function springMotion(reducedMotion: boolean) {
  return {
    duration: reducedMotion ? 0 : SPRING_RESPONSE_SECONDS * SPRING_SETTLE_RESPONSES * 1000,
    easing: springEasing,
  };
}

function criticalSpringStep(progress: number) {
  const clamped = Math.min(1, Math.max(0, progress));
  const wt = SLIDE_CRITICAL_OMEGA * clamped;
  return 1 - (1 + wt) * Math.exp(-wt);
}

const criticalSpringEnd = criticalSpringStep(1);

/** Critically damped (zeta = 1.0) curve — strictly monotonic with zero overshoot reversal. */
export function slideEasing(progress: number) {
  if (progress <= 0) return 0;
  if (progress >= 1) return 1;
  return criticalSpringStep(progress) / criticalSpringEnd;
}

export function slideMotion(reducedMotion: boolean) {
  return {
    duration: reducedMotion ? 0 : SLIDE_DURATION_MS,
    easing: slideEasing,
  };
}

export const reorderFlip = springMotion;
