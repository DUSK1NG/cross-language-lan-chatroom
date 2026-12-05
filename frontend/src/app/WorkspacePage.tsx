import { useCallback, useEffect, useMemo, useRef, useState, type DragEvent } from 'react';
import { AnimatePresence, motion } from 'framer-motion';
import { AlertTriangle, ArrowLeftRight, CheckCircle2, Globe, Settings, Upload, Wifi } from 'lucide-react';

import { createCommand } from '../bridge/chatBridge';
import type { BridgeState, ChatBridgeClient, ConnectionApprovalRequest, MemberSummary, MessageItem } from '../bridge/types';
import { ConversationSidebar } from '../components/sidebar/ConversationSidebar';
import { buildEntries, isActive, type ConversationFilter } from '../components/sidebar/conversations';
import { ApprovalBanner } from '../components/chat/ApprovalBanner';
import { ChatHeader } from '../components/chat/ChatHeader';
import { ConnectionBanner } from '../components/chat/ConnectionBanner';
import { MessageList, conversationKey } from '../components/chat/MessageList';
import { parseQuote } from '../components/chat/MessageBubble';
import { Composer, type QuoteDraft } from '../components/composer/Composer';
import { InfoPanel } from '../components/shell/InfoPanel';
import { ResizeHandle, useSidebarWidth } from '../components/shell/ResizeHandle';
import { ApprovalDialog } from '../components/dialogs/ApprovalDialog';
import { JoinQrDialog } from '../components/dialogs/JoinQrDialog';
import { OnlineGroupInfo, OnlineGroupTools } from '../components/dialogs/OnlineGroups';
import { AdminConfirmDialog, CreateRoomDialog, JoinRoomDialog, MemberDialog, RoomManageDialog, StartPrivateDialog, type AdminAction, type RoomAction, type RoomManageTab } from '../components/dialogs/RoomDialogs';
import { toggleConversationMuted, useAppSettings } from '../state/appSettings';
import { Avatar } from '../components/ui/avatar';
import { Button } from '../components/ui/button';
import { IconButton } from '../components/ui/icon-button';
import { DropdownMenu, type MenuItem } from '../components/ui/menu';
import type { CommandFeedbackProps } from '../components/CommandFeedback';
import { useHotkeys } from '../hooks/useHotkeys';
import { compactQuery, narrowQuery, useMediaQuery } from '../hooks/useMediaQuery';
import { cn } from '../lib/cn';
import { ease } from '../lib/motion';

type WorkspacePageProps = {
  bridge: ChatBridgeClient;
  state: BridgeState;
  onSettings?: () => void;
  onReconnect?: () => void;
  onSwitchMode?: (target: 'online' | 'lan' | 'mode') => void;
  theme?: 'dark' | 'light';
  /** Drafts owned by the shell, so leaving this page does not throw the text away. */
  drafts?: Record<string, string>;
  onDraftChange?: (key: string, value: string) => void;
};

type OutboxItem = {
  id: string;
  pendingCommandId?: string;
  conversationKey: string;
  kind: 'room' | 'group' | 'dm';
  target: string;
  content: string;
  deliveryState: 'queued' | 'waiting';
  time: string;
  createdAt: string;
};

const FLUSH_TIMEOUT_MS = 15_000;

function currentClockTime() {
  const now = new Date();
  return `${String(now.getHours()).padStart(2, '0')}:${String(now.getMinutes()).padStart(2, '0')}`;
}

const idle: CommandFeedbackProps = { status: 'idle', message: '' };

/** Subscribe once to the result of one command; returns an unsubscribe. */
function onResult(bridge: ChatBridgeClient, id: string, handle: (ok: boolean, message?: string) => void) {
  const unsubscribe = bridge.subscribeCommandResult((result) => {
    if (result.id !== id) return;
    unsubscribe();
    handle(result.ok, result.error?.message);
  });
  return unsubscribe;
}

/**
 * Three-column workspace (spec §2): conversation list (260–420px, resizable) · chat ·
 * optional 340px info panel. <900px the panel overlays; <700px list and chat alternate.
 */
export function WorkspacePage({ bridge, state, onSettings, onReconnect, onSwitchMode, theme = 'dark', drafts: shellDrafts, onDraftChange }: WorkspacePageProps) {
  const narrow = useMediaQuery(narrowQuery);
  const compact = useMediaQuery(compactQuery);
  const [sidebarWidth, setSidebarWidth] = useSidebarWidth();
  const [phoneView, setPhoneView] = useState<'list' | 'chat'>('list');
  const online = state.edition === 'online';
  const [filter, setFilter] = useState<ConversationFilter>(online ? 'all' : 'rooms');
  useEffect(() => {
    setFilter(online ? 'all' : 'rooms');
  }, [online]);
  const [groupTools, setGroupTools] = useState(false);
  const [infoOpen, setInfoOpen] = useState(false);
  const [searchOpen, setSearchOpen] = useState(false);
  const [historyQuery, setHistoryQuery] = useState('');
  const [localDrafts, setLocalDrafts] = useState<Record<string, string>>({});
  const [quote, setQuote] = useState<QuoteDraft | null>(null);
  const [focusToken, setFocusToken] = useState(0);
  const [searchFocusToken, setSearchFocusToken] = useState(0);
  const [uploadToken, setUploadToken] = useState(0);
  const [outbox, setOutbox] = useState<OutboxItem[]>([]);
  const outboxSeq = useRef(0);
  const flushingIds = useRef(new Set<string>());
  const flushTimers = useRef(new Map<string, number>());
  const flushDeferredIds = useRef(new Set<string>());
  const [dragging, setDragging] = useState(false);
  const sendAnchor = useRef<HTMLFormElement>(null);

  const [createOpen, setCreateOpen] = useState(false);
  const [createPending, setCreatePending] = useState(false);
  const [createFeedback, setCreateFeedback] = useState(idle);
  const [privateOpen, setPrivateOpen] = useState(false);
  const [privateFeedback, setPrivateFeedback] = useState(idle);
  const [joinRoom, setJoinRoom] = useState<string | null>(null);
  const [joinPending, setJoinPending] = useState(false);
  const [joinFeedback, setJoinFeedback] = useState(idle);
  const [manageOpen, setManageOpen] = useState(false);
  const [managePending, setManagePending] = useState(false);
  const [manageFeedbacks, setManageFeedbacks] = useState<Record<RoomManageTab, CommandFeedbackProps>>({
    members: idle, password: idle, danger: idle
  });
  const settings = useAppSettings();
  const mutedKeys = useMemo(() => new Set(settings.mutedConversations), [settings.mutedConversations]);
  const handleToggleMute = useCallback((conversationKey: string) => {
    toggleConversationMuted(conversationKey);
  }, []);
  const autoDownloadedIds = useRef(new Set<string>());
  useEffect(() => {
    if (!settings.autoReceiveOwnDevices) return;
    const ownCode = state.identity.userCode.toLowerCase();
    const isSelfChat = state.navigation.activeConversation?.kind === 'dm'
      && state.navigation.activeConversation.selfDevice === true;
    for (const msg of state.activeMessages) {
      const att = msg.attachment;
      if (!att || att.status !== 'available') continue;
      if (!isSelfChat && msg.userCode.toLowerCase() !== ownCode) continue;
      if (autoDownloadedIds.current.has(att.attachmentId)) continue;
      autoDownloadedIds.current.add(att.attachmentId);
      bridge.dispatch(createCommand('attachment.download', { attachmentId: att.attachmentId, chunkIndex: 0 }));
    }
  }, [settings.autoReceiveOwnDevices, state.activeMessages, state.identity.userCode, state.navigation.activeConversation, bridge]);
  const [approvalsOpen, setApprovalsOpen] = useState(false);
  const [qrOpen, setQrOpen] = useState(false);
  const [profile, setProfile] = useState<MemberSummary | null>(null);
  const [pendingAdmin, setPendingAdmin] = useState<{ action: AdminAction; member: MemberSummary } | null>(null);
  const [adminPending, setAdminPending] = useState(false);
  const [adminFeedback, setAdminFeedback] = useState(idle);
  const subscriptions = useRef(new Set<() => void>());
  useEffect(() => () => {
    subscriptions.current.forEach((unsubscribe) => unsubscribe());
    flushTimers.current.forEach((timer) => window.clearTimeout(timer));
    flushTimers.current.clear();
  }, []);
  const track = (unsubscribe: () => void) => {
    subscriptions.current.add(unsubscribe);
    return () => { subscriptions.current.delete(unsubscribe); unsubscribe(); };
  };

  const active = state.navigation.activeConversation;
  const activeGroup = active?.kind === 'group' ? state.groups?.find(({ id }) => id === active.id) : undefined;
  const key = conversationKey(state);
  const activeRoom = active?.kind === 'room' ? active.id : '';
  const room = state.rooms.find(({ roomName }) => roomName === activeRoom);
  const canManageRoom = Boolean(activeRoom && activeRoom !== 'lobby' && (state.identity.admin || state.permissions.activeRoomCanManage));
  const canAdministerRoom = state.identity.admin || room?.ownerCode?.toLowerCase() === state.identity.userCode.toLowerCase();
  const canEditRoomRoles = Boolean(state.lanRoomRoles && canAdministerRoom);
  const canModerateRoom = Boolean(state.lanRoomRoles && canManageRoom);
  const approvals = state.connectionApprovals ?? [];

  // Unread a conversation had just before it was opened (the bridge zeroes it on selection).
  const unreadSnapshot = useRef(new Map<string, number>());
  const entryKey = useRef(key);
  const entryUnread = useRef(0);
  if (entryKey.current !== key) {
    entryUnread.current = unreadSnapshot.current.get(key) ?? 0;
    entryKey.current = key;
  }
  useEffect(() => {
    const snapshot = new Map<string, number>();
    state.rooms.forEach((room) => snapshot.set(`room:${room.roomName}`, room.unreadCount));
    state.directMessages.forEach((direct) => snapshot.set(`dm:${direct.userCode}`, direct.unreadCount));
    state.groups?.forEach((group) => snapshot.set(`group:${group.id}`, group.unreadCount));
    unreadSnapshot.current = snapshot;
  }, [state.rooms, state.directMessages, state.groups]);

  // Per-conversation drafts; switching conversations restores each one and drops the reply.
  const drafts = shellDrafts ?? localDrafts;
  const draft = drafts[key] ?? '';
  const setDraft = useCallback((value: string) => {
    if (onDraftChange) { onDraftChange(key, value); return; }
    setLocalDrafts((current) => ({ ...current, [key]: value }));
  }, [key, onDraftChange]);
  useEffect(() => { setQuote(null); setHistoryQuery(''); setSearchOpen(false); setManageOpen(false); }, [key]);

  const selectFromList = () => { if (narrow) setPhoneView('chat'); };

  const startDirect = (member: MemberSummary) => {
    bridge.dispatch(createCommand('conversation.openPrivate', { displayName: member.displayName, userCode: member.userCode }));
    if (!online) setFilter('direct');
    setInfoOpen(false);
    setProfile(null);
    selectFromList();
  };

  const quoteMessage = useCallback((message: MessageItem) => {
    setQuote({ displayName: message.displayName, content: parseQuote(message.content).body });
    setFocusToken((token) => token + 1);
  }, []);
  // 在线版：普通成员也能撤回自己的消息，管理权则来自群角色；局域网版沿用房间管理员/作者规则。
  const canRecall = useCallback((message: MessageItem) => state.identity.admin && !online
    || message.selfMessage
    || (!online && canModerateRoom), [online, state.identity.admin, canModerateRoom]);

  const updateHistoryQuery = (query: string) => {
    setHistoryQuery(query);
    bridge.dispatch(createCommand('history.search', { query }));
  };

  const submitCreate = (room: string, isPrivate: boolean, roomPassword: string, reset: () => void) => {
    const command = createCommand('room.create', { room, isPrivate, ...(roomPassword ? { roomPassword } : {}) });
    setCreatePending(true);
    setCreateFeedback({ status: 'pending', message: '正在创建频道…' });
    const stop = track(onResult(bridge, command.id, (ok, message) => {
      stop();
      setCreatePending(false);
      if (!ok) { setCreateFeedback({ status: 'error', message: message ?? '创建频道失败。' }); return; }
      bridge.dispatch(createCommand('directory.refreshRooms', {}));
      reset();
      setCreateFeedback(idle);
      setCreateOpen(false);
      selectFromList();
    }));
    bridge.dispatch(command);
  };

  const openJoin = (room: string) => {
    setJoinFeedback(idle);
    setJoinRoom(room);
  };

  const submitJoin = (room: string, roomPassword: string) => {
    const command = createCommand('conversation.selectRoom', { room, roomPassword });
    setJoinPending(true);
    setJoinFeedback({ status: 'pending', message: '正在验证频道密码…' });
    const stop = track(onResult(bridge, command.id, (ok, message) => {
      stop();
      setJoinPending(false);
      if (!ok) {
        setJoinFeedback({ status: 'error', message: message ?? '无法加入频道。' });
        return;
      }
      setJoinRoom(null);
      selectFromList();
    }));
    bridge.dispatch(command);
  };

  const roomAction = (action: RoomAction, memberCode: string, reset: () => void, roomPassword?: string) => {
    if (!activeRoom || managePending) return;
    const targetTab: RoomManageTab = action === 'set_password' ? 'password' : action === 'delete' ? 'danger' : 'members';
    const command = createCommand('room.action', { action, room: activeRoom, ...(memberCode ? { targetUserCode: memberCode } : {}), ...(roomPassword === undefined ? {} : { roomPassword }) });
    setManagePending(true);
    setManageFeedbacks((current) => ({ ...current, [targetTab]: { status: 'pending', message: '正在执行操作…' } }));
    const stop = track(onResult(bridge, command.id, (ok, message) => {
      stop();
      setManagePending(false);
      if (!ok) {
        setManageFeedbacks((current) => ({ ...current, [targetTab]: { status: 'error', message: message ?? '操作失败。' } }));
        return;
      }
      reset();
      setManageFeedbacks((current) => ({ ...current, [targetTab]: { status: 'success', message: '操作成功。' } }));
      if (action === 'delete') {
        setManageOpen(false);
        if (!state.lanRoomRoles) bridge.dispatch(createCommand('conversation.selectRoom', { room: 'lobby' }));
      }
    }));
    bridge.dispatch(command);
  };

  const confirmAdmin = () => {
    if (!pendingAdmin || adminPending) return;
    const command = createCommand('admin.action', { action: pendingAdmin.action, targetUserCode: pendingAdmin.member.userCode });
    setAdminPending(true);
    setAdminFeedback({ status: 'pending', message: '正在执行操作…' });
    const stop = track(onResult(bridge, command.id, (ok, message) => {
      stop();
      setAdminPending(false);
      setPendingAdmin(null);
      setAdminFeedback(ok ? { status: 'success', message: '操作成功。' } : { status: 'error', message: message ?? '操作失败。' });
    }));
    bridge.dispatch(command);
  };

  const resolveApproval = (request: ConnectionApprovalRequest, approve: boolean) => {
    bridge.dispatch(createCommand('admin.action', { action: approve ? 'approve_connection' : 'deny_connection', targetUserCode: request.userCode, messageId: request.id }));
  };

  const openManage = () => { setManageFeedbacks({ members: idle, password: idle, danger: idle }); setManageOpen(true); };
  const openCreate = () => { setCreateFeedback(idle); setCreateOpen(true); };
  const openPrivate = () => { setPrivateFeedback(idle); setPrivateOpen(true); };
  const submitPrivate = (userCode: string) => {
    const command = createCommand('conversation.openPrivate', { userCode });
    setPrivateFeedback({ status: 'pending', message: '正在查找用户…' });
    const stop = track(onResult(bridge, command.id, (ok, message) => {
      stop();
      if (!ok) { setPrivateFeedback({ status: 'error', message: message ?? '无法打开私信。' }); return; }
      setPrivateOpen(false);
      selectFromList();
    }));
    bridge.dispatch(command);
  };
  const refresh = () => {
    if (!online) bridge.dispatch(createCommand('directory.refreshRooms', {}));
    if (state.onlineGroups) bridge.dispatch(createCommand('directory.refreshGroups', {}));
    bridge.dispatch(createCommand('directory.refreshUsers', {}));
  };

  const order = useMemo(() => buildEntries(state, filter, ''), [state, filter]);
  const stepConversation = (delta: number) => {
    if (joinRoom !== null || order.length === 0) return;
    const current = order.findIndex((entry) => isActive(entry, active));
    const next = order[(current + delta + order.length) % order.length];
    if (next.kind === 'room' && next.room.passwordRequired && !isActive(next, active)) {
      openJoin(next.room.roomName);
      return;
    }
    bridge.dispatch(next.kind === 'room'
      ? createCommand('conversation.selectRoom', { room: next.room.roomName })
      : next.kind === 'group' ? createCommand('conversation.selectGroup', { groupId: next.group.id })
      : createCommand('conversation.selectDirect', { userCode: next.direct.userCode }));
  };

  const queueOffline = useCallback((content: string) => {
    if (!active) return;
    const target = active.kind === 'dm' ? active.userCode : active.id;
    const id = `offline-${Date.now()}-${++outboxSeq.current}`;
    setOutbox((current) => [...current, {
      id, conversationKey: key, kind: active.kind, target, content,
      deliveryState: 'waiting', time: currentClockTime(), createdAt: new Date().toISOString()
    }]);
  }, [active, key]);

  const recordOptimisticSend = useCallback((commandId: string, content: string) => {
    if (!active) return;
    const target = active.kind === 'dm' ? active.userCode : active.id;
    setOutbox((current) => [...current, {
      id: commandId, conversationKey: key, kind: active.kind, target, content,
      deliveryState: 'queued', time: currentClockTime(), createdAt: new Date().toISOString()
    }]);
  }, [active, key]);

  const settleOptimisticSend = useCallback((commandId: string) => {
    setOutbox((current) => current.filter((item) => item.id !== commandId));
  }, []);

  // Clear per-connection-cycle deferred retry flags whenever connection leaves connected.
  useEffect(() => {
    if (state.connection.phase !== 'connected') {
      flushDeferredIds.current.clear();
    }
  }, [state.connection.phase]);

  // Prune any outbox item once the server push with matching messageId has already arrived.
  useEffect(() => {
    if (outbox.length === 0 || state.activeMessages.length === 0) return;
    const arrivedIds = new Set(state.activeMessages.map((msg) => msg.messageId));
    const matched = outbox.filter((item) => item.conversationKey === key
      && (arrivedIds.has(item.id) || (item.pendingCommandId ? arrivedIds.has(item.pendingCommandId) : false)));
    if (matched.length === 0) return;
    const matchedIds = new Set(matched.map((item) => item.id));
    for (const id of matchedIds) {
      flushingIds.current.delete(id);
      flushDeferredIds.current.delete(id);
      const timer = flushTimers.current.get(id);
      if (timer !== undefined) {
        window.clearTimeout(timer);
        flushTimers.current.delete(id);
      }
    }
    setOutbox((current) => current.filter((item) => !matchedIds.has(item.id)));
  }, [key, outbox, state.activeMessages]);

  // Automatically flush offline queued messages in FIFO order once connected,
  // with a 15s timeout recovery so mid-flush disconnects never wedge flushingIds.
  useEffect(() => {
    if (state.connection.phase !== 'connected') return;
    const waiting = outbox.filter((item) => item.deliveryState === 'waiting'
      && !flushingIds.current.has(item.id)
      && !flushDeferredIds.current.has(item.id));
    if (waiting.length === 0) return;
    for (const item of waiting) {
      flushingIds.current.add(item.id);
      const command = item.kind === 'room'
        ? createCommand('chat.sendRoom', { room: item.target, content: item.content })
        : item.kind === 'group'
          ? createCommand('chat.sendGroup', { groupId: item.target, content: item.content })
          : createCommand('chat.sendPrivate', { targetUserCode: item.target, content: item.content });
      setOutbox((current) => current.map((entry) => (entry.id === item.id
        ? { ...entry, pendingCommandId: command.id, deliveryState: 'queued' }
        : entry)));
      const clearTimer = () => {
        const timer = flushTimers.current.get(item.id);
        if (timer !== undefined) {
          window.clearTimeout(timer);
          flushTimers.current.delete(item.id);
        }
      };
      const stop = track(onResult(bridge, command.id, (ok) => {
        clearTimer();
        stop();
        flushingIds.current.delete(item.id);
        if (!ok) flushDeferredIds.current.add(item.id);
        setOutbox((current) => (ok
          ? current.filter((entry) => entry.id !== item.id)
          : current.map((entry) => (entry.id === item.id ? { ...entry, deliveryState: 'waiting' } : entry))));
      }));
      const timer = window.setTimeout(() => {
        flushTimers.current.delete(item.id);
        stop();
        if (!flushingIds.current.delete(item.id)) return;
        flushDeferredIds.current.add(item.id);
        setOutbox((current) => current.map((entry) => (entry.id === item.id ? { ...entry, deliveryState: 'waiting' } : entry)));
      }, FLUSH_TIMEOUT_MS);
      flushTimers.current.set(item.id, timer);
      bridge.dispatch(command);
    }
  }, [bridge, outbox, state.connection.phase]);

  const timelineState = useMemo(() => {
    const activePending = outbox.filter((item) => item.conversationKey === key);
    if (activePending.length === 0) return state;
    const seenIds = new Set(state.activeMessages.map((msg) => msg.messageId));
    const pendingItems: MessageItem[] = [];
    for (const item of activePending) {
      if (seenIds.has(item.id) || (item.pendingCommandId && seenIds.has(item.pendingCommandId))) continue;
      seenIds.add(item.id);
      pendingItems.push({
        messageId: item.id,
        displayName: state.identity.displayName,
        userCode: state.identity.userCode,
        time: item.time,
        createdAt: item.createdAt,
        content: item.content,
        selfMessage: true,
        systemMessage: false,
        deliveryState: item.deliveryState
      });
    }
    if (pendingItems.length === 0) return state;
    return { ...state, activeMessages: [...state.activeMessages, ...pendingItems] };
  }, [key, outbox, state]);

  const anyDialog = createOpen || privateOpen || groupTools || joinRoom !== null || manageOpen || approvalsOpen || qrOpen || profile !== null || pendingAdmin !== null;
  useHotkeys({
    focusSearch: (event) => {
      event.preventDefault();
      if (narrow) setPhoneView('list');
      const search = document.querySelector<HTMLInputElement>('[data-hotkey="search"]');
      if (search) search.focus();
      else setSearchFocusToken((token) => token + 1);
    },
    searchChat: (event) => { if (!active) return; event.preventDefault(); setSearchOpen(true); },
    prevConversation: (event) => { event.preventDefault(); stepConversation(-1); },
    nextConversation: (event) => { event.preventDefault(); stepConversation(1); },
    escape: () => {
      if (anyDialog) return;            // Radix dialogs handle their own Esc (and blocking ones refuse it)
      if (searchOpen) { updateHistoryQuery(''); setSearchOpen(false); return; }
      if (infoOpen) setInfoOpen(false);
    }
  });

  const canDropOnline = state.onlineFiles && (active?.kind === 'dm' || (active?.kind === 'group' && state.groupAttachments));
  const onDragOver = (event: DragEvent) => {
    if ((!canDropOnline && active?.kind !== 'room') || !event.dataTransfer.types.includes('Files')) return;
    event.preventDefault();
    setDragging(true);
  };
  const onDrop = (event: DragEvent) => {
    if (!event.dataTransfer.types.includes('Files')) return;
    event.preventDefault();
    setDragging(false);
    if (active?.kind === 'room') setUploadToken((token) => token + 1);
  };

  const showList = !narrow || phoneView === 'list';
  const showChat = !narrow || phoneView === 'chat';

  return (
    <main className="chat-workspace flex h-full w-full overflow-hidden text-ink">
      {showList && (
        <div className={cn('surface-chrome relative flex h-full shrink-0 flex-col border-r border-divider', narrow && 'view-enter')} style={{ width: narrow ? '100%' : sidebarWidth }}>
          <ConversationSidebar state={state} bridge={bridge} filter={filter} onFilterChange={setFilter} onCreateRoom={openCreate} onStartPrivate={online ? openPrivate : undefined} onJoinProtectedRoom={openJoin}
            onGroupTools={state.onlineGroups ? () => setGroupTools(true) : undefined}
            onSettings={onSettings} onConnectionApprovals={() => setApprovalsOpen(true)} onManageRoom={openManage}
            canManageRoom={canManageRoom && Boolean(activeRoom)} onSelected={selectFromList}
            mutedKeys={mutedKeys} onToggleMute={handleToggleMute} searchFocusToken={searchFocusToken}
            footer={<IdentityCard state={state} onSettings={onSettings} onSwitchMode={onSwitchMode} />} />
          {!narrow && <ResizeHandle width={sidebarWidth} onWidthChange={setSidebarWidth} />}
        </div>
      )}
      {showChat && online && !active && (
        <section aria-label="聊天" className="relative flex min-w-0 flex-1 flex-col">
          <ConnectionBanner connection={state.connection} onReconnect={onReconnect} />
          <p className="grid flex-1 place-items-center text-body text-ink-2">选择一个会话或发起私信</p>
        </section>
      )}
      {showChat && (!online || active) && (
        <section className={cn('relative flex h-full min-w-0 flex-1', narrow && 'view-enter')} aria-label="聊天">
          <div className="chat-pane relative flex min-w-0 flex-1 flex-col" data-file-drop={canDropOnline || undefined}
            onDragOver={onDragOver} onDragLeave={(event) => {
              if (!(event.relatedTarget instanceof Node) || !event.currentTarget.contains(event.relatedTarget)) setDragging(false);
            }} onDrop={onDrop}>
            <ChatHeader state={state} infoOpen={infoOpen} onToggleInfo={() => setInfoOpen((open) => !open)} canManage={canManageRoom}
              onManageRoom={openManage} onConnectionApprovals={() => setApprovalsOpen(true)} onRefresh={refresh}
              bridge={bridge} onShowJoinQr={() => setQrOpen(true)}
              historyQuery={historyQuery} onHistoryQueryChange={updateHistoryQuery} searchOpen={searchOpen} onSearchOpenChange={setSearchOpen}
              onBack={narrow ? () => setPhoneView('list') : undefined} />
            <ConnectionBanner connection={state.connection} onReconnect={onReconnect} />
            {state.identity.admin && approvals.length > 0 && (
              <ApprovalBanner requests={approvals} onResolve={resolveApproval} onOpenAll={() => setApprovalsOpen(true)} />
            )}
            {searchOpen && historyQuery.trim() && state.searchHasMore && (
              <Button variant="ghost" size="sm" className="self-center" aria-disabled={state.searchLoading}
                onClick={() => { if (!state.searchLoading) bridge.dispatch(createCommand('history.searchMore', {})); }}>
                {state.searchLoading ? '正在加载' : '加载更早的搜索结果'}
              </Button>
            )}
            {activeGroup && state.groupHasMore && !historyQuery.trim() && (
              <Button variant="ghost" size="sm" className="self-center" onClick={() => bridge.dispatch(createCommand('history.groupMore', {}))}>
                加载更早的群消息
              </Button>
            )}
            <MessageList state={timelineState} bridge={bridge} onQuote={quoteMessage} canRecall={canRecall} entryUnread={entryUnread.current} sendAnchor={sendAnchor}
              onShowJoinQr={state.joinCode ? () => setQrOpen(true) : undefined} />
            <Composer state={state} bridge={bridge} quote={quote} onClearQuote={() => setQuote(null)} draft={draft} onDraftChange={setDraft}
              onCommandResult={() => undefined} onQueueOffline={queueOffline} onOptimisticSend={recordOptimisticSend} onOptimisticSettle={settleOptimisticSend}
              focusAtEndToken={focusToken} uploadRequestToken={uploadToken} theme={theme} sendAnchor={sendAnchor} />
            <AnimatePresence>
              {dragging && (
                <motion.div initial={{ opacity: 0 }} animate={{ opacity: 1 }} exit={{ opacity: 0 }} transition={{ duration: 0.15, ease }}
                  className="pointer-events-none absolute inset-4 z-40 flex flex-col items-center justify-center gap-2 rounded-card border-2 border-dashed border-accent bg-bg/90 text-accent-text">
                  <Upload size={32} aria-hidden="true" />
                  <p className="text-title font-semibold">松开以发送附件</p>
                  {!canDropOnline && <p className="text-small text-ink-2">将打开文件选择窗口确认要加密发送的文件</p>}
                </motion.div>
              )}
            </AnimatePresence>
          </div>
          <InfoPanel state={state} open={infoOpen} overlay={compact} onClose={() => setInfoOpen(false)} onStartDirect={startDirect}
            groupContent={activeGroup && <OnlineGroupInfo key={activeGroup.id} group={activeGroup} bridge={bridge} state={state} />}
            onViewProfile={(member) => { setAdminFeedback(idle); setProfile(member); }} canManage={canManageRoom}
            onManageMember={(member) => { setAdminFeedback(idle); setProfile(member); }} onManageRoom={openManage} />
        </section>
      )}

      <CreateRoomDialog open={createOpen} onOpenChange={setCreateOpen} pending={createPending} feedback={createFeedback} onSubmit={submitCreate} />
      {privateOpen && <StartPrivateDialog pending={privateFeedback.status === 'pending'} feedback={privateFeedback} members={state.members} localUserCode={state.identity.userCode} onClose={() => setPrivateOpen(false)} onSubmit={submitPrivate} />}
      {groupTools && <OnlineGroupTools state={state} bridge={bridge} onClose={() => setGroupTools(false)}
        onCreated={() => { setGroupTools(false); selectFromList(); }} />}
      {joinRoom && <JoinRoomDialog room={joinRoom} pending={joinPending} feedback={joinFeedback}
        onClose={() => setJoinRoom(null)} onSubmit={(password) => submitJoin(joinRoom, password)} />}
      <RoomManageDialog key={activeRoom} open={manageOpen && canManageRoom} onOpenChange={setManageOpen} room={activeRoom} pending={managePending}
        feedback={manageFeedbacks.members} tabFeedbacks={manageFeedbacks} members={state.members} localUserCode={state.identity.userCode}
        canDelete={canAdministerRoom} canEditRoles={canEditRoomRoles} canSetPassword={canEditRoomRoles && room?.private === true} onAction={roomAction} />
      <ApprovalDialog open={approvalsOpen} onOpenChange={setApprovalsOpen} requests={approvals} onResolve={resolveApproval} />
      {state.joinCode && <JoinQrDialog bridge={bridge} open={qrOpen} onOpenChange={setQrOpen} join={state.joinCode} />}
      <MemberDialog member={profile} localUserCode={state.identity.userCode} canManage={state.identity.admin} feedback={adminFeedback} pending={adminPending}
        onOpenChange={(open) => { if (!open) setProfile(null); }} onDirect={startDirect}
        onAdmin={(action, member) => { setAdminFeedback(idle); setPendingAdmin({ action, member }); }} />
      <AdminConfirmDialog pendingAction={pendingAdmin} busy={adminPending} onCancel={() => setPendingAdmin(null)} onConfirm={confirmAdmin} />
    </main>
  );
}

/** The local identity, active mode pill, and connection state at the foot of the conversation list. */
function IdentityCard({ state, onSettings, onSwitchMode }: {
  state: BridgeState;
  onSettings?: () => void;
  onSwitchMode?: (target: 'online' | 'lan' | 'mode') => void;
}) {
  const connected = state.connection.phase === 'connected';
  const online = state.edition === 'online';
  const isLanHost = !online && (state.sessionRole === 'lan-host' || state.identity.admin);
  const modeLabel = online ? '在线模式' : (isLanHost ? '局域网 · 房主' : '局域网 · 成员');
  // The banner above the messages carries the detailed reconnect text; the card only names the phase.
  const status = connected ? state.connection.statusText
    : state.connection.phase === 'reconnecting' || state.connection.phase === 'connecting' ? '连接中…' : '未连接';
  const modeItems: MenuItem[] = onSwitchMode ? [
    {
      label: online ? '切换到局域网模式' : '切换到在线模式',
      icon: online ? <Wifi /> : <Globe />,
      onSelect: () => onSwitchMode(online ? 'lan' : 'online')
    },
    {
      label: '返回连接方式选择',
      icon: <ArrowLeftRight />,
      onSelect: () => onSwitchMode('mode')
    }
  ] : [];
  return (
    <div data-testid="identity-card" className="flex shrink-0 flex-col border-t border-divider">
      <div className="flex items-center justify-between gap-2 px-3 pt-2">
        {onSwitchMode ? (
          <DropdownMenu
            trigger={
              <button
                type="button"
                aria-label={`当前模式：${modeLabel}，点击切换`}
                data-testid="mode-pill"
                className="press inline-flex max-w-full cursor-pointer items-center gap-1.5 rounded-full border border-divider bg-bg px-2.5 py-0.5 text-[11px] font-medium text-ink-2 transition-colors hover:bg-hover hover:text-ink"
              >
                {online ? <Globe size={11} aria-hidden="true" className="shrink-0 text-accent-text" /> : <Wifi size={11} aria-hidden="true" className="shrink-0 text-accent-text" />}
                <span className="truncate">{modeLabel}</span>
                <ArrowLeftRight size={10} aria-hidden="true" className="shrink-0 text-ink-3" />
              </button>
            }
            items={modeItems}
          />
        ) : (
          <span data-testid="mode-pill" className="inline-flex max-w-full items-center gap-1.5 rounded-full border border-divider bg-bg px-2.5 py-0.5 text-[11px] font-medium text-ink-2">
            {online ? <Globe size={11} aria-hidden="true" className="shrink-0 text-accent-text" /> : <Wifi size={11} aria-hidden="true" className="shrink-0 text-accent-text" />}
            <span className="truncate">{modeLabel}</span>
          </span>
        )}
      </div>
      <div className="flex h-[50px] items-center gap-2.5 px-3">
        <Avatar name={state.identity.displayName} seed={state.identity.userCode} size={28} online={connected} />
        <span className="flex min-w-0 flex-1 flex-col justify-center leading-tight">
          <strong className="truncate text-body font-medium text-ink">{state.identity.displayName}
            <span className="num font-normal text-ink-3"> #{state.identity.userCode}</span>
          </strong>
          <small className={cn('mt-0.5 flex items-center gap-1 truncate text-small', connected ? 'text-ink-3' : 'text-warning')}>
            {connected
              ? <CheckCircle2 size={12} aria-hidden="true" className="shrink-0 text-online" />
              : <AlertTriangle size={12} aria-hidden="true" className="shrink-0 text-warning" />}
            <span className="truncate">{status}{state.identity.admin ? ' · 管理员' : ''}</span>
          </small>
        </span>
        {onSettings && <IconButton label="设置" size="sm" onClick={onSettings} tooltip="设置"><Settings size={18} aria-hidden="true" /></IconButton>}
      </div>
    </div>
  );
}
