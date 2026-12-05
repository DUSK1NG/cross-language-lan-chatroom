import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it } from 'vitest';

import type { AccountBot, BridgeCommand, BridgeState, ChatBridgeClient, CommandResult } from '../bridge/types';
import { MultiBotSection } from './MultiBotSection';

function makeBridge() {
  const dispatched: BridgeCommand[] = [];
  const listeners = new Set<(result: CommandResult) => void>();
  const bridge: ChatBridgeClient = {
    currentStateJson: () => '{}',
    subscribe: () => () => undefined,
    subscribeCommandResult: (cb) => { listeners.add(cb); return () => { listeners.delete(cb); }; },
    subscribeAttachmentEvents: () => () => undefined,
    subscribeBridgeError: () => () => undefined,
    subscribePresence: () => () => undefined,
    dispatch: (command) => { dispatched.push(command); }
  };
  const emitResult = (result: CommandResult) => {
    act(() => { for (const cb of listeners) cb(result); });
  };
  return { bridge, dispatched, emitResult };
}

function baseState(): BridgeState {
  return {
    schemaVersion: 1,
    edition: 'online',
    botPlatform: true,
    connection: { phase: 'connected', statusText: '已连接', retryable: false },
    identity: { displayName: 'Alice', userCode: 'a001', admin: false },
    navigation: { page: 'settings' },
    rooms: [], directMessages: [], activeMessages: [], members: [],
    groups: [{ id: 'g-1', name: '研发群', role: 'owner', memberCount: 3, unreadCount: 0, announcement: '', ownerUserCode: 'a001', invitedByUserCode: '' }],
    permissions: { activeRoomCanManage: false },
    savedConnection: { serverIp: '127.0.0.1', serverPort: 8443, username: 'Alice', userCode: 'a001', caFile: '' }
  };
}

describe('MultiBotSection', () => {
  afterEach(cleanup);

  it('lists account bots, creates a DSH bot with one-time token reveal, rotates token, and deletes bot', () => {
    const { bridge, dispatched, emitResult } = makeBridge();
    render(<MultiBotSection bridge={bridge} state={baseState()} />);

    expect(dispatched[0]?.type).toBe('bot.list');
    emitResult({ id: dispatched[0].id, ok: true, botPlatform: { bots: [] } });
    expect(screen.getByText(/尚未创建独立机器人/)).toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: '新建机器人' }));
    fireEvent.change(screen.getByLabelText('机器人类型'), { target: { value: 'dsh' } });
    fireEvent.change(screen.getByLabelText('机器人昵称'), { target: { value: '大肥鱼助手' } });
    fireEvent.click(screen.getByRole('switch', { name: '富媒体权限' }));
    fireEvent.click(screen.getByRole('button', { name: '确认创建' }));

    const createCmd = dispatched[dispatched.length - 1];
    expect(createCmd.type).toBe('bot.create');
    const createPayload = JSON.parse(String(createCmd.payload.content));
    expect(createPayload.bot_type).toBe('dsh');
    expect(createPayload.display_name).toBe('大肥鱼助手');
    expect(createPayload.permissions.rich_media).toBe(true);
    expect(createPayload.permissions.room_actions).toBe(false);

    const bot: AccountBot = {
      bot_id: 'bot1234567890',
      owner_code: 'a001',
      bot_type: 'dsh',
      display_name: '大肥鱼助手',
      avatar: '🤖',
      visibility_scope: 'self_dm',
      allowed_group_ids: [],
      trigger_mode: 'mention',
      permissions: { basic_chat: true, rich_media: true, room_actions: false },
      enabled: true,
      created_at: '2026-12-05T10:00:00Z',
      updated_at: '2026-12-05T10:00:00Z'
    };
    emitResult({ id: createCmd.id, ok: true, botPlatform: { created: { bot, bot_token: 'lcb_secret_once_token' } } });

    expect(screen.getByTestId('bot-token-reveal')).toHaveTextContent('lcb_secret_once_token');
    expect(screen.getByTestId('account-bot-bot1234567890')).toHaveTextContent('DSH 大肥鱼');
    expect(screen.getByTestId('account-bot-bot1234567890')).toHaveTextContent('富媒体：开');

    // Rotate token
    fireEvent.click(screen.getByRole('button', { name: '轮换令牌' }));
    const rotCmd = dispatched[dispatched.length - 1];
    expect(rotCmd.type).toBe('bot.rotateToken');
    emitResult({ id: rotCmd.id, ok: true, botPlatform: { created: { bot, bot_token: 'lcb_rotated_token_2' } } });
    expect(screen.getByTestId('bot-token-reveal')).toHaveTextContent('lcb_rotated_token_2');

    // Delete with confirmation
    fireEvent.click(screen.getByRole('button', { name: '删除' }));
    fireEvent.click(screen.getByRole('button', { name: '确认删除' }));
    const delCmd = dispatched[dispatched.length - 1];
    expect(delCmd.type).toBe('bot.delete');
    emitResult({ id: delCmd.id, ok: true, botPlatform: { deletedBotId: bot.bot_id } });
    expect(screen.queryByTestId('account-bot-bot1234567890')).not.toBeInTheDocument();
  });
});
