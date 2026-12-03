import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import { getAppSettings, saveAppSettings } from './appSettings';

describe('update source setting', () => {
  beforeEach(() => localStorage.clear());
  afterEach(() => localStorage.clear());

  it('defaults to the official GitHub source', () => {
    expect(getAppSettings().updateSource).toBe('github');
  });

  it('remembers the mirror source', () => {
    saveAppSettings({ ...getAppSettings(), updateSource: 'mirror' });
    expect(getAppSettings().updateSource).toBe('mirror');
  });

  it('falls back to GitHub for a stored value it does not know', () => {
    localStorage.setItem('lan-chat.settings', JSON.stringify({ updateSource: 'somewhere-else' }));
    expect(getAppSettings().updateSource).toBe('github');
  });
});
