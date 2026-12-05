import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

import type { BridgeCommand, ChatBridgeClient, MessageItem } from '../../bridge/types';
import { MessageBubble } from './MessageBubble';

function fakeBridge() {
  const dispatched: BridgeCommand[] = [];
  const bridge: ChatBridgeClient = {
    currentStateJson: () => '{}',
    subscribe: () => () => undefined,
    subscribeCommandResult: () => () => undefined,
    subscribeAttachmentEvents: () => () => undefined,
    subscribeBridgeError: () => () => undefined,
    subscribePresence: () => () => undefined,
    dispatch: (command) => { dispatched.push(command); }
  };
  return { bridge, dispatched };
}

function botMsg(overrides: Partial<MessageItem> = {}): MessageItem {
  return {
    messageId: 'bot-msg-1',
    displayName: '大肥鱼助手',
    userCode: 'bot0123456789',
    time: '18:30',
    content: '正在执行分析结果',
    selfMessage: false,
    systemMessage: false,
    isBot: true,
    botId: 'bot0123456789',
    ...overrides
  };
}

describe('MessageBubble Bot interactions', () => {
  afterEach(cleanup);

  it('renders collapsible reasoning, ephemeral badge, streaming stop, interrupted retry, and confirmation card actions', () => {
    const { bridge, dispatched } = fakeBridge();
    const onRetryInterrupted = vi.fn();

    render(
      <MessageBubble
        bridge={bridge}
        message={botMsg({
          ephemeral: true,
          reasoningContent: '第一步：检查输入参数\n第二步：生成回答',
          streamState: 'streaming',
          confirmCard: {
            card_id: 'card-42',
            title: '允许执行命令',
            description: '将运行一次状态诊断',
            status: 'pending'
          }
        })}
        onRetryInterrupted={onRetryInterrupted}
      />
    );

    expect(screen.getByTestId('message-ephemeral-bot-msg-1')).toHaveTextContent('仅你可见');
    expect(screen.getByTestId('message-reasoning-bot-msg-1')).toHaveTextContent('思考过程');
    expect(screen.getByTestId('message-reasoning-bot-msg-1')).toHaveTextContent('检查输入参数');

    // Stop streaming button dispatches bot.streamCancel
    fireEvent.click(screen.getByRole('button', { name: '停止生成' }));
    expect(dispatched[dispatched.length - 1]?.type).toBe('bot.streamCancel');
    expect(dispatched[dispatched.length - 1]?.payload.messageId).toBe('bot-msg-1');

    // Confirmation card allow button dispatches bot.confirmRespond on a fresh bubble
    cleanup();
    const { bridge: b2, dispatched: d2 } = fakeBridge();
    render(
      <MessageBubble
        bridge={b2}
        message={botMsg({
          streamState: 'interrupted',
          confirmCard: {
            card_id: 'card-42',
            title: '允许执行命令',
            description: '将运行一次状态诊断',
            status: 'pending'
          }
        })}
        onRetryInterrupted={onRetryInterrupted}
      />
    );

    fireEvent.click(screen.getByRole('button', { name: '允许一次' }));
    expect(d2[d2.length - 1]?.type).toBe('bot.confirmRespond');
    expect(d2[d2.length - 1]?.payload).toEqual({ cardId: 'card-42', decision: 'approve' });

    // Interrupted retry button invokes retry callback
    fireEvent.click(screen.getByRole('button', { name: '回复中断，点击重试' }));
    expect(onRetryInterrupted).toHaveBeenCalledOnce();
  });
});
