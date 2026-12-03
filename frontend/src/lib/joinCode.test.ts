import { describe, expect, it } from 'vitest';

import { formatCountdown, joinCodeLength, normalizeJoinCode } from './joinCode';

describe('join code helpers', () => {
  it('uppercases, drops everything but letters and digits, and keeps four characters', () => {
    expect(joinCodeLength).toBe(4);
    expect(normalizeJoinCode('ab3d')).toBe('AB3D');
    expect(normalizeJoinCode(' a-b 3d ')).toBe('AB3D');
    expect(normalizeJoinCode('ab3dxyz')).toBe('AB3D');
    expect(normalizeJoinCode('中文!?')).toBe('');
  });

  it('formats a countdown as minutes and seconds and never goes negative', () => {
    expect(formatCountdown(272)).toBe('4:32');
    expect(formatCountdown(60)).toBe('1:00');
    expect(formatCountdown(9)).toBe('0:09');
    expect(formatCountdown(0)).toBe('0:00');
    expect(formatCountdown(-5)).toBe('0:00');
  });
});
