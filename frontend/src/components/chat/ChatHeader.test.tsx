import { act, cleanup, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

import type { BridgeState } from '../../bridge/types';
import { ChatHeader } from './ChatHeader';
import { ConnectionBanner } from './ConnectionBanner';

function headerState(overrides: Partial<BridgeState> = {}): BridgeState {
  return {
    schemaVersion: 1,
    connection: { phase: 'connected', statusText: '已连接', retryable: false },
    identity: { displayName: 'Alice', userCode: 'A001', admin: false },
    navigation: { page: 'workspace', activeConversation: { kind: 'room', id: 'lobby', title: 'lobby' } },
    rooms: [], directMessages: [], activeMessages: [],
    members: [{ displayName: 'Alice', userCode: 'A001', online: true, admin: false }],
    permissions: { activeRoomCanManage: false },
    savedConnection: { serverIp: '127.0.0.1', serverPort: 8888, username: 'Alice', userCode: 'A001', caFile: '' },
    ...overrides
  };
}

const header = (state: BridgeState) => (
  <ChatHeader state={state} infoOpen={false} onToggleInfo={() => undefined} searchOpen={false} onSearchOpenChange={() => undefined} onConnectionApprovals={() => undefined} />
);

describe('ChatHeader', () => {
  afterEach(cleanup);

  it('marks mls conversations with the e2ee chip and omits it otherwise', () => {
    const { rerender } = render(header(headerState({
      navigation: { page: 'workspace', activeConversation: { kind: 'room', id: 'lobby', title: 'lobby', mls: true } }
    })));

    expect(screen.getByText('端到端加密').querySelector('svg[data-icon="e2ee"]')).not.toBeNull();

    rerender(header(headerState()));
    expect(screen.queryByText('端到端加密')).not.toBeInTheDocument();
  });

  it('names the room and counts members and online members', () => {
    render(header(headerState({
      members: [
        { displayName: 'Alice', userCode: 'A001', online: true, admin: false },
        { displayName: 'Bob', userCode: 'B002', online: false, admin: false }
      ]
    })));

    expect(screen.getByRole('heading', { name: '# lobby' })).toBeInTheDocument();
    expect(screen.getByText('2 名成员，1 人在线')).toBeInTheDocument();
  });

  it('shows a direct conversation partner as online or offline from the member list', () => {
    const dm = { page: 'workspace' as const, activeConversation: { kind: 'dm' as const, id: 'B002', title: 'Bob', userCode: 'B002' } };
    const { rerender } = render(header(headerState({ navigation: dm, members: [{ displayName: 'Bob', userCode: 'B002', online: true, admin: false }] })));
    expect(screen.getByText('在线')).toBeInTheDocument();

    rerender(header(headerState({ navigation: dm, members: [] })));
    expect(screen.getByText('离线')).toBeInTheDocument();
  });

  it('shows the pending approval count to administrators and caps it at 99+', () => {
    const approvals = Array.from({ length: 120 }, (_, index) => ({ id: String(index), displayName: `U${index}`, userCode: `U${index}`, requestedAt: '' }));
    const { rerender } = render(header(headerState({ identity: { displayName: 'Alice', userCode: 'A001', admin: true }, connectionApprovals: approvals.slice(0, 2) })));
    expect(screen.getByRole('button', { name: '连接审批' })).toHaveTextContent('2');

    rerender(header(headerState({ identity: { displayName: 'Alice', userCode: 'A001', admin: true }, connectionApprovals: approvals })));
    expect(screen.getByRole('button', { name: '连接审批' })).toHaveTextContent('99+');

    rerender(header(headerState()));
    expect(screen.queryByRole('button', { name: '连接审批' })).not.toBeInTheDocument();
  });

  it('shows an amber lock badge for private channels and an AI non-encrypted badge for bot chats', () => {
    const { rerender } = render(header(headerState({
      rooms: [{ roomName: 'secret', memberCount: 3, unreadCount: 0, private: true }],
      navigation: { page: 'workspace', activeConversation: { kind: 'room', id: 'secret', title: 'secret' } }
    })));

    const privateBadge = screen.getByText('私密频道');
    expect(privateBadge).toHaveClass('text-warning');
    expect(privateBadge.querySelector('svg[data-icon="private-lock"]')).not.toBeNull();
    expect(screen.queryByText('AI 对话 · 非加密')).not.toBeInTheDocument();

    rerender(header(headerState({
      edition: 'online',
      navigation: { page: 'workspace', activeConversation: { kind: 'dm', id: 'botaa', title: '小鲸鱼', userCode: 'botaa' } }
    })));
    const aiBadge = screen.getByText('AI 对话 · 非加密');
    expect(aiBadge.querySelector('svg[data-icon="ai-bot"]')).not.toBeNull();
  });

  it('pairs online and offline status text with an icon', () => {
    const dm = { page: 'workspace' as const, activeConversation: { kind: 'dm' as const, id: 'B002', title: 'Bob', userCode: 'B002' } };
    const { rerender } = render(header(headerState({ navigation: dm, members: [{ displayName: 'Bob', userCode: 'B002', online: true, admin: false }] })));
    expect(screen.getByText('在线').closest('[data-status-badge]')?.querySelector('svg')).not.toBeNull();

    rerender(header(headerState({ navigation: dm, members: [] })));
    expect(screen.getByText('离线').closest('[data-status-badge]')?.querySelector('svg')).not.toBeNull();
  });

  it('shows File Transfer Helper subtitle and E2EE badge for encrypted self-device and DM chats', () => {
    const { rerender } = render(header(headerState({
      edition: 'online',
      navigation: {
        page: 'workspace',
        activeConversation: { kind: 'dm', id: 'a001', title: '我的设备 · 文件传输助手', userCode: 'A001', selfDevice: true, mls: true }
      }
    })));
    expect(screen.getByText('我的设备 · 跨设备互传')).toBeInTheDocument();
    expect(screen.getByText('端到端加密')).toBeInTheDocument();
    expect(screen.queryByText('AI 对话 · 非加密')).not.toBeInTheDocument();

    rerender(header(headerState({
      edition: 'online',
      navigation: {
        page: 'workspace',
        activeConversation: { kind: 'dm', id: 'b002', title: 'Bob', userCode: 'B002', mls: true }
      }
    })));
    expect(screen.getByText('端到端加密')).toBeInTheDocument();
    expect(screen.queryByText('AI 对话 · 非加密')).not.toBeInTheDocument();
  });

  it('uses formal protocol isBot field instead of name/code heuristics when botPlatform is active', () => {
    // Formal isBot: true drives the AI badge even when name and userCode contain no bot keywords.
    const { rerender } = render(header(headerState({
      edition: 'online',
      botPlatform: true,
      navigation: {
        page: 'workspace',
        activeConversation: { kind: 'dm', id: 'u999', title: '大肥鱼工作助手', userCode: 'u999', isBot: true, botType: 'dsh' }
      }
    })));
    expect(screen.getByText('AI 对话 · 非加密')).toBeInTheDocument();

    // Formal isBot: false on botPlatform prevents mislabeling a human whose nickname contains "AI".
    rerender(header(headerState({
      edition: 'online',
      botPlatform: true,
      navigation: {
        page: 'workspace',
        activeConversation: { kind: 'dm', id: 'bot99', title: 'AI 设计师', userCode: 'bot99', isBot: false }
      }
    })));
    expect(screen.queryByText('AI 对话 · 非加密')).not.toBeInTheDocument();
  });
});

describe('ConnectionBanner', () => {
  afterEach(cleanup);

  it('shows the retry counter while reconnecting and stays hidden while connected', () => {
    const { rerender } = render(<ConnectionBanner connection={{ phase: 'connected', statusText: '已连接', retryable: false }} />);
    expect(screen.queryByTestId('connection-banner')).not.toBeInTheDocument();

    rerender(<ConnectionBanner connection={{ phase: 'reconnecting', statusText: '重连中', retryable: true, reconnectAttempt: 3 }} />);
    expect(screen.getByTestId('connection-banner')).toHaveTextContent('重连中 · 第 3 次重连');
  });

  it('confirms the recovery briefly, then disappears', async () => {
    vi.useFakeTimers();
    try {
      const { rerender } = render(<ConnectionBanner connection={{ phase: 'reconnecting', statusText: '重连中', retryable: true }} />);
      rerender(<ConnectionBanner connection={{ phase: 'connected', statusText: '已连接', retryable: false }} />);
      expect(screen.getByTestId('connection-banner')).toHaveTextContent('已重新连接');

      await act(async () => { vi.advanceTimersByTime(3000); });
      expect(screen.queryByText('已重新连接')).not.toBeInTheDocument();
    } finally {
      vi.useRealTimers();
    }
  });

  it('offers reconnecting only once the connection is down', () => {
    const onReconnect = vi.fn();
    const { rerender } = render(<ConnectionBanner connection={{ phase: 'reconnecting', statusText: '重连中', retryable: true }} onReconnect={onReconnect} />);
    expect(screen.queryByRole('button', { name: '重新连接' })).not.toBeInTheDocument();

    rerender(<ConnectionBanner connection={{ phase: 'error', statusText: '连接已断开', retryable: true }} onReconnect={onReconnect} />);
    screen.getByRole('button', { name: '重新连接' }).click();
    expect(onReconnect).toHaveBeenCalledOnce();
  });
});
