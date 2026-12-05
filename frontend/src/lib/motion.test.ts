import { afterEach, describe, expect, it, vi } from 'vitest';

import { effectsDisabled, prefersReducedMotion, scaled, setMotionScale } from './motion';

describe('motion gate', () => {
  afterEach(() => {
    delete document.documentElement.dataset.effects;
    setMotionScale(undefined);
    vi.restoreAllMocks();
  });

  it('reports motion as allowed while the effects gate is unset', () => {
    expect(effectsDisabled()).toBe(false);
    expect(scaled(0.2)).toBe(0.2);
  });

  it('blocks motion and zeroes durations when data-effects is off', () => {
    document.documentElement.dataset.effects = 'off';
    expect(effectsDisabled()).toBe(true);
    expect(scaled(0.2)).toBe(0);
  });

  it('honors OS prefers-reduced-motion: reduce when data-effects is unset', () => {
    const original = window.matchMedia.bind(window);
    vi.spyOn(window, 'matchMedia').mockImplementation((query) => ({
      ...original(query),
      matches: query === '(prefers-reduced-motion: reduce)'
    }));
    expect(prefersReducedMotion()).toBe(true);
    expect(effectsDisabled()).toBe(true);
    expect(scaled(0.2)).toBe(0);
  });

  it('allows explicit data-effects=on to override OS prefers-reduced-motion: reduce', () => {
    const original = window.matchMedia.bind(window);
    vi.spyOn(window, 'matchMedia').mockImplementation((query) => ({
      ...original(query),
      matches: query === '(prefers-reduced-motion: reduce)'
    }));
    document.documentElement.dataset.effects = 'on';
    expect(prefersReducedMotion()).toBe(true);
    expect(effectsDisabled()).toBe(false);
    expect(scaled(0.2)).toBe(0.2);
  });

  it('applies the native duration scale within safe bounds and mirrors it to CSS', () => {
    setMotionScale(0.75);
    expect(scaled(0.2)).toBeCloseTo(0.15);
    expect(document.documentElement.style.getPropertyValue('--motion-scale')).toBe('0.75');

    setMotionScale(10);
    expect(scaled(0.2)).toBeCloseTo(0.4);
    setMotionScale(Number.NaN);
    expect(scaled(0.2)).toBeCloseTo(0.2);
  });
});
