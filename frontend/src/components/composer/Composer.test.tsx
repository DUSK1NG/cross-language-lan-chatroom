import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

const hostEvents = vi.hoisted(() => new Map<string, (event: { payload: unknown }) => void>());
vi.mock('@tauri-apps/api/event', () => ({
  listen: async (name: string, listener: (event: { payload: unknown }) => void) => {
    hostEvents.set(name, listener);
    return () => { hostEvents.delete(name); };
  }
}));

import { installDesktopRuntime } from '../../app/runtimeBridge';
import type { AttachmentEvent, BridgeCommand, BridgeError, BridgeState, ChatBridgeClient, CommandResult } from '../../bridge/types';
import { Composer as MessageComposer } from './Composer';

const connectedRoomState: BridgeState = {
  schemaVersion: 1,
  connection: { phase: 'connected', statusText: 'Connected', retryable: false },
  identity: { displayName: 'Alice', userCode: 'A001', admin: false },
  navigation: { page: 'workspace', activeConversation: { kind: 'room', id: 'lobby', title: 'lobby' } },
  rooms: [], directMessages: [], activeMessages: [], members: [],
  permissions: { activeRoomCanManage: false },
  savedConnection: { serverIp: '127.0.0.1', serverPort: 8888, username: 'Alice', userCode: 'A001', caFile: '' }
};

const rejectedError: BridgeError = {
  code: 'rejected', message: 'rejected', retryable: false, source: 'server'
};

class ControllableBridge implements ChatBridgeClient {
  readonly commands: BridgeCommand[] = [];
  private readonly resultListeners = new Set<(result: CommandResult) => void>();
  private readonly attachmentListeners = new Set<(event: AttachmentEvent) => void>();

  currentStateJson() { return JSON.stringify(connectedRoomState); }
  dispatch(command: BridgeCommand) { this.commands.push(command); }
  subscribe() { return () => undefined; }
  subscribeCommandResult(listener: (result: CommandResult) => void) {
    this.resultListeners.add(listener);
    return () => this.resultListeners.delete(listener);
  }
  subscribeAttachmentEvents(listener: (event: AttachmentEvent) => void) {
    this.attachmentListeners.add(listener);
    return () => this.attachmentListeners.delete(listener);
  }
  subscribeBridgeError() { return () => undefined; }
  subscribePresence() { return () => undefined; }
  publishCommandResult(result: CommandResult) { this.resultListeners.forEach((listener) => listener(result)); }
  publishAttachmentEvent(event: AttachmentEvent) { this.attachmentListeners.forEach((listener) => listener(event)); }
}

describe('Composer', () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    delete document.documentElement.dataset.effects;
  });

  it('offers send only once the draft contains non-whitespace text', () => {
    const bridge = new ControllableBridge();
    const { rerender } = render(<MessageComposer state={connectedRoomState} bridge={bridge} draft="   " onDraftChange={vi.fn()} onCommandResult={vi.fn()} />);

    expect(screen.queryByRole('button', { name: '发送消息' })).not.toBeInTheDocument();
    fireEvent.keyDown(screen.getByLabelText('消息输入框'), { key: 'Enter' });
    expect(bridge.commands).toHaveLength(0);

    rerender(<MessageComposer state={connectedRoomState} bridge={bridge} draft="hi" onDraftChange={vi.fn()} onCommandResult={vi.fn()} />);
    expect(screen.getByRole('button', { name: '发送消息' })).toBeEnabled();
  });

  it('never sends the raw pinyin while the IME is composing', () => {
    const bridge = new ControllableBridge();
    render(<MessageComposer state={connectedRoomState} bridge={bridge} draft="ni" onDraftChange={vi.fn()} onCommandResult={vi.fn()} />);
    const textarea = screen.getByLabelText('消息输入框');

    fireEvent.compositionStart(textarea);
    fireEvent.click(screen.getByRole('button', { name: '发送消息' }));
    expect(bridge.commands).toHaveLength(0);

    fireEvent.compositionEnd(textarea, { target: { value: '内容' } });
    fireEvent.click(screen.getByRole('button', { name: '发送消息' }));
    expect(bridge.commands).toHaveLength(1);
  });

  it('keeps a failed send draft and reports the error', () => {
    const bridge = new ControllableBridge();
    render(<MessageComposer state={connectedRoomState} bridge={bridge} draft="retry" onDraftChange={vi.fn()} onCommandResult={vi.fn()} />);

    fireEvent.click(screen.getByRole('button', { name: '发送消息' }));
    act(() => bridge.publishCommandResult({ id: bridge.commands[0].id, ok: false, error: rejectedError }));

    expect(screen.getByLabelText('消息输入框')).toHaveValue('retry');
    expect(screen.getByRole('alert')).toHaveTextContent('rejected');
  });

  it('clears the controlled draft after a successful send', () => {
    const bridge = new ControllableBridge();
    const onDraftChange = vi.fn();
    render(<MessageComposer state={connectedRoomState} bridge={bridge} draft="sent" onDraftChange={onDraftChange} onCommandResult={vi.fn()} />);

    fireEvent.click(screen.getByRole('button', { name: '发送消息' }));
    act(() => bridge.publishCommandResult({ id: bridge.commands[0].id, ok: true }));

    expect(onDraftChange).toHaveBeenCalledWith('');
  });

  it('preserves text entered while a send is pending', () => {
    const bridge = new ControllableBridge();
    const onDraftChange = vi.fn();
    const { rerender } = render(<MessageComposer state={connectedRoomState} bridge={bridge} draft="sent" onDraftChange={onDraftChange} onCommandResult={vi.fn()} />);

    fireEvent.click(screen.getByRole('button', { name: '发送消息' }));
    const commandId = bridge.commands[0].id;
    rerender(<MessageComposer state={connectedRoomState} bridge={bridge} draft="new text" onDraftChange={onDraftChange} onCommandResult={vi.fn()} />);
    act(() => bridge.publishCommandResult({ id: commandId, ok: true }));

    expect(onDraftChange).not.toHaveBeenCalledWith('');
    expect(screen.getByLabelText('消息输入框')).toHaveValue('new text');
  });

  it('gates a second send while the first command is pending', () => {
    const bridge = new ControllableBridge();
    render(<MessageComposer state={connectedRoomState} bridge={bridge} draft="one message" onDraftChange={vi.fn()} onCommandResult={vi.fn()} />);

    const sendButton = screen.getByRole('button', { name: '发送消息' });
    fireEvent.click(sendButton);
    fireEvent.click(sendButton);

    expect(bridge.commands).toHaveLength(1);
    expect(sendButton).toBeDisabled();
  });

  it('submits on Enter and preserves a newline on Shift+Enter', () => {
    const bridge = new ControllableBridge();
    render(<MessageComposer state={connectedRoomState} bridge={bridge} draft="quoted" onDraftChange={vi.fn()} onCommandResult={vi.fn()} />);

    const composer = screen.getByLabelText('消息输入框');
    fireEvent.keyDown(composer, { key: 'Enter', shiftKey: true });
    expect(bridge.commands).toHaveLength(0);
    fireEvent.keyDown(composer, { key: 'Enter' });

    expect(bridge.commands).toHaveLength(1);
  });

  it('never sends on the Enter that confirms an IME composition', () => {
    const bridge = new ControllableBridge();
    render(<MessageComposer state={connectedRoomState} bridge={bridge} draft="nihao" onDraftChange={vi.fn()} onCommandResult={vi.fn()} />);

    const composer = screen.getByLabelText('消息输入框');
    fireEvent.keyDown(composer, { key: 'Enter', isComposing: true });
    fireEvent.keyDown(composer, { key: 'Enter', keyCode: 229 });
    expect(bridge.commands).toHaveLength(0);

    fireEvent.keyDown(composer, { key: 'Enter' });
    expect(bridge.commands).toHaveLength(1);
  });

  it('sends direct messages to the conversation partner', () => {
    const bridge = new ControllableBridge();
    const dmState: BridgeState = {
      ...connectedRoomState,
      navigation: { page: 'workspace', activeConversation: { kind: 'dm', id: 'B002', title: 'Bob', userCode: 'B002' } }
    };
    render(<MessageComposer state={dmState} bridge={bridge} draft="hey" onDraftChange={vi.fn()} onCommandResult={vi.fn()} />);

    fireEvent.keyDown(screen.getByLabelText('消息输入框'), { key: 'Enter' });
    expect(bridge.commands[0]).toMatchObject({ type: 'chat.sendPrivate', payload: { targetUserCode: 'B002', content: 'hey' } });
  });

  it('uploads a host-registered drop by its id without sending any paths', () => {
    const bridge = new ControllableBridge();
    const onlineDm: BridgeState = {
      ...connectedRoomState,
      edition: 'online',
      onlineFiles: true,
      navigation: { page: 'workspace', activeConversation: { kind: 'dm', id: 'B002', title: 'Bob', userCode: 'B002' } }
    };
    const target = document.createElement('div');
    target.dataset.fileDrop = 'true';
    document.body.append(target);
    const elementFromPoint = document.elementFromPoint;
    document.elementFromPoint = () => target;
    installDesktopRuntime();
    try {
      render(<MessageComposer state={onlineDm} bridge={bridge} draft="" onDraftChange={vi.fn()} onCommandResult={vi.fn()} />);
      act(() => hostEvents.get('chat:drop')?.({ payload: { dropId: 'drop-1', position: { x: 10, y: 10 } } }));

      expect(bridge.commands).toHaveLength(1);
      expect(bridge.commands[0]).toMatchObject({ type: 'onlineFile.dropUpload', payload: { targetUserCode: 'B002', dropId: 'drop-1' } });
      expect(bridge.commands[0].payload).not.toHaveProperty('paths');
    } finally {
      document.elementFromPoint = elementFromPoint;
      target.remove();
      delete window.runtime;
    }
  });

  it('cancels the reply with Esc or its close button', () => {
    const onClearQuote = vi.fn();
    render(<MessageComposer state={connectedRoomState} bridge={new ControllableBridge()} quote={{ displayName: 'Bob', content: 'hello' }}
      onClearQuote={onClearQuote} draft="" onDraftChange={vi.fn()} onCommandResult={vi.fn()} />);

    fireEvent.keyDown(screen.getByLabelText('消息输入框'), { key: 'Escape' });
    fireEvent.click(screen.getByRole('button', { name: '移除引用' }));
    expect(onClearQuote).toHaveBeenCalledTimes(2);
  });

  it('ignores a matching result after unmount', () => {
    const bridge = new ControllableBridge();
    const onDraftChange = vi.fn();
    const onCommandResult = vi.fn();
    const { unmount } = render(<MessageComposer state={connectedRoomState} bridge={bridge} draft="leave" onDraftChange={onDraftChange} onCommandResult={onCommandResult} />);

    fireEvent.click(screen.getByRole('button', { name: '发送消息' }));
    const commandId = bridge.commands[0].id;
    unmount();
    act(() => bridge.publishCommandResult({ id: commandId, ok: true }));

    expect(onCommandResult).not.toHaveBeenCalled();
    expect(onDraftChange).not.toHaveBeenCalled();
  });

  it('keeps the quote read-only and sends it together with the reply', () => {
    const bridge = new ControllableBridge();
    const onDraftChange = vi.fn();
    const { rerender } = render(
      <MessageComposer
        state={connectedRoomState}
        bridge={bridge}
        quote={{ displayName: 'Bob', content: 'hello' }}
        draft="My reply"
        onDraftChange={onDraftChange}
        onCommandResult={vi.fn()}
      />
    );

    expect(screen.getByTestId('composer-quote')).toHaveTextContent('> Bob: hello');
    expect(screen.getByLabelText('消息输入框')).toHaveValue('My reply');
    expect(screen.queryByRole('textbox', { name: 'quoted message' })).not.toBeInTheDocument();

    fireEvent.change(screen.getByLabelText('消息输入框'), { target: { value: 'Edited reply' } });
    rerender(
      <MessageComposer
        state={connectedRoomState}
        bridge={bridge}
        quote={{ displayName: 'Bob', content: 'hello' }}
        draft="Edited reply"
        onDraftChange={onDraftChange}
        onCommandResult={vi.fn()}
      />
    );
    fireEvent.click(screen.getByRole('button', { name: '发送消息' }));

    expect(bridge.commands[0]).toMatchObject({
      type: 'chat.sendRoom',
      payload: { room: 'lobby', content: '> Bob: hello\nEdited reply' }
    });
  });

  it('inserts an emoji at the current cursor position', async () => {
    const bridge = new ControllableBridge();
    const onDraftChange = vi.fn();
    render(<MessageComposer state={connectedRoomState} bridge={bridge} draft="hi" onDraftChange={onDraftChange} onCommandResult={vi.fn()} />);

    const composer = screen.getByLabelText('消息输入框') as HTMLTextAreaElement;
    composer.focus();
    composer.setSelectionRange(1, 1);
    fireEvent.click(screen.getByRole('button', { name: '表情' }));
    expect(screen.getByRole('dialog', { name: '表情选择器' })).toBeInTheDocument();
    fireEvent.click(await screen.findByRole('button', { name: '😀' }));

    expect(onDraftChange).toHaveBeenLastCalledWith('h😀i');
    expect(screen.queryByRole('dialog', { name: '表情选择器' })).not.toBeInTheDocument();
  });

  it('closes the emoji picker with Esc without clearing the reply', async () => {
    const onClearQuote = vi.fn();
    render(<MessageComposer state={connectedRoomState} bridge={new ControllableBridge()} quote={{ displayName: 'Bob', content: 'hello' }}
      onClearQuote={onClearQuote} draft="" onDraftChange={vi.fn()} onCommandResult={vi.fn()} />);

    fireEvent.click(screen.getByRole('button', { name: '表情' }));
    await screen.findByRole('button', { name: '😀' });
    fireEvent.keyDown(screen.getByLabelText('消息输入框'), { key: 'Escape' });

    expect(screen.queryByRole('dialog', { name: '表情选择器' })).not.toBeInTheDocument();
    expect(onClearQuote).not.toHaveBeenCalled();
  });

  it('dispatches chooseUpload for rooms and shows the choosing card', () => {
    const bridge = new ControllableBridge();
    render(<MessageComposer state={connectedRoomState} bridge={bridge} draft="" onDraftChange={vi.fn()} onCommandResult={vi.fn()} />);

    fireEvent.click(screen.getByRole('button', { name: '添加附件' }));

    expect(bridge.commands[0]).toMatchObject({ type: 'attachment.chooseUpload', payload: { room: 'lobby' } });
    expect(screen.getByTestId('upload-cards')).toHaveTextContent('选择中…');
  });

  it.each(['on', 'off'])('shows determinate progress with effects %s and repeated chunk acks', (effects) => {
    document.documentElement.dataset.effects = effects;
    const bridge = new ControllableBridge();
    render(<MessageComposer state={connectedRoomState} bridge={bridge} draft="" onDraftChange={vi.fn()} onCommandResult={vi.fn()} />);
    fireEvent.click(screen.getByRole('button', { name: '添加附件' }));
    const commandId = bridge.commands[0].id;

    act(() => bridge.publishAttachmentEvent({
      type: 'attachment.event', id: commandId,
      payload: { type: 'attachment.init', attachmentId: 'att-1234567890abcdef', uploadId: 'up-1', chunkSize: 48128, chunkIndex: 0, receivedIndexes: [], expiresAt: '2026-09-03T00:00:00Z', content: '', logicalSize: 48128 * 2 }
    }));
    act(() => bridge.publishAttachmentEvent({
      type: 'attachment.event', id: commandId,
      payload: { type: 'attachment.chunk', attachmentId: 'att-1234567890abcdef', chunkIndex: 0, content: '' }
    }));
    act(() => bridge.publishAttachmentEvent({
      type: 'attachment.event', id: `${commandId}-chunk-0`,
      payload: { type: 'attachment.chunk', attachmentId: 'att-1234567890abcdef', chunkIndex: 0, content: '' }
    }));

    const card = screen.getByTestId(`attachment-card-${commandId}`);
    expect(card).toHaveTextContent('上传中');
    expect(card).toHaveTextContent('50.0%');
    expect(card).toHaveTextContent('47.0 KiB / 94.0 KiB');
    expect(card).toHaveTextContent('1 块 / 2 块');
    expect(card).toHaveTextContent('端到端加密');
    expect(card.querySelector('.progress-fill')).toHaveStyle({ transform: 'scaleX(0.5)' });
    expect(card.querySelector('.progress-fill')).not.toHaveClass('progress-fill--indeterminate');
    expect(within(card).getByRole('progressbar')).toHaveAttribute('aria-valuenow', '1');
    expect(within(card).getByRole('progressbar')).toHaveAttribute('aria-valuemax', '2');
  });

  it('shows measurable progress and transfer speed below one percent', () => {
    const time = vi.spyOn(Date, 'now').mockReturnValue(1000);
    const bridge = new ControllableBridge();
    render(<MessageComposer state={connectedRoomState} bridge={bridge} draft="" onDraftChange={vi.fn()} onCommandResult={vi.fn()} />);
    fireEvent.click(screen.getByRole('button', { name: '添加附件' }));
    const commandId = bridge.commands[0].id;
    act(() => bridge.publishAttachmentEvent({ type: 'attachment.event', id: commandId,
      payload: { type: 'attachment.init', attachmentId: 'large-file', uploadId: 'up-1', chunkSize: 48128,
        chunkIndex: 0, receivedIndexes: [], expiresAt: '', content: '', logicalSize: 977743312 } }));
    time.mockReturnValue(2000);
    for (let chunkIndex = 0; chunkIndex < 12; chunkIndex++) {
      act(() => bridge.publishAttachmentEvent({ type: 'attachment.event', id: `${commandId}-chunk-${chunkIndex}`,
        payload: { type: 'attachment.chunk', attachmentId: 'large-file', chunkIndex, content: '' } }));
    }
    const card = screen.getByTestId(`attachment-card-${commandId}`);
    expect(card).toHaveTextContent('0.06%');
    expect(card).toHaveTextContent('564.0 KiB / 932.4 MiB');
    expect(card).toHaveTextContent('564.0 KiB/s');
    expect(within(card).getByRole('progressbar')).toHaveAttribute('aria-valuetext', '0.06%');
  });

  it('marks interrupted uploads as resuming with an indeterminate bar', () => {
    const bridge = new ControllableBridge();
    render(<MessageComposer state={connectedRoomState} bridge={bridge} draft="" onDraftChange={vi.fn()} onCommandResult={vi.fn()} />);
    fireEvent.click(screen.getByRole('button', { name: '添加附件' }));
    const commandId = bridge.commands[0].id;

    act(() => bridge.publishAttachmentEvent({
      type: 'attachment.event', id: commandId,
      payload: { type: 'attachment.init', attachmentId: 'att-1234567890abcdef', uploadId: 'up-1', chunkSize: 48128, chunkIndex: 0, receivedIndexes: [], expiresAt: '2026-09-03T00:00:00Z', content: '' }
    }));
    act(() => bridge.publishAttachmentEvent({
      type: 'attachment.event', id: commandId,
      payload: { type: 'attachment.resume', attachmentId: 'att-1234567890abcdef', receivedIndexes: [0, 1, 2] }
    }));

    const card = screen.getByTestId(`attachment-card-${commandId}`);
    expect(card).toHaveTextContent('续传中');
    expect(card).toHaveTextContent('连接中断，已保存 3 块');
    expect(card.querySelector('.progress-fill')).toHaveClass('progress-fill--indeterminate');
  });

  it('maps attachment errors to copy and dispatches a fresh chooseUpload on retry', () => {
    const bridge = new ControllableBridge();
    render(<MessageComposer state={connectedRoomState} bridge={bridge} draft="" onDraftChange={vi.fn()} onCommandResult={vi.fn()} />);
    fireEvent.click(screen.getByRole('button', { name: '添加附件' }));
    const commandId = bridge.commands[0].id;

    act(() => bridge.publishAttachmentEvent({
      type: 'attachment.event', id: commandId,
      payload: { type: 'attachment.init', attachmentId: 'att-1', uploadId: 'up-1', chunkSize: 48128, chunkIndex: 0, receivedIndexes: [], expiresAt: '2026-09-03T00:00:00Z', content: '' }
    }));
    act(() => bridge.publishAttachmentEvent({
      type: 'attachment.event', id: commandId,
      payload: { type: 'error', code: 'ErrRoomQuotaExceeded', message: 'quota' }
    }));

    const card = screen.getByTestId(`attachment-card-${commandId}`);
    expect(card).toHaveClass('upload-card--failed');
    expect(card).toHaveTextContent('房间附件配额已满（20 GiB）');

    fireEvent.click(within(card).getByRole('button', { name: '重试' }));

    expect(bridge.commands).toHaveLength(2);
    expect(bridge.commands[1]).toMatchObject({ type: 'attachment.chooseUpload', payload: { room: 'lobby' } });
    expect(screen.queryByTestId(`attachment-card-${commandId}`)).not.toBeInTheDocument();
  });

  it('removes a choosing card locally with the close button', () => {
    const bridge = new ControllableBridge();
    render(<MessageComposer state={connectedRoomState} bridge={bridge} draft="" onDraftChange={vi.fn()} onCommandResult={vi.fn()} />);

    fireEvent.click(screen.getByRole('button', { name: '添加附件' }));
    const commandId = bridge.commands[0].id;
    expect(screen.getByTestId(`attachment-card-${commandId}`)).toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: `取消选择 ${commandId}` }));

    expect(screen.queryByTestId(`attachment-card-${commandId}`)).not.toBeInTheDocument();
  });

  it('folds completed uploads out of the card list', () => {
    const bridge = new ControllableBridge();
    render(<MessageComposer state={connectedRoomState} bridge={bridge} draft="" onDraftChange={vi.fn()} onCommandResult={vi.fn()} />);
    fireEvent.click(screen.getByRole('button', { name: '添加附件' }));
    const commandId = bridge.commands[0].id;

    act(() => bridge.publishAttachmentEvent({
      type: 'attachment.event', id: commandId,
      payload: { type: 'attachment.init', attachmentId: 'att-1', uploadId: 'up-1', chunkSize: 48128, chunkIndex: 0, receivedIndexes: [], expiresAt: '2026-09-03T00:00:00Z', content: '', logicalSize: 48128 }
    }));
    act(() => bridge.publishAttachmentEvent({
      type: 'attachment.event', id: commandId,
      payload: { type: 'attachment.chunk', attachmentId: 'att-1', chunkIndex: 0, content: '' }
    }));

    expect(screen.getByTestId(`attachment-card-${commandId}`)).toHaveTextContent('正在校验');
    act(() => bridge.publishAttachmentEvent({
      type: 'attachment.event', id: `${commandId}-commit`,
      payload: { type: 'attachment.commit', attachmentId: 'att-1', content: 'committed' }
    }));
    expect(screen.queryByTestId(`attachment-card-${commandId}`)).not.toBeInTheDocument();
    expect(screen.getByTestId('upload-cards')).toBeInTheDocument();
  });

  it('disables attachments outside room conversations', () => {
    const dmState: BridgeState = {
      ...connectedRoomState,
      navigation: { page: 'workspace', activeConversation: { kind: 'dm', id: 'B002', title: 'Bob', userCode: 'B002' } }
    };
    render(<MessageComposer state={dmState} bridge={new ControllableBridge()} draft="" onDraftChange={vi.fn()} onCommandResult={vi.fn()} />);

    expect(screen.getByRole('button', { name: '添加附件' })).toBeDisabled();
  });

  it('credits chunk acks that arrive under the C++ chunk envelope id', () => {
    const bridge = new ControllableBridge();
    render(<MessageComposer state={connectedRoomState} bridge={bridge} draft="" onDraftChange={vi.fn()} onCommandResult={vi.fn()} />);
    fireEvent.click(screen.getByRole('button', { name: '添加附件' }));
    const commandId = bridge.commands[0].id;

    act(() => bridge.publishAttachmentEvent({
      type: 'attachment.event', id: commandId,
      payload: { type: 'attachment.init', attachmentId: 'att-1', uploadId: 'up-1', chunkSize: 48128, chunkIndex: 0, receivedIndexes: [], expiresAt: '2026-09-03T00:00:00Z', content: '', logicalSize: 48128 * 2 }
    }));
    act(() => bridge.publishAttachmentEvent({
      type: 'attachment.event', id: `${commandId}-chunk-0`,
      payload: { type: 'attachment.chunk', attachmentId: 'att-1', chunkIndex: 0, content: '' }
    }));

    expect(screen.getByTestId(`attachment-card-${commandId}`)).toHaveTextContent('1 块 / 2 块');
  });

  it('hides upload cards that belong to other conversations', () => {
    const bridge = new ControllableBridge();
    const otherRoomState: BridgeState = {
      ...connectedRoomState,
      navigation: { page: 'workspace', activeConversation: { kind: 'room', id: 'general', title: 'General' } }
    };
    const view = render(<MessageComposer state={connectedRoomState} bridge={bridge} draft="" onDraftChange={vi.fn()} onCommandResult={vi.fn()} />);
    fireEvent.click(screen.getByRole('button', { name: '添加附件' }));
    const commandId = bridge.commands[0].id;
    act(() => bridge.publishAttachmentEvent({
      type: 'attachment.event', id: commandId,
      payload: { type: 'attachment.init', attachmentId: 'att-1', uploadId: 'up-1', chunkSize: 48128, chunkIndex: 0, receivedIndexes: [], expiresAt: '2026-09-03T00:00:00Z', content: '' }
    }));
    expect(screen.getByTestId(`attachment-card-${commandId}`)).toBeInTheDocument();

    view.rerender(<MessageComposer state={otherRoomState} bridge={bridge} draft="" onDraftChange={vi.fn()} onCommandResult={vi.fn()} />);
    expect(screen.queryByTestId(`attachment-card-${commandId}`)).not.toBeInTheDocument();

    view.rerender(<MessageComposer state={connectedRoomState} bridge={bridge} draft="" onDraftChange={vi.fn()} onCommandResult={vi.fn()} />);
    expect(screen.getByTestId(`attachment-card-${commandId}`)).toBeInTheDocument();
  });

  it('retries a failed upload into its original room after switching back', () => {
    const bridge = new ControllableBridge();
    const otherRoomState: BridgeState = {
      ...connectedRoomState,
      navigation: { page: 'workspace', activeConversation: { kind: 'room', id: 'general', title: 'General' } }
    };
    const view = render(<MessageComposer state={connectedRoomState} bridge={bridge} draft="" onDraftChange={vi.fn()} onCommandResult={vi.fn()} />);
    fireEvent.click(screen.getByRole('button', { name: '添加附件' }));
    const commandId = bridge.commands[0].id;
    act(() => bridge.publishAttachmentEvent({
      type: 'attachment.event', id: commandId,
      payload: { type: 'error', code: 'ErrRoomQuotaExceeded', message: 'quota' }
    }));

    view.rerender(<MessageComposer state={otherRoomState} bridge={bridge} draft="" onDraftChange={vi.fn()} onCommandResult={vi.fn()} />);
    expect(screen.queryByTestId(`attachment-card-${commandId}`)).not.toBeInTheDocument();

    view.rerender(<MessageComposer state={connectedRoomState} bridge={bridge} draft="" onDraftChange={vi.fn()} onCommandResult={vi.fn()} />);
    fireEvent.click(within(screen.getByTestId(`attachment-card-${commandId}`)).getByRole('button', { name: '重试' }));

    expect(bridge.commands).toHaveLength(2);
    expect(bridge.commands[1]).toMatchObject({ type: 'attachment.chooseUpload', payload: { room: 'lobby' } });
    expect(bridge.commands[1].id).not.toBe(commandId);
  });

  it('unlocks after 15 seconds when the bridge never replies to a send command', () => {
    vi.useFakeTimers();
    try {
      const bridge = new ControllableBridge();
      render(<MessageComposer state={connectedRoomState} bridge={bridge} draft="stuck?" onDraftChange={vi.fn()} onCommandResult={vi.fn()} />);

      const sendButton = screen.getByRole('button', { name: '发送消息' });
      fireEvent.click(sendButton);
      expect(sendButton).toBeDisabled();

      act(() => { vi.advanceTimersByTime(15_000); });
      expect(sendButton).toBeEnabled();
      expect(screen.getByRole('alert')).toHaveTextContent(/15 秒/);
    } finally {
      vi.useRealTimers();
    }
  });

  it('prefixes every line of a multi-line quote so later lines do not leak into the reply', () => {
    const bridge = new ControllableBridge();
    render(
      <MessageComposer
        state={connectedRoomState}
        bridge={bridge}
        quote={{ displayName: 'Bob', content: '第一行\n第二行' }}
        draft="收到"
        onDraftChange={vi.fn()}
        onCommandResult={vi.fn()}
      />
    );

    fireEvent.click(screen.getByRole('button', { name: '发送消息' }));
    expect(bridge.commands[0]).toMatchObject({
      type: 'chat.sendRoom',
      payload: { room: 'lobby', content: '> Bob: 第一行\n> 第二行\n收到' }
    });
  });

  it('opens a keyboard-navigable @ mention picker and inserts the chosen member without sending', () => {
    const bridge = new ControllableBridge();
    const onDraftChange = vi.fn();
    const stateWithMembers: BridgeState = {
      ...connectedRoomState,
      members: [
        { displayName: 'Alice', userCode: 'A001', online: true, admin: false },
        { displayName: 'Bob', userCode: 'B002', online: true, admin: false },
        { displayName: '陈晨', userCode: 'C003', online: true, admin: false }
      ]
    };
    render(<MessageComposer state={stateWithMembers} bridge={bridge} draft="你好 @" onDraftChange={onDraftChange} onCommandResult={vi.fn()} />);

    const textarea = screen.getByLabelText('消息输入框') as HTMLTextAreaElement;
    textarea.setSelectionRange(4, 4);
    fireEvent.select(textarea);

    const picker = screen.getByRole('listbox', { name: '提及成员' });
    expect(within(picker).getByRole('option', { name: /Bob/ })).toBeInTheDocument();
    expect(within(picker).getByRole('option', { name: /陈晨/ })).toBeInTheDocument();

    fireEvent.keyDown(textarea, { key: 'ArrowDown' });
    fireEvent.keyDown(textarea, { key: 'Enter' });

    expect(onDraftChange).toHaveBeenLastCalledWith('你好 @陈晨 ');
    expect(bridge.commands).toHaveLength(0);
  });

  it('triggers image upload when pasting an image with Ctrl+V', () => {
    const bridge = new ControllableBridge();
    const onlineDm: BridgeState = {
      ...connectedRoomState,
      edition: 'online',
      navigation: { page: 'workspace', activeConversation: { kind: 'dm', id: 'B002', title: 'Bob', userCode: 'B002' } }
    };
    render(<MessageComposer state={onlineDm} bridge={bridge} draft="" onDraftChange={vi.fn()} onCommandResult={vi.fn()} />);

    const textarea = screen.getByLabelText('消息输入框');
    fireEvent.paste(textarea, {
      clipboardData: {
        items: [{ kind: 'file', type: 'image/png', getAsFile: () => new File(['png'], 'paste.png', { type: 'image/png' }) }],
        files: []
      }
    });

    expect(bridge.commands[0]).toMatchObject({ type: 'image.chooseUpload', payload: { targetUserCode: 'B002' } });
  });
});
