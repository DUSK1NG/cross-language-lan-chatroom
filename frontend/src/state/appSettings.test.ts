import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import { getAppSettings, resolveEffectiveEffects, saveAppSettings, toggleConversationMuted } from './appSettings';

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

  it('toggles and sanitizes muted conversation keys', () => {
    expect(getAppSettings().mutedConversations).toEqual([]);
    toggleConversationMuted('room:lobby');
    expect(getAppSettings().mutedConversations).toEqual(['room:lobby']);
    toggleConversationMuted('room:lobby');
    expect(getAppSettings().mutedConversations).toEqual([]);

    localStorage.setItem('lan-chat.settings', JSON.stringify({ mutedConversations: ['room:study', '', 42, 'room:study'] }));
    expect(getAppSettings().mutedConversations).toEqual(['room:study']);
  });

  it('defaults autoReceiveOwnDevices to false and persists opt-in cleanly', () => {
    expect(getAppSettings().autoReceiveOwnDevices).toBe(false);
    saveAppSettings({ ...getAppSettings(), autoReceiveOwnDevices: true });
    expect(getAppSettings().autoReceiveOwnDevices).toBe(true);

    localStorage.setItem('lan-chat.settings', JSON.stringify({ autoReceiveOwnDevices: 'yes' }));
    expect(getAppSettings().autoReceiveOwnDevices).toBe(false);
  });

  it('persists 3-way motionPreference and resolves effective effects against OS reduced motion', () => {
    expect(getAppSettings().motionPreference).toBe('system');
    saveAppSettings({ ...getAppSettings(), motionPreference: 'on' });
    expect(getAppSettings().motionPreference).toBe('on');
    saveAppSettings({ ...getAppSettings(), motionPreference: 'off' });
    expect(getAppSettings().motionPreference).toBe('off');

    localStorage.setItem('lan-chat.settings', JSON.stringify({ motionPreference: 'invalid' }));
    expect(getAppSettings().motionPreference).toBe('system');

    expect(resolveEffectiveEffects('system', true, false)).toBe(true);
    expect(resolveEffectiveEffects('system', true, true)).toBe(false);
    expect(resolveEffectiveEffects('on', true, true)).toBe(true);
    expect(resolveEffectiveEffects('on', false, true)).toBe(false);
    expect(resolveEffectiveEffects('off', true, false)).toBe(false);
  });
});
