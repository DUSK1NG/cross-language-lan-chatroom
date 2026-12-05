import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { createFakeBridge } from '../bridge/chatBridge';
import type { BridgeState, CommandResult } from '../bridge/types';
import { WorkspacePage } from './WorkspacePage';

const workspaceState: BridgeState = {
  schemaVersion: 1,
  connection: { phase: 'connected', statusText: 'Connected', retryable: false },
  identity: { displayName: 'Alice', userCode: 'A001', admin: false },
  navigation: { page: 'workspace', activeConversation: { kind: 'room', id: 'lobby', title: 'lobby' } },
  rooms: [
    { roomName: 'lobby', memberCount: 2, unreadCount: 3 },
    { roomName: 'study', memberCount: 4, unreadCount: 0 }
  ],
  directMessages: [{ displayName: 'Bob', userCode: 'B002', unreadCount: 1 }],
  activeMessages: [
    {
      messageId: 'm-1', displayName: 'Alice', userCode: 'A001', time: '10:01',
      content: 'self message', selfMessage: true, systemMessage: false
    },
    {
      messageId: 'm-2', displayName: 'Bob', userCode: 'B002', time: '10:02',
      content: 'A very long message that must remain readable when the viewport is narrow.',
      selfMessage: false, systemMessage: false
    }
  ],
  members: [
    { displayName: 'Alice', userCode: 'A001', online: true, admin: false },
    { displayName: 'Bob', userCode: 'B002', online: true, admin: true }
  ],
  permissions: { activeRoomCanManage: false },
  savedConnection: { serverIp: '127.0.0.1', serverPort: 8888, username: 'Alice', userCode: 'A001', caFile: '' }
};

const manyRooms: BridgeState = {
  ...workspaceState,
  rooms: [...workspaceState.rooms, ...['design', 'ops', 'release', 'random'].map((roomName) => ({ roomName, memberCount: 3, unreadCount: 0 }))]
};

const studyOwner: BridgeState = {
  ...workspaceState,
  navigation: { page: 'workspace', activeConversation: { kind: 'room', id: 'study', title: 'study' } },
  rooms: workspaceState.rooms.map((room) => room.roomName === 'study' ? { ...room, ownerCode: 'a001' } : room),
  permissions: { activeRoomCanManage: true }
};

/** Radix menu triggers open from the keyboard in jsdom (pointer events carry no button state). */
function openMenu(name: string) {
  fireEvent.keyDown(screen.getByRole('button', { name }), { key: 'Enter' });
}

function openInfoPanel() {
  fireEvent.click(screen.getByRole('button', { name: '会话信息' }));
  return screen.getByTestId('member-panel');
}

function matchWidth(maxWidth: number) {
  const original = window.matchMedia;
  window.matchMedia = ((query: string) => {
    const limit = /max-width:\s*(\d+)px/.exec(query);
    return {
      matches: limit ? maxWidth <= Number(limit[1]) : false, media: query, onchange: null,
      addEventListener: () => undefined, removeEventListener: () => undefined,
      addListener: () => undefined, removeListener: () => undefined, dispatchEvent: () => false
    } as MediaQueryList;
  }) as typeof window.matchMedia;
  return () => { window.matchMedia = original; };
}

describe('WorkspacePage', () => {
  afterEach(cleanup);

  it('opens online private chats by user code and shows a rejected lookup in the dialog', async () => {
    const state: BridgeState = { ...workspaceState, edition: 'online', navigation: { page: 'workspace' }, rooms: [], members: [] };
    const bridge = createFakeBridge(state);
    let receiveResult: (result: CommandResult) => void;
    vi.spyOn(bridge, 'subscribeCommandResult').mockImplementation((listener) => {
      receiveResult = listener;
      return () => undefined;
    });
    render(<WorkspacePage bridge={bridge} state={state} />);
    expect(screen.getByText('Bob')).toBeInTheDocument();
    expect(screen.queryByRole('tab', { name: '群聊' })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: '发起私信' }));
    const dialog = screen.getByRole('dialog', { name: '发起私信' });
    fireEvent.change(within(dialog).getByLabelText('对方的用户代码'), { target: { value: 'B999' } });
    fireEvent.click(within(dialog).getByRole('button', { name: '打开会话' }));
    const command = bridge.commands.at(-1)!;
    expect(command).toMatchObject({ type: 'conversation.openPrivate', payload: { userCode: 'B999' } });
    act(() => receiveResult({ id: command.id, ok: false, error: { code: 'user_not_found', message: '找不到该用户代码', source: 'controller', retryable: false } }));
    expect(await within(dialog).findByText('找不到该用户代码')).toBeInTheDocument();
  });

  it('renders the list, chat and identity regions and keeps the identity card outside the message scroller', () => {
    render(<WorkspacePage bridge={createFakeBridge(workspaceState)} state={workspaceState} />);

    expect(screen.getByTestId('conversation-sidebar')).toBeInTheDocument();
    expect(screen.getByRole('img', { name: 'LChat 标识' })).toBeInTheDocument();
    expect(screen.getByRole('tab', { name: '群聊' })).toHaveAttribute('aria-selected', 'true');
    const timeline = screen.getByTestId('message-timeline');
    const identity = screen.getByTestId('identity-card');
    expect(within(screen.getByTestId('conversation-sidebar')).getByTestId('identity-card')).toBe(identity);
    expect(timeline.contains(identity)).toBe(false);
    expect(screen.queryByTestId('member-panel')).not.toBeInTheDocument();
    expect(openInfoPanel()).toHaveAttribute('data-state', 'open');
  });

  it('aligns self messages as a cluster and wraps long content', () => {
    render(<WorkspacePage bridge={createFakeBridge(workspaceState)} state={workspaceState} />);

    expect(screen.getByTestId('message-m-1')).toHaveClass('message--self');
    expect(screen.getByTestId('message-m-2')).toHaveClass('message--peer');
    expect(screen.getByTestId('message-content-m-2')).toHaveClass('message-content--wrap');
  });

  it('lets an online member recall their own message but not someone else\'s', async () => {
    const state: BridgeState = {
      ...workspaceState,
      edition: 'online',
      navigation: { page: 'workspace', activeConversation: { kind: 'group', id: 'g1', title: '撤回群' } },
      groups: [{ id: 'g1', name: '撤回群', role: 'member', memberCount: 2, unreadCount: 0, announcement: '', ownerUserCode: 'A001', invitedByUserCode: '' }],
      rooms: [],
      directMessages: [],
      activeMessages: [
        { messageId: 'm-1', displayName: 'Alice', userCode: 'A001', time: '10:01', content: '自己的消息', selfMessage: true, systemMessage: false },
        { messageId: 'm-2', displayName: 'Bob', userCode: 'B002', time: '10:02', content: '别人的消息', selfMessage: false, systemMessage: false }
      ]
    };
    const bridge = createFakeBridge(state);
    render(<WorkspacePage bridge={bridge} state={state} />);
    fireEvent.keyDown(within(screen.getByLabelText('actions-m-1')).getByRole('button', { name: '更多操作' }), { key: 'Enter' });
    fireEvent.click(await screen.findByRole('menuitem', { name: '撤回' }));
    expect(bridge.commands).toContainEqual(expect.objectContaining({ type: 'message.recall', payload: { messageId: 'm-1' } }));
    expect(within(screen.getByLabelText('actions-m-2')).queryByRole('button', { name: '更多操作' })).not.toBeInTheDocument();
  });

  it('shows member and online counts in the header subtitle', () => {
    render(<WorkspacePage bridge={createFakeBridge(workspaceState)} state={{
      ...workspaceState,
      members: [...workspaceState.members, { displayName: 'Cara', userCode: 'C003', online: false, admin: false }]
    }} />);

    expect(screen.getByText('3 名成员，2 人在线')).toBeInTheDocument();
  });

  it('searches and clears the active conversation history through the bridge', () => {
    const bridge = createFakeBridge(workspaceState);
    render(<WorkspacePage bridge={bridge} state={workspaceState} />);

    fireEvent.click(screen.getByRole('button', { name: '搜索消息' }));
    fireEvent.change(screen.getByRole('textbox', { name: '搜索当前会话' }), { target: { value: 'hello' } });
    fireEvent.click(screen.getByRole('button', { name: '清除消息搜索' }));

    expect(bridge.commands.map(({ type, payload }) => ({ type, payload }))).toEqual([
      { type: 'history.search', payload: { query: 'hello' } },
      { type: 'history.search', payload: { query: '' } }
    ]);
  });

  it('opens the message search with Ctrl+F', () => {
    render(<WorkspacePage bridge={createFakeBridge(workspaceState)} state={workspaceState} />);

    fireEvent.keyDown(window, { key: 'f', ctrlKey: true });

    expect(screen.getByRole('textbox', { name: '搜索当前会话' })).toHaveFocus();
  });

  it('isolates room and direct-message actions through typed bridge commands', () => {
    const bridge = createFakeBridge(workspaceState);

    render(<WorkspacePage bridge={bridge} state={workspaceState} />);
    fireEvent.click(screen.getByRole('button', { name: 'room-study' }));
    fireEvent.mouseDown(screen.getByRole('tab', { name: '私聊' }));
    fireEvent.click(screen.getByRole('button', { name: 'direct-bob' }));

    expect(bridge.commands.map(({ type, payload }) => ({ type, payload }))).toEqual([
      { type: 'conversation.selectRoom', payload: { room: 'study' } },
      { type: 'conversation.selectDirect', payload: { userCode: 'B002' } }
    ]);
  });

  it('separates 群聊 and 私聊 navigation lists', () => {
    const bridge = createFakeBridge(workspaceState);
    const { rerender } = render(<WorkspacePage bridge={bridge} state={workspaceState} />);

    expect(screen.getByRole('button', { name: 'room-study' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'room-lobby' })).toHaveAttribute('aria-current', 'page');
    expect(screen.queryByRole('button', { name: 'direct-bob' })).not.toBeInTheDocument();

    fireEvent.mouseDown(screen.getByRole('tab', { name: '私聊' }));

    expect(screen.getByRole('button', { name: 'direct-bob' })).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'direct-bob' }));
    rerender(<WorkspacePage bridge={bridge} state={{
      ...workspaceState,
      navigation: { page: 'workspace', activeConversation: { kind: 'dm', id: 'B002', title: 'Bob', userCode: 'B002' } }
    }} />);
    expect(screen.getByRole('button', { name: 'direct-bob' })).toHaveAttribute('aria-current', 'page');
    expect(screen.queryByRole('button', { name: 'room-study' })).not.toBeInTheDocument();

    fireEvent.mouseDown(screen.getByRole('tab', { name: '群聊' }));
    expect(screen.getByRole('button', { name: 'room-study' })).toBeInTheDocument();

    fireEvent.mouseDown(screen.getByRole('tab', { name: '全部' }));
    expect(screen.getByRole('button', { name: 'room-study' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'direct-bob' })).toBeInTheDocument();
  });

  it('paginates the LAN room directory without dropping loaded pages', () => {
    const room = (roomName: string) => ({ roomName, memberCount: 2, unreadCount: 0 });
    const firstPage: BridgeState = {
      ...workspaceState,
      rooms: [room('channel-a'), room('channel-b')],
      roomsHasMore: true,
      roomsLoading: false
    };
    const bridge = createFakeBridge(firstPage);
    const { rerender } = render(<WorkspacePage bridge={bridge} state={firstPage} />);

    expect(screen.getByRole('button', { name: 'room-channel-a' })).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: '加载更多频道' }));
    expect(bridge.commands.at(-1)).toMatchObject({ type: 'directory.loadMoreRooms' });

    rerender(<WorkspacePage bridge={bridge} state={{ ...firstPage, roomsLoading: true }} />);
    expect(screen.getByRole('button', { name: '正在加载频道…' })).toBeDisabled();

    rerender(<WorkspacePage bridge={bridge} state={{
      ...firstPage,
      rooms: [...firstPage.rooms, room('channel-c')],
      roomsHasMore: false,
      roomsLoading: false
    }} />);
    expect(screen.getByRole('button', { name: 'room-channel-a' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'room-channel-c' })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: '加载更多频道' })).not.toBeInTheDocument();
  });

  it('opens settings from the identity card and from the main menu', async () => {
    const onSettings = vi.fn();
    render(<WorkspacePage bridge={createFakeBridge(workspaceState)} state={workspaceState} onSettings={onSettings} />);

    fireEvent.click(within(screen.getByTestId('identity-card')).getByRole('button', { name: '设置' }));
    openMenu('打开菜单');
    fireEvent.click(await screen.findByRole('menuitem', { name: '设置' }));

    expect(onSettings).toHaveBeenCalledTimes(2);
  });

  it('opens the info panel with the member list from the header', () => {
    render(<WorkspacePage bridge={createFakeBridge(workspaceState)} state={workspaceState} />);

    const panel = openInfoPanel();
    expect(within(panel).getByText('Bob')).toBeInTheDocument();
  });

  it('switches to a member’s private chat from the info panel', async () => {
    const bridge = createFakeBridge(workspaceState);
    const { rerender } = render(<WorkspacePage bridge={bridge} state={workspaceState} />);

    const panel = openInfoPanel();
    expect(within(panel).queryByRole('button', { name: 'direct-Alice' })).not.toBeInTheDocument();
    fireEvent.click(within(panel).getByRole('button', { name: 'direct-Bob' }));
    expect(bridge.commands).toContainEqual(expect.objectContaining({
      type: 'conversation.openPrivate',
      payload: { displayName: 'Bob', userCode: 'B002' }
    }));
    rerender(<WorkspacePage bridge={bridge} state={{
      ...workspaceState,
      navigation: { page: 'workspace', activeConversation: { kind: 'dm', id: 'B002', title: 'Bob', userCode: 'B002' } }
    }} />);
    expect(screen.getByRole('tab', { name: '私聊' })).toHaveAttribute('aria-selected', 'true');
    expect(screen.getByRole('button', { name: 'direct-bob' })).toHaveAttribute('aria-current', 'page');
    await waitFor(() => expect(screen.queryByTestId('member-panel')).not.toBeInTheDocument());
  });

  it('keeps one read-only quote while leaving the reply editable', () => {
    render(<WorkspacePage bridge={createFakeBridge(workspaceState)} state={workspaceState} />);
    const composer = screen.getByLabelText('消息输入框') as HTMLTextAreaElement;
    fireEvent.change(composer, { target: { value: 'Follow-up' } });
    fireEvent.click(within(screen.getByTestId('message-m-2')).getByRole('button', { name: '回复' }));

    expect(screen.getByTestId('composer-quote')).toHaveTextContent('> Bob: A very long message that must remain readable when the viewport is narrow.');
    expect(composer).toHaveValue('Follow-up');
    expect(composer).toHaveFocus();
    expect(composer.selectionStart).toBe(composer.value.length);
    expect(composer.selectionEnd).toBe(composer.value.length);

    fireEvent.click(within(screen.getByTestId('message-m-1')).getByRole('button', { name: '回复' }));
    expect(screen.getByTestId('composer-quote')).toHaveTextContent('> Alice: self message');
    expect(screen.getByTestId('composer-quote')).not.toHaveTextContent('Bob');
    expect(composer).toHaveValue('Follow-up');
  });

  it('quotes only the current reply when quoting an already quoted message', () => {
    const quotedWorkspaceState: BridgeState = {
      ...workspaceState,
      activeMessages: [...workspaceState.activeMessages, {
        messageId: 'm-3', displayName: 'Bob', userCode: 'B002', time: '10:03',
        content: '> Alice: HELLO\nHI', selfMessage: false, systemMessage: false
      }]
    };
    render(<WorkspacePage bridge={createFakeBridge(quotedWorkspaceState)} state={quotedWorkspaceState} />);
    const composer = screen.getByLabelText('消息输入框');
    fireEvent.change(composer, { target: { value: 'Follow-up' } });
    fireEvent.click(within(screen.getByTestId('message-m-3')).getByRole('button', { name: '回复' }));

    expect(composer).toHaveValue('Follow-up');
    expect(screen.getByTestId('composer-quote')).toHaveTextContent('> Bob: HI');
  });

  it('replaces the current quote instead of appending another quote', () => {
    render(<WorkspacePage bridge={createFakeBridge(workspaceState)} state={workspaceState} />);
    const composer = screen.getByLabelText('消息输入框') as HTMLTextAreaElement;
    fireEvent.click(within(screen.getByTestId('message-m-1')).getByRole('button', { name: '回复' }));
    fireEvent.click(within(screen.getByTestId('message-m-2')).getByRole('button', { name: '回复' }));

    expect(screen.getByTestId('composer-quote')).toHaveTextContent('> Bob: A very long message that must remain readable when the viewport is narrow.');
    expect(screen.getByTestId('composer-quote')).not.toHaveTextContent('Alice');
    expect(composer).toHaveValue('');
  });

  it('keeps a separate draft for every conversation', () => {
    const bridge = createFakeBridge(workspaceState);
    const { rerender } = render(<WorkspacePage bridge={bridge} state={workspaceState} />);
    fireEvent.change(screen.getByLabelText('消息输入框'), { target: { value: 'lobby draft' } });

    const study: BridgeState = { ...workspaceState, navigation: { page: 'workspace', activeConversation: { kind: 'room', id: 'study', title: 'study' } } };
    rerender(<WorkspacePage bridge={bridge} state={study} />);
    expect(screen.getByLabelText('消息输入框')).toHaveValue('');
    fireEvent.change(screen.getByLabelText('消息输入框'), { target: { value: 'study draft' } });

    rerender(<WorkspacePage bridge={bridge} state={workspaceState} />);
    expect(screen.getByLabelText('消息输入框')).toHaveValue('lobby draft');
    rerender(<WorkspacePage bridge={bridge} state={study} />);
    expect(screen.getByLabelText('消息输入框')).toHaveValue('study draft');
  });

  it('closes the info panel with Escape', async () => {
    render(<WorkspacePage bridge={createFakeBridge(workspaceState)} state={workspaceState} />);
    openInfoPanel();
    fireEvent.keyDown(window, { key: 'Escape' });

    await waitFor(() => expect(screen.queryByTestId('member-panel')).not.toBeInTheDocument());
  });

  it('toggles the info panel from the header', async () => {
    render(<WorkspacePage bridge={createFakeBridge(workspaceState)} state={workspaceState} />);
    const toggle = screen.getByRole('button', { name: '会话信息' });
    fireEvent.click(toggle);

    expect(screen.getByTestId('member-panel')).toHaveAttribute('data-state', 'open');
    expect(toggle).toHaveAttribute('aria-expanded', 'true');

    fireEvent.click(toggle);

    await waitFor(() => expect(screen.queryByTestId('member-panel')).not.toBeInTheDocument());
    expect(toggle).toHaveAttribute('aria-expanded', 'false');
  });

  it('closes the info panel with its close button', async () => {
    render(<WorkspacePage bridge={createFakeBridge(workspaceState)} state={workspaceState} />);
    const panel = openInfoPanel();
    fireEvent.click(within(panel).getByRole('button', { name: '关闭信息面板' }));

    await waitFor(() => expect(screen.queryByTestId('member-panel')).not.toBeInTheDocument());
  });

  it('creates a password-protected private room then refreshes rooms on success', async () => {
    const bridge = createFakeBridge(workspaceState);
    render(<WorkspacePage bridge={bridge} state={workspaceState} />);
    fireEvent.click(screen.getByRole('button', { name: '新建频道' }));
    fireEvent.change(screen.getByLabelText('频道名称'), { target: { value: 'study_group' } });
    expect(screen.queryByLabelText('频道密码（可选）')).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole('switch', { name: '私有频道' }));
    fireEvent.change(screen.getByLabelText('频道密码（可选）'), { target: { value: '讨论密码' } });
    fireEvent.click(screen.getByRole('button', { name: '确认新建频道' }));

    expect(bridge.commands[0]).toMatchObject({
      type: 'room.create',
      payload: { room: 'study_group', isPrivate: true, roomPassword: '讨论密码' }
    });
    await waitFor(() => expect(bridge.commands[1]).toMatchObject({ type: 'directory.refreshRooms', payload: {} }));
    await waitFor(() => expect(screen.queryByRole('dialog', { name: '新建频道' })).not.toBeInTheDocument());
  });

  it('asks for a password before sending a protected room join', async () => {
    const protectedState: BridgeState = {
      ...workspaceState,
      rooms: [...workspaceState.rooms, { roomName: 'protected', memberCount: 1, unreadCount: 0, private: true, passwordRequired: true }]
    };
    const bridge = createFakeBridge(protectedState);
    render(<WorkspacePage bridge={bridge} state={protectedState} />);
    fireEvent.click(screen.getByRole('button', { name: 'room-protected' }));
    expect(bridge.commands).toHaveLength(0);

    const dialog = screen.getByRole('dialog', { name: '加入 #protected' });
    expect(within(dialog).getByRole('button', { name: '加入' })).toBeDisabled();
    fireEvent.change(within(dialog).getByLabelText('频道密码'), { target: { value: '讨论密码' } });
    fireEvent.click(within(dialog).getByRole('button', { name: '加入' }));
    expect(bridge.commands[0]).toMatchObject({
      type: 'conversation.selectRoom', payload: { room: 'protected', roomPassword: '讨论密码' }
    });
    await waitFor(() => expect(dialog).not.toBeInTheDocument());
  });

  it('keeps room details and prevents duplicate submissions until the command resolves', async () => {
    const bridge = createFakeBridge(workspaceState);
    render(<WorkspacePage bridge={bridge} state={workspaceState} />);
    fireEvent.click(screen.getByRole('button', { name: '新建频道' }));
    fireEvent.change(screen.getByLabelText('频道名称'), { target: { value: 'project' } });
    const submit = screen.getByRole('button', { name: '确认新建频道' });
    fireEvent.click(submit);
    fireEvent.click(submit);

    expect(bridge.commands.filter(({ type }) => type === 'room.create')).toHaveLength(1);
    await waitFor(() => expect(screen.queryByRole('dialog', { name: '新建频道' })).not.toBeInTheDocument());
  });

  it('hides the conversation search for short lists and filters longer ones', () => {
    const { unmount } = render(<WorkspacePage bridge={createFakeBridge(workspaceState)} state={workspaceState} />);
    expect(screen.queryByRole('searchbox', { name: '搜索' })).not.toBeInTheDocument();
    unmount();

    render(<WorkspacePage bridge={createFakeBridge(manyRooms)} state={manyRooms} />);
    fireEvent.change(screen.getByRole('searchbox', { name: '搜索' }), { target: { value: 'study' } });
    expect(screen.getByRole('button', { name: 'room-study' })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'room-lobby' })).not.toBeInTheDocument();
  });

  it('focuses the conversation search with Ctrl+K and steps conversations with Ctrl+↓', () => {
    const bridge = createFakeBridge(manyRooms);
    render(<WorkspacePage bridge={bridge} state={manyRooms} />);

    fireEvent.keyDown(window, { key: 'k', ctrlKey: true });
    expect(screen.getByRole('searchbox', { name: '搜索' })).toHaveFocus();

    fireEvent.keyDown(window, { key: 'ArrowDown', ctrlKey: true });
    expect(bridge.commands.at(-1)).toMatchObject({ type: 'conversation.selectRoom' });
    expect(bridge.commands.at(-1)?.payload).not.toEqual({ room: 'lobby' });
  });

  it('opens member administration actions for users when permitted', () => {
    const state = {
      ...workspaceState,
      identity: { ...workspaceState.identity, admin: true },
      members: workspaceState.members.map((member) => member.userCode === 'B002' ? { ...member, admin: false } : member),
    };
    const bridge = createFakeBridge(state);
    render(<WorkspacePage bridge={bridge} state={state} />);

    fireEvent.click(within(openInfoPanel()).getByRole('button', { name: '管理 Bob' }));
    fireEvent.click(screen.getByRole('button', { name: '禁言/解禁' }));

    expect(screen.getByRole('dialog', { name: '确认切换禁言' })).toBeInTheDocument();
    expect(bridge.commands).toHaveLength(0);
    fireEvent.click(screen.getByRole('button', { name: '确认' }));

    expect(bridge.commands).toContainEqual(expect.objectContaining({
      type: 'admin.action', payload: { action: 'mute', targetUserCode: 'B002' }
    }));
  });

  it('lets an administrator resolve a pending member connection from the banner', () => {
    const state: BridgeState = {
      ...workspaceState,
      identity: { ...workspaceState.identity, admin: true },
      connectionApprovals: [{ id: '42', displayName: 'Cara', userCode: 'C003', requestedAt: '2026-08-24T10:00:00Z' }]
    };
    const bridge = createFakeBridge(state);
    render(<WorkspacePage bridge={bridge} state={state} />);

    const banner = screen.getByRole('region', { name: '待审批连接' });
    expect(within(banner).getByText(/Cara#C003/)).toBeInTheDocument();
    expect(screen.queryByRole('dialog', { name: '连接审批' })).not.toBeInTheDocument();
    fireEvent.click(within(banner).getByRole('button', { name: '允许' }));

    expect(bridge.commands).toContainEqual(expect.objectContaining({
      type: 'admin.action',
      payload: { action: 'approve_connection', targetUserCode: 'C003', messageId: '42' }
    }));
  });

  it('shows a new member request as a banner without taking over the screen', () => {
    const state: BridgeState = { ...workspaceState, identity: { ...workspaceState.identity, admin: true }, connectionApprovals: [] };
    const bridge = createFakeBridge(state);
    const { rerender } = render(<WorkspacePage bridge={bridge} state={state} />);
    expect(screen.queryByRole('region', { name: '待审批连接' })).not.toBeInTheDocument();

    rerender(<WorkspacePage bridge={bridge} state={{
      ...state, connectionApprovals: [{ id: '42', displayName: 'Cara', userCode: 'C003', requestedAt: new Date().toISOString() }]
    }} />);

    expect(screen.getByRole('region', { name: '待审批连接' })).toHaveTextContent('Cara#C003');
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    // The composer stays usable while the request waits.
    expect(screen.getByLabelText('消息输入框')).toBeEnabled();
  });

  it('opens the full approval list from the header while the banner stays', async () => {
    const state: BridgeState = {
      ...workspaceState,
      identity: { ...workspaceState.identity, admin: true },
      connectionApprovals: [{ id: '42', displayName: 'Cara', userCode: 'C003', requestedAt: '2026-08-24T10:00:00Z' }]
    };
    render(<WorkspacePage bridge={createFakeBridge(state)} state={state} />);

    fireEvent.click(screen.getByRole('button', { name: /连接审批/ }));
    const dialog = screen.getByRole('dialog', { name: '连接审批' });
    fireEvent.keyDown(dialog, { key: 'Escape' });

    await waitFor(() => expect(screen.queryByRole('dialog', { name: '连接审批' })).not.toBeInTheDocument());
    expect(screen.getByRole('region', { name: '待审批连接' })).toBeInTheDocument();
  });

  it('shows the join code capsule to the owner only, and opens the QR code from it', () => {
    const owner: BridgeState = {
      ...workspaceState,
      identity: { ...workspaceState.identity, admin: true },
      joinCode: { code: 'AB3D', secondsLeft: 200, open: true, manualApproval: false }
    };
    const bridge = createFakeBridge(owner);
    const { unmount } = render(<WorkspacePage bridge={bridge} state={owner} />);
    expect(screen.getByLabelText('当前入房码')).toHaveTextContent('AB3D');

    fireEvent.click(screen.getByRole('button', { name: '显示入房二维码' }));
    expect(screen.getByRole('dialog', { name: '入房二维码' })).toBeInTheDocument();
    expect(bridge.commands).toContainEqual(expect.objectContaining({ type: 'session.joinInvite' }));
    unmount();

    const member: BridgeState = { ...workspaceState, joinCode: { code: 'AB3D', secondsLeft: 200, open: true, manualApproval: false } };
    render(<WorkspacePage bridge={createFakeBridge(member)} state={member} />);
    expect(screen.queryByLabelText('当前入房码')).not.toBeInTheDocument();
  });
  it('keeps the administrator connection approval inbox available when it is empty', () => {
    const state: BridgeState = { ...workspaceState, identity: { ...workspaceState.identity, admin: true }, connectionApprovals: [] };
    render(<WorkspacePage bridge={createFakeBridge(state)} state={state} />);

    fireEvent.click(screen.getByRole('button', { name: '连接审批' }));
    expect(within(screen.getByRole('dialog', { name: '连接审批' })).getByText('没有待确认的连接')).toBeInTheDocument();
  });

  it('opens a member profile with online state and admin badge', () => {
    render(<WorkspacePage bridge={createFakeBridge(workspaceState)} state={workspaceState} />);

    fireEvent.click(within(openInfoPanel()).getByRole('button', { name: '查看 Bob' }));

    const dialog = screen.getByRole('dialog', { name: '成员资料' });
    expect(within(dialog).getByText('Bob#B002')).toBeInTheDocument();
    expect(within(dialog).getByText(/管理员/)).toBeInTheDocument();
    expect(within(dialog).getByText(/在线/)).toBeInTheDocument();
  });

  it('rejects invalid channel names before dispatching creation', () => {
    const bridge = createFakeBridge(workspaceState);
    render(<WorkspacePage bridge={bridge} state={workspaceState} />);

    fireEvent.click(screen.getByRole('button', { name: '新建频道' }));
    fireEvent.change(screen.getByLabelText('频道名称'), { target: { value: 'bad name' } });

    expect(screen.getByLabelText('频道名称')).toHaveAttribute('aria-invalid', 'true');
    expect(screen.getByText(/支持中文、字母、数字、下划线和连字符/)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: '确认新建频道' })).toBeDisabled();
    expect(bridge.commands).toHaveLength(0);
  });

  it('shows completion feedback for channel actions', async () => {
    const state = studyOwner;
    render(<WorkspacePage bridge={createFakeBridge(state)} state={state} />);

    openMenu('更多');
    fireEvent.click(await screen.findByRole('menuitem', { name: '频道管理' }));
    const dialog = screen.getByRole('dialog', { name: '频道管理' });
    fireEvent.change(within(dialog).getByRole('textbox', { name: '成员代码' }), { target: { value: 'B003' } });
    fireEvent.click(within(dialog).getByRole('button', { name: '邀请成员' }));

    expect(await within(dialog).findByRole('status')).toHaveTextContent('操作成功');
  });

  it('reports online members rather than total member records', () => {
    const state = {
      ...workspaceState,
      members: [...workspaceState.members, { displayName: 'Cara', userCode: 'C003', online: false, admin: false }]
    };
    render(<WorkspacePage bridge={createFakeBridge(state)} state={state} />);

    expect(within(openInfoPanel()).getByLabelText('在线成员数量')).toHaveTextContent('2');
  });

  it('alternates between the list and the chat in a narrow window', () => {
    const restore = matchWidth(600);
    try {
      const bridge = createFakeBridge(workspaceState);
      render(<WorkspacePage bridge={bridge} state={workspaceState} />);

      expect(screen.getByTestId('conversation-sidebar')).toBeInTheDocument();
      expect(screen.queryByTestId('message-timeline')).not.toBeInTheDocument();
      fireEvent.click(screen.getByRole('button', { name: 'room-study' }));

      expect(screen.getByTestId('message-timeline')).toBeInTheDocument();
      expect(screen.queryByTestId('conversation-sidebar')).not.toBeInTheDocument();
      fireEvent.click(screen.getByRole('button', { name: '返回会话列表' }));
      expect(screen.getByTestId('conversation-sidebar')).toBeInTheDocument();
    } finally {
      restore();
    }
  });

  it('overlays the info panel with a scrim below 900px', async () => {
    const restore = matchWidth(820);
    try {
      render(<WorkspacePage bridge={createFakeBridge(workspaceState)} state={workspaceState} />);
      expect(screen.queryByRole('button', { name: '返回会话列表' })).not.toBeInTheDocument();
      const panel = openInfoPanel();
      expect(panel.className).toContain('absolute');
    } finally {
      restore();
    }
  });

  it('dispatches channel invite and removal actions from channel management', async () => {
    const state = studyOwner;
    const bridge = createFakeBridge(state);
    render(<WorkspacePage bridge={bridge} state={state} />);

    fireEvent.click(within(openInfoPanel()).getByRole('button', { name: '频道管理' }));
    const dialog = screen.getByRole('dialog', { name: '频道管理' });
    fireEvent.change(within(dialog).getByRole('textbox', { name: '成员代码' }), { target: { value: 'B002' } });
    fireEvent.click(within(dialog).getByRole('button', { name: '邀请成员' }));
    await waitFor(() => expect(within(dialog).getByRole('status')).toHaveTextContent('操作成功'));
    fireEvent.change(within(dialog).getByRole('textbox', { name: '成员代码' }), { target: { value: 'B003' } });
    fireEvent.click(within(dialog).getByRole('button', { name: '移除成员' }));

    expect(bridge.commands).toEqual(expect.arrayContaining([
      expect.objectContaining({ type: 'room.action', payload: { action: 'invite', room: 'study', targetUserCode: 'B002' } }),
      expect.objectContaining({ type: 'room.action', payload: { action: 'remove_member', room: 'study', targetUserCode: 'B003' } })
    ]));
  });

  it('asks for confirmation before deleting a channel', async () => {
    const state = studyOwner;
    const bridge = createFakeBridge(state);
    render(<WorkspacePage bridge={bridge} state={state} />);

    fireEvent.click(within(openInfoPanel()).getByRole('button', { name: '频道管理' }));
    const dialog = screen.getByRole('dialog', { name: '频道管理' });
    fireEvent.mouseDown(within(dialog).getByRole('tab', { name: '危险操作' }));
    fireEvent.click(within(dialog).getByRole('button', { name: '删除频道' }));
    expect(bridge.commands.some(({ type }) => type === 'room.action')).toBe(false);
    await act(async () => { fireEvent.click(within(dialog).getByRole('button', { name: '确认删除 #study' })); });

    expect(bridge.commands).toContainEqual(expect.objectContaining({ type: 'room.action', payload: { action: 'delete', room: 'study' } }));
  });

  it('queues messages offline with 等待网络 and auto-flushes them in order when reconnected', () => {
    const offlineState: BridgeState = {
      ...workspaceState,
      connection: { phase: 'reconnecting', statusText: '重连中', retryable: true }
    };
    const bridge = createFakeBridge(offlineState);
    const { rerender } = render(<WorkspacePage bridge={bridge} state={offlineState} />);

    const composer = screen.getByLabelText('消息输入框');
    fireEvent.change(composer, { target: { value: '离线消息1' } });
    fireEvent.keyDown(composer, { key: 'Enter' });
    fireEvent.change(composer, { target: { value: '离线消息2' } });
    fireEvent.keyDown(composer, { key: 'Enter' });

    expect(bridge.commands.filter(({ type }) => type === 'chat.sendRoom')).toHaveLength(0);
    expect(screen.getAllByText('等待网络')).toHaveLength(2);
    expect(screen.getByText('离线消息1')).toBeInTheDocument();
    expect(screen.getByText('离线消息2')).toBeInTheDocument();

    rerender(<WorkspacePage bridge={bridge} state={workspaceState} />);
    const sent = bridge.commands.filter(({ type }) => type === 'chat.sendRoom');
    expect(sent.map(({ payload }) => payload.content)).toEqual(['离线消息1', '离线消息2']);
  });

  it('reveals and focuses sidebar search on Ctrl+K even when the conversation list is short', () => {
    render(<WorkspacePage bridge={createFakeBridge(workspaceState)} state={workspaceState} />);

    expect(screen.queryByRole('searchbox', { name: '搜索' })).not.toBeInTheDocument();
    fireEvent.keyDown(window, { key: 'k', ctrlKey: true });

    const search = screen.getByRole('searchbox', { name: '搜索' });
    expect(search).toBeInTheDocument();
    expect(search).toHaveFocus();
  });

  it('deduplicates activeMessages and outbox by messageId when server push arrives before commandResult', () => {
    const bridge = createFakeBridge(workspaceState);
    // Hold commandResult so the optimistic outbox entry stays pending when the server echo arrives.
    const dispatched: Array<{ id: string; type: string; payload: Record<string, unknown> }> = [];
    vi.spyOn(bridge, 'dispatch').mockImplementation((command) => {
      dispatched.push(command as { id: string; type: string; payload: Record<string, unknown> });
    });

    const { rerender } = render(<WorkspacePage bridge={bridge} state={workspaceState} />);
    const composer = screen.getByLabelText('消息输入框');
    fireEvent.change(composer, { target: { value: '抢先回推的消息' } });
    fireEvent.keyDown(composer, { key: 'Enter' });

    const sentCmd = dispatched.find((cmd) => cmd.type === 'chat.sendRoom');
    expect(sentCmd).toBeDefined();
    const timeline = screen.getByTestId('message-timeline');
    expect(within(timeline).getAllByText('抢先回推的消息')).toHaveLength(1);

    // Server push delivers the persisted message with the same messageId before commandResult resolves.
    const pushedState: BridgeState = {
      ...workspaceState,
      activeMessages: [
        ...workspaceState.activeMessages,
        {
          messageId: sentCmd!.id,
          displayName: 'Alice',
          userCode: 'A001',
          time: '10:02',
          content: '抢先回推的消息',
          selfMessage: true,
          systemMessage: false,
          deliveryState: 'sent'
        }
      ]
    };
    rerender(<WorkspacePage bridge={bridge} state={pushedState} />);

    expect(within(timeline).getAllByText('抢先回推的消息')).toHaveLength(1);
    expect(timeline.querySelectorAll(`[data-testid="message-${sentCmd!.id}"]`)).toHaveLength(1);
  });

  it('recovers flushing offline messages after 15s timeout without tight retry loops and retries on next reconnect', () => {
    vi.useFakeTimers();
    try {
      const offlineState: BridgeState = {
        ...workspaceState,
        connection: { phase: 'reconnecting', statusText: '重连中', retryable: true }
      };
      const bridge = createFakeBridge(offlineState);
      const sentCommands: Array<{ id: string; type: string; payload: Record<string, unknown> }> = [];
      vi.spyOn(bridge, 'dispatch').mockImplementation((command) => {
        if (command.type === 'chat.sendRoom') {
          sentCommands.push(command as { id: string; type: string; payload: Record<string, unknown> });
        }
        // Intentionally never emit commandResult to simulate a mid-flush disconnect.
      });

      const { rerender } = render(<WorkspacePage bridge={bridge} state={offlineState} />);
      const composer = screen.getByLabelText('消息输入框');
      fireEvent.change(composer, { target: { value: '断线重发防卡死' } });
      fireEvent.keyDown(composer, { key: 'Enter' });
      expect(screen.getByText('等待网络')).toBeInTheDocument();

      // Reconnect triggers auto-flush; message enters queued ("发送中") state.
      rerender(<WorkspacePage bridge={bridge} state={workspaceState} />);
      expect(sentCommands).toHaveLength(1);
      expect(screen.queryByText('等待网络')).not.toBeInTheDocument();

      // After 15 seconds with no commandResult, flushingIds releases and state reverts to waiting.
      act(() => { vi.advanceTimersByTime(15_000); });
      expect(screen.getByText('等待网络')).toBeInTheDocument();
      // Must NOT spin into an immediate retry storm while still on the same connected cycle.
      expect(sentCommands).toHaveLength(1);

      // Next disconnect -> reconnect cycle cleanly retries the recovered message.
      rerender(<WorkspacePage bridge={bridge} state={offlineState} />);
      rerender(<WorkspacePage bridge={bridge} state={workspaceState} />);
      expect(sentCommands).toHaveLength(2);
    } finally {
      vi.useRealTimers();
    }
  });
});
