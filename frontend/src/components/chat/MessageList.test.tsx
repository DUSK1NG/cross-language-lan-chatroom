import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { createFakeBridge } from '../../bridge/chatBridge';
import type { BridgeState, MessageItem as MessageItemData } from '../../bridge/types';
import { getAppSettings, saveAppSettings } from '../../state/appSettings';
import { MessageList } from './MessageList';

const baseState: BridgeState = {
  schemaVersion: 1,
  connection: { phase: 'connected', statusText: '已连接', retryable: false },
  identity: { displayName: 'Alice', userCode: 'A001', admin: false },
  navigation: { page: 'workspace', activeConversation: { kind: 'room', id: 'lobby', title: 'lobby' } },
  rooms: [], directMessages: [], activeMessages: [], members: [],
  permissions: { activeRoomCanManage: false },
  savedConnection: { serverIp: '127.0.0.1', serverPort: 8888, username: 'Alice', userCode: 'A001', caFile: '' }
};

function message(messageId: string): MessageItemData {
  return { messageId, displayName: 'Alice', userCode: 'A001', time: '10:01', content: messageId, selfMessage: true, systemMessage: false };
}

function receivedMessage(messageId: string, time = '10:01'): MessageItemData {
  return { messageId, displayName: 'Bob', userCode: 'B002', time, content: messageId, selfMessage: false, systemMessage: false };
}

function withMessages(activeMessages: MessageItemData[]): BridgeState {
  return { ...baseState, activeMessages };
}

/** jsdom has no layout: give the scroller a viewport so it behaves like a real, scrollable list. */
function setScrollableGeometry(element: HTMLElement, scrollTop: number) {
  Object.defineProperties(element, {
    scrollHeight: { configurable: true, value: 1000 },
    clientHeight: { configurable: true, value: 200 },
    scrollTop: { configurable: true, writable: true, value: scrollTop }
  });
}

/** Renders a short conversation and scrolls the reader up into history. */
function renderScrolledUp(first: MessageItemData[]) {
  const bridge = createFakeBridge(withMessages(first));
  const view = render(<MessageList bridge={bridge} state={withMessages(first)} />);
  const timeline = screen.getByTestId('message-timeline');
  setScrollableGeometry(timeline, 0);
  fireEvent.scroll(timeline);
  return { ...view, bridge, timeline };
}

describe('MessageList', () => {
  afterEach(cleanup);

  it('does not animate the initial history snapshot', () => {
    render(<MessageList bridge={createFakeBridge(baseState)} state={withMessages([message('history-1'), message('history-2')])} />);

    expect(document.querySelector('[data-entering]')).toBeNull();
  });

  it('animates only a message appended after the initial snapshot', () => {
    const first = withMessages([message('history-1')]);
    const bridge = createFakeBridge(first);
    const { rerender } = render(<MessageList bridge={bridge} state={first} />);

    rerender(<MessageList bridge={bridge} state={withMessages([message('history-1'), message('new-1')])} />);

    expect(document.querySelectorAll('[data-entering]')).toHaveLength(1);
    expect(screen.getByTestId('message-new-1')).toHaveAttribute('data-entering', 'true');
  });

  it('uses a single smooth glide without conflicting native scrollTo and stops on user wheel or pointerdown', () => {
    const first = withMessages([receivedMessage('old')]);
    const bridge = createFakeBridge(first);
    const { rerender } = render(<MessageList bridge={bridge} state={first} />);
    const timeline = screen.getByTestId('message-timeline');
    setScrollableGeometry(timeline, 780);
    const scrollToSpy = vi.spyOn(timeline, 'scrollTo');

    rerender(<MessageList bridge={bridge} state={withMessages([...first.activeMessages, receivedMessage('new')])} />);
    expect(scrollToSpy).not.toHaveBeenCalledWith(expect.objectContaining({ behavior: 'smooth' }));

    // Interrupt immediately with user wheel & pointerdown (scrollbar drag)
    timeline.scrollTop = 320;
    fireEvent.wheel(timeline);
    fireEvent.pointerDown(timeline);
    fireEvent.scroll(timeline);
    expect(timeline.scrollTop).toBe(320);
    expect(screen.getByRole('button', { name: '回到底部' })).toBeInTheDocument();
  });

  it('honors prefers-reduced-motion by jumping directly without smooth glide or entry animations', () => {
    const matchMedia = window.matchMedia.bind(window);
    const media = vi.spyOn(window, 'matchMedia').mockImplementation((query) => ({
      ...matchMedia(query), matches: query === '(prefers-reduced-motion: reduce)'
    }));
    try {
      const first = withMessages([receivedMessage('old')]);
      const bridge = createFakeBridge(first);
      const { rerender } = render(<MessageList bridge={bridge} state={first} />);
      const timeline = screen.getByTestId('message-timeline');
      const scrollToSpy = vi.spyOn(timeline, 'scrollTo');

      rerender(<MessageList bridge={bridge} state={withMessages([...first.activeMessages, receivedMessage('new')])} />);
      expect(screen.getByTestId('message-new')).not.toHaveAttribute('data-entering');

      setScrollableGeometry(timeline, 800);
      rerender(<MessageList bridge={bridge} state={withMessages([...first.activeMessages, receivedMessage('new'), receivedMessage('newer')])} />);
      expect(timeline.scrollTop).toBe(1000);
      expect(scrollToSpy).not.toHaveBeenCalledWith(expect.objectContaining({ behavior: 'smooth' }));
    } finally {
      media.mockRestore();
    }
  });

  it('restores entry animation when motionPreference is explicitly set to on despite OS prefers-reduced-motion', () => {
    const matchMedia = window.matchMedia.bind(window);
    const media = vi.spyOn(window, 'matchMedia').mockImplementation((query) => ({
      ...matchMedia(query), matches: query === '(prefers-reduced-motion: reduce)'
    }));
    const previous = getAppSettings();
    try {
      saveAppSettings({ ...previous, motionPreference: 'on' });
      document.documentElement.dataset.effects = 'on';
      const first = withMessages([receivedMessage('old')]);
      const bridge = createFakeBridge(first);
      const { rerender } = render(<MessageList bridge={bridge} state={first} />);

      rerender(<MessageList bridge={bridge} state={withMessages([...first.activeMessages, receivedMessage('new')])} />);
      expect(screen.getByTestId('message-new')).toHaveAttribute('data-entering', 'true');
    } finally {
      delete document.documentElement.dataset.effects;
      saveAppSettings(previous);
      media.mockRestore();
    }
  });

  it('virtualises long histories instead of rendering every message', () => {
    const state = withMessages(Array.from({ length: 600 }, (_, index) => message(`history-${index}`)));
    render(<MessageList bridge={createFakeBridge(state)} state={state} />);
    const timeline = screen.getByTestId('message-timeline');
    setScrollableGeometry(timeline, 0);

    fireEvent.scroll(timeline);

    const rendered = timeline.querySelectorAll('[data-testid^="message-history-"]').length;
    expect(rendered).toBeGreaterThan(0);
    expect(rendered).toBeLessThan(60);
    expect(screen.getByTestId('message-history-0')).toBeInTheDocument();
    expect(screen.queryByTestId('message-history-599')).toBeNull();
    expect(screen.queryByLabelText('正在加载消息')).toBeNull();
  });

  it('keeps a reader in history and reports how many received messages arrived', () => {
    const { rerender, bridge, timeline } = renderScrolledUp([receivedMessage('history-1')]);

    rerender(<MessageList bridge={bridge} state={withMessages([receivedMessage('history-1'), receivedMessage('new-1')])} />);

    expect(screen.getByRole('button', { name: '查看 1 条新消息' })).toBeInTheDocument();
    expect(timeline.scrollTop).toBe(0);
  });

  it('offers 回到底部 while scrolled up and jumps to the latest message with the new-message button', async () => {
    const { rerender, bridge, timeline } = renderScrolledUp([receivedMessage('history-1')]);
    expect(screen.getByRole('button', { name: '回到底部' })).toBeInTheDocument();

    rerender(<MessageList bridge={bridge} state={withMessages([receivedMessage('history-1'), receivedMessage('new-1')])} />);
    fireEvent.click(screen.getByRole('button', { name: '查看 1 条新消息' }));

    expect(timeline.scrollTop).toBe(1000);
    await vi.waitFor(() => expect(screen.queryByRole('button', { name: /新消息|回到底部/ })).toBeNull());
  });

  it('follows the latest message for the sender even after they reviewed history', () => {
    const { rerender, bridge, timeline } = renderScrolledUp([receivedMessage('history-1')]);

    rerender(<MessageList bridge={bridge} state={withMessages([receivedMessage('history-1'), message('self-1')])} />);

    expect(timeline.scrollTop).toBe(1000);
  });

  it('marks the first message that arrived while scrolled up with a 以下为新消息 divider', () => {
    const { rerender, bridge } = renderScrolledUp([receivedMessage('history-1')]);

    rerender(<MessageList bridge={bridge} state={withMessages([receivedMessage('history-1'), receivedMessage('new-1'), receivedMessage('new-2')])} />);

    const dividers = screen.getAllByRole('separator', { name: '以下为新消息' });
    expect(dividers).toHaveLength(1);
    expect(dividers[0].nextElementSibling).toBe(screen.getByTestId('message-new-1'));
  });

  it('shows no 以下为新消息 divider while following the latest message', () => {
    const first = withMessages([receivedMessage('history-1')]);
    const bridge = createFakeBridge(first);
    const { rerender } = render(<MessageList bridge={bridge} state={first} />);

    rerender(<MessageList bridge={bridge} state={withMessages([receivedMessage('history-1'), receivedMessage('new-1')])} />);

    expect(screen.queryByRole('separator', { name: '以下为新消息' })).not.toBeInTheDocument();
  });

  it('draws the divider above the unread messages a conversation was opened with', () => {
    const state = withMessages([receivedMessage('a'), receivedMessage('b'), receivedMessage('c')]);
    render(<MessageList bridge={createFakeBridge(state)} state={state} entryUnread={2} />);

    expect(screen.getByRole('separator', { name: '以下为新消息' }).nextElementSibling).toBe(screen.getByTestId('message-b'));
  });

  it('groups messages from the same author within five minutes and puts the tail on the last one', () => {
    const state = withMessages([
      receivedMessage('history-1', '10:00'),
      receivedMessage('history-2', '10:04'),
      receivedMessage('history-3', '10:12')
    ]);
    render(<MessageList bridge={createFakeBridge(state)} state={state} />);

    expect(screen.getByTestId('message-history-1')).not.toHaveClass('message--grouped');
    expect(screen.getByTestId('message-history-1')).not.toHaveClass('message--tail');
    expect(screen.getByTestId('message-history-2')).toHaveClass('message--grouped');
    expect(screen.getByTestId('message-history-2')).toHaveClass('message--tail');
    expect(screen.getByTestId('message-history-3')).not.toHaveClass('message--grouped');
  });

  it('never renders an empty bubble', () => {
    const state = withMessages([receivedMessage('ok'), { ...receivedMessage('blank'), content: '   ' }]);
    render(<MessageList bridge={createFakeBridge(state)} state={state} />);

    expect(screen.getByTestId('message-ok')).toBeInTheDocument();
    expect(screen.queryByTestId('message-blank')).toBeNull();
  });

  it('marks each local calendar date once, in message order', () => {
    const state = withMessages([
      { ...message('history-1'), createdAt: new Date(2026, 10, 16, 23, 56).toISOString() },
      { ...message('history-2'), createdAt: new Date(2026, 10, 16, 23, 58).toISOString() },
      { ...message('history-3'), createdAt: new Date(2026, 10, 17, 0, 1).toISOString() }
    ]);
    render(<MessageList bridge={createFakeBridge(state)} state={state} />);

    const separators = screen.getAllByTestId('date-separator');
    expect(separators.map((separator) => separator.textContent)).toEqual(['2026年11月16日', '2026年11月17日']);
    expect(separators[0].nextElementSibling).toBe(screen.getByTestId('message-history-1'));
    expect(separators[1].nextElementSibling).toBe(screen.getByTestId('message-history-3'));
    expect(screen.getByTestId('message-history-3')).toHaveAttribute('data-group', 'single');
  });

  it('does not invent a date for undated messages', () => {
    const state = withMessages([message('older-message')]);
    render(<MessageList bridge={createFakeBridge(state)} state={state} />);

    expect(screen.queryByTestId('date-separator')).not.toBeInTheDocument();
  });

  it('shows skeleton rows while connecting and an empty state for a quiet conversation', () => {
    const { rerender } = render(<MessageList bridge={createFakeBridge(baseState)} state={{ ...baseState, connection: { phase: 'reconnecting', statusText: '重连中', retryable: true } }} />);
    expect(screen.getByLabelText('正在加载消息')).toBeInTheDocument();

    rerender(<MessageList bridge={createFakeBridge(baseState)} state={baseState} />);
    expect(screen.getByText('这里还很安静')).toBeInTheDocument();
  });

  it('jumps to the quoted message and highlights it for a second', async () => {
    vi.useFakeTimers();
    try {
      const state = withMessages([receivedMessage('original'), { ...message('reply'), content: '> Bob: original\nthanks' }]);
      render(<MessageList bridge={createFakeBridge(state)} state={state} />);

      fireEvent.click(screen.getByTestId('message-quote-reply'));
      const bubble = screen.getByTestId('message-original').querySelector('.message-bubble')!;
      expect(bubble.className).toContain('ring-2');

      await act(async () => { vi.advanceTimersByTime(1100); });
      expect(screen.getByTestId('message-original').querySelector('.message-bubble')!.className).not.toContain('ring-2');
    } finally {
      vi.useRealTimers();
    }
  });

  it('shows an empty-room welcome guide card with large tabular join code and QR trigger for the host', () => {
    const onShowJoinQr = vi.fn();
    const hostState: BridgeState = {
      ...baseState,
      identity: { ...baseState.identity, admin: true },
      joinCode: { code: '4829', secondsLeft: 180, open: true, manualApproval: false }
    };
    const bridge = createFakeBridge(hostState);
    render(<MessageList bridge={bridge} state={hostState} onShowJoinQr={onShowJoinQr} />);

    const card = screen.getByTestId('empty-room-welcome');
    expect(card).toHaveTextContent('4829');
    expect(card.querySelector('.tabular-nums')).not.toBeNull();
    fireEvent.click(screen.getByRole('button', { name: '复制入房码' }));
    expect(bridge.commands).toContainEqual(expect.objectContaining({ type: 'message.copy', payload: { text: '4829' } }));
    fireEvent.click(screen.getByRole('button', { name: '显示二维码' }));
    expect(onShowJoinQr).toHaveBeenCalledOnce();
  });

  it('keeps the final room, unread divider and scroll state accurate after rapid room switches', () => {
    const roomA = withMessages([receivedMessage('a1')]);
    const roomB: BridgeState = {
      ...baseState,
      navigation: { page: 'workspace', activeConversation: { kind: 'room', id: 'design', title: 'design' } },
      activeMessages: [receivedMessage('b1'), receivedMessage('b2')]
    };
    const roomC: BridgeState = {
      ...baseState,
      navigation: { page: 'workspace', activeConversation: { kind: 'room', id: '产品讨论', title: '产品讨论' } },
      activeMessages: [receivedMessage('c1'), receivedMessage('c2'), receivedMessage('c3')]
    };
    const bridge = createFakeBridge(roomA);
    const { rerender } = render(<MessageList bridge={bridge} state={roomA} entryUnread={0} />);
    rerender(<MessageList bridge={bridge} state={roomB} entryUnread={1} />);
    rerender(<MessageList bridge={bridge} state={roomC} entryUnread={2} />);

    expect(screen.getByTestId('message-c1')).toBeInTheDocument();
    expect(screen.queryByTestId('message-a1')).not.toBeInTheDocument();
    expect(screen.queryByTestId('message-b1')).not.toBeInTheDocument();
    expect(screen.getByRole('separator', { name: '以下为新消息' }).nextElementSibling).toBe(screen.getByTestId('message-c2'));
    expect(document.querySelector('[data-entering]')).toBeNull();
  });
});
