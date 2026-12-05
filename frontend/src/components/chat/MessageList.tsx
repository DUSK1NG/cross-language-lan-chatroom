import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type RefObject } from 'react';
import { useVirtualizer, type Virtualizer } from '@tanstack/react-virtual';
import { animate, AnimatePresence, motion, MotionGlobalConfig, type AnimationPlaybackControls } from 'framer-motion';
import { ChevronDown, Copy, MessageCircle, QrCode } from 'lucide-react';

import { createCommand } from '../../bridge/chatBridge';
import type { BridgeState, ChatBridgeClient, MessageItem } from '../../bridge/types';
import { groupPositions, isRenderable, messageDate } from '../../lib/messageGroups';
import { cn } from '../../lib/cn';
import { ease, scaled, usePrefersReducedMotion } from '../../lib/motion';
import { useAppSettings } from '../../state/appSettings';
import { Button } from '../ui/button';
import { EmptyState, Skeleton } from '../ui/states';
import { toast } from '../ui/toast';
import { MessageBubble, parseQuote } from './MessageBubble';

const bottomThresholdPx = 32;
const estimatedRowPx = 54;
const highlightMs = 1000;
const enterMs = 1020;

type ActiveGlide = { stop: () => void };
const glides = new WeakMap<HTMLElement, ActiveGlide>();

function cancelGlide(element: HTMLElement | null) {
  if (!element) return;
  glides.get(element)?.stop();
  glides.delete(element);
}

/**
 * Single smooth-scroll controller (no competing native scrollTo smooth animation).
 * Interrupts immediately on wheel, touchstart, pointerdown (scrollbar drag), or upward keys.
 */
function glideToBottom(element: HTMLElement, onInterrupt: () => void, onSettled: () => void) {
  cancelGlide(element);
  const from = element.scrollTop;
  const maxScrollTop = Math.max(0, element.scrollHeight - element.clientHeight);
  const glideDuration = scaled(0.5);
  if (maxScrollTop - from < 2 || MotionGlobalConfig.skipAnimations || glideDuration <= 0) {
    element.scrollTop = element.scrollHeight;
    onSettled();
    return;
  }
  let finished = false;
  let controls: AnimationPlaybackControls | null = null;
  const detach = () => {
    element.removeEventListener('wheel', interrupt);
    element.removeEventListener('touchstart', interrupt);
    element.removeEventListener('pointerdown', interrupt);
    element.removeEventListener('keydown', onKeyDown);
  };
  const stop = () => {
    if (finished) return;
    finished = true;
    detach();
    controls?.stop();
    glides.delete(element);
  };
  const interrupt = () => {
    stop();
    onInterrupt();
  };
  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key === 'PageUp' || event.key === 'ArrowUp' || event.key === 'Home' || event.key === ' ') {
      interrupt();
    }
  };
  element.addEventListener('wheel', interrupt, { once: true, passive: true });
  element.addEventListener('touchstart', interrupt, { once: true, passive: true });
  element.addEventListener('pointerdown', interrupt, { once: true, passive: true });
  element.addEventListener('keydown', onKeyDown, { passive: true });
  glides.set(element, { stop });
  controls = animate(0, 1, {
    duration: glideDuration, ease: [0.16, 1, 0.3, 1],
    onUpdate: (t) => {
      if (finished) return;
      const target = Math.max(0, element.scrollHeight - element.clientHeight);
      element.scrollTop = t >= 1 ? element.scrollHeight : from + (target - from) * t;
    },
    onComplete: () => {
      if (finished) return;
      finished = true;
      detach();
      glides.delete(element);
      onSettled();
    }
  });
}

type RowPosition = { element: HTMLElement; top: number; messageTop: number; left: number; width: number };
const threadSpring = { type: 'spring', stiffness: 158, damping: 22.1, mass: 1 } as const;

type MessageListProps = {
  state: BridgeState;
  bridge: ChatBridgeClient;
  onQuote?: (message: MessageItem) => void;
  canRecall?: (message: MessageItem) => boolean;
  /** Unread count the conversation had when it was opened: draws 以下为新消息 and scrolls there (spec §5). */
  entryUnread?: number;
  sendAnchor?: RefObject<HTMLFormElement | null>;
  onShowJoinQr?: () => void;
};

export function conversationKey(state: BridgeState) {
  const conversation = state.navigation.activeConversation;
  if (!conversation) return '';
  return conversation.kind === 'dm' ? `dm:${conversation.userCode}` : `${conversation.kind}:${conversation.id}`;
}

/** Reads the scroller's client box so the virtualiser works with mocked geometry in jsdom too. */
function observeClientRect(instance: Virtualizer<HTMLDivElement, Element>, callback: (rect: { width: number; height: number }) => void) {
  const element = instance.scrollElement;
  if (!element) return undefined;
  let width = -1;
  let height = -1;
  const update = () => {
    if (element.clientWidth === width && element.clientHeight === height) return;
    width = element.clientWidth;
    height = element.clientHeight;
    callback({ width, height });
  };
  update();
  const observer = new ResizeObserver(update);
  observer.observe(element);
  // Also re-read on scroll: cheap (no layout writes) and covers hosts without ResizeObserver delivery.
  element.addEventListener('scroll', update, { passive: true });
  return () => { observer.disconnect(); element.removeEventListener('scroll', update); };
}

/**
 * Virtualised, bottom-anchored message list (spec §5, §13).
 * - few messages sit at the bottom; the reader at the bottom follows new messages
 * - a reader scrolled up stays put and gets a 回到底部 button with the new-message count
 * - 以下为新消息 marks where unread starts (on entry) or what arrived while scrolled up
 * - only messages appended after the first snapshot animate in; history never does
 */
export function MessageList({ state, bridge, onQuote, canRecall, entryUnread = 0, sendAnchor, onShowJoinQr }: MessageListProps) {
  const settings = useAppSettings();
  const reducedMotion = usePrefersReducedMotion();
  const effectsEnabled = state.performance?.effectsEnabled !== false && !reducedMotion;
  const smooth = settings.scrollMotion === 'smooth' && effectsEnabled;
  const key = conversationKey(state);
  const isGroupChat = state.navigation.activeConversation?.kind !== 'dm';
  const rows = useMemo(() => state.activeMessages.filter(isRenderable), [state.activeMessages]);
  const positions = useMemo(() => groupPositions(rows), [rows]);
  const dateLabels = useMemo(() => {
    let previousDate = '';
    return rows.map(({ createdAt }) => {
      const date = messageDate(createdAt);
      if (!date || date === previousDate) return '';
      previousDate = date;
      return date;
    });
  }, [rows]);

  const scrollRef = useRef<HTMLDivElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const exitsRef = useRef<HTMLDivElement>(null);
  const rowLayout = useRef({ key: '', top: 0, scrollTop: 0, rows: new Map<string, RowPosition>() });
  const rowAnimations = useRef(new Map<string, AnimationPlaybackControls>());
  const atBottomRef = useRef(true);
  const followingBottomRef = useRef(false);
  const wasSmoothRef = useRef(smooth);
  const knownIdsRef = useRef<Set<string> | null>(null);
  const keyRef = useRef('');
  const [atBottom, setAtBottom] = useState(true);
  const [newCount, setNewCount] = useState(0);
  const [dividerId, setDividerId] = useState<string | null>(null);
  const [entering, setEntering] = useState<ReadonlySet<string>>(() => new Set());
  const [highlightId, setHighlightId] = useState<string | null>(null);
  const [hasLayout, setHasLayout] = useState(false);

  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: (index) => estimatedRowPx + (dateLabels[index] ? 36 : 0),
    overscan: 10,
    getItemKey: (index) => rows[index].messageId,
    observeElementRect: observeClientRect,
    measureElement: (element) => element.getBoundingClientRect().height || estimatedRowPx,
    scrollMargin: listRef.current?.offsetTop ?? 0
  });

  const checkLayout = useCallback(() => {
    const element = scrollRef.current;
    setHasLayout(Boolean(element && element.clientHeight > 0));
  }, []);

  const markBottom = useCallback((value: boolean) => {
    atBottomRef.current = value;
    setAtBottom(value);
    if (value) setNewCount(0);
  }, []);

  const scrollToBottom = useCallback(() => {
    const element = scrollRef.current;
    if (!element) return;
    if (smooth) {
      followingBottomRef.current = element.scrollTop < element.scrollHeight - element.clientHeight;
      markBottom(true);
      glideToBottom(
        element,
        () => {
          followingBottomRef.current = false;
          const distance = element.scrollHeight - element.clientHeight - element.scrollTop;
          if (distance > bottomThresholdPx) markBottom(false);
        },
        () => { followingBottomRef.current = false; }
      );
      return;
    }
    cancelGlide(element);
    followingBottomRef.current = false;
    element.scrollTop = element.scrollHeight;
    markBottom(true);
    // Dynamic row heights settle after paint; pin to the bottom once more (instant mode only).
    requestAnimationFrame(() => { if (atBottomRef.current && scrollRef.current) scrollRef.current.scrollTop = scrollRef.current.scrollHeight; });
  }, [markBottom, smooth]);

  const scrollToMessage = useCallback((messageId: string, align: 'start' | 'center' = 'center') => {
    const index = rows.findIndex((message) => message.messageId === messageId);
    if (index < 0) return false;
    followingBottomRef.current = false;
    const behavior = smooth ? 'smooth' : 'auto';
    if (hasLayout) virtualizer.scrollToIndex(index, { align, behavior });
    else scrollRef.current?.querySelector(`[data-testid="message-${messageId.replace(/["\\]/g, '\\$&')}"]`)?.scrollIntoView({ block: align, behavior });
    return true;
  }, [rows, hasLayout, virtualizer, smooth]);

  useLayoutEffect(() => {
    const wasSmooth = wasSmoothRef.current;
    wasSmoothRef.current = smooth;
    const element = scrollRef.current;
    if (!wasSmooth || smooth || !element) return;
    cancelGlide(element);
    const top = followingBottomRef.current ? element.scrollHeight : element.scrollTop;
    followingBottomRef.current = false;
    if (hasLayout) virtualizer.scrollToOffset(top, { behavior: 'instant' });
    else element.scrollTop = top;
  }, [hasLayout, smooth, virtualizer]);

  const onScroll = useCallback(() => {
    const element = scrollRef.current;
    if (!element) return;
    checkLayout();
    const distance = element.scrollHeight - element.clientHeight - element.scrollTop;
    if (followingBottomRef.current && distance > 1) return;
    followingBottomRef.current = false;
    const bottom = distance <= bottomThresholdPx;
    if (bottom !== atBottomRef.current) markBottom(bottom);
    else if (bottom) setNewCount(0);
  }, [checkLayout, markBottom]);

  const onScrollEnd = useCallback(() => {
    followingBottomRef.current = false;
    onScroll();
  }, [onScroll]);

  // Conversation switches, first snapshot, and appended messages.
  useLayoutEffect(() => {
    const ids = new Set(rows.map((message) => message.messageId));
    if (keyRef.current !== key || knownIdsRef.current === null) {
      keyRef.current = key;
      knownIdsRef.current = ids;
      cancelGlide(scrollRef.current);
      followingBottomRef.current = false;
      setEntering(new Set());
      setNewCount(0);
      const firstUnread = entryUnread > 0 && entryUnread <= rows.length ? rows[rows.length - entryUnread] : undefined;
      setDividerId(firstUnread?.messageId ?? null);
      if (firstUnread) {
        markBottom(false);
        const frame = requestAnimationFrame(() => scrollToMessage(firstUnread.messageId, 'start'));
        return () => cancelAnimationFrame(frame);
      }
      scrollToBottom();
      return undefined;
    }
    const known = knownIdsRef.current;
    const firstNew = rows.findIndex((message) => !known.has(message.messageId));
    knownIdsRef.current = ids;
    if (firstNew < 0) {
      if (ids.size < known.size && atBottomRef.current) scrollToBottom();
      return;
    }
    const appended = rows.slice(firstNew);
    // Only a pure append at the tail counts as "new"; anything else is a history refresh.
    if (appended.some((message) => known.has(message.messageId))) return;
    if (effectsEnabled) setEntering((current) => new Set([...current, ...appended.map((message) => message.messageId)]));
    const own = appended.some((message) => message.selfMessage || message.userCode === state.identity.userCode);
    if (own || atBottomRef.current) {
      scrollToBottom();
      return;
    }
    const received = appended.filter((message) => !message.systemMessage);
    if (received.length === 0) return;
    setDividerId((current) => current ?? received[0].messageId);
    setNewCount((count) => count + received.length);
  }, [key, rows, entryUnread, state.identity.userCode, effectsEnabled, scrollToBottom, scrollToMessage, markBottom]);

  useLayoutEffect(() => {
    const list = listRef.current;
    const scroller = scrollRef.current;
    const exits = exitsRef.current;
    if (!list || !scroller || !exits) return;
    const previous = rowLayout.current;
    const viewport = scroller.getBoundingClientRect();
    const visible = new Map<string, RowPosition>();
    for (const element of list.querySelectorAll<HTMLElement>('[data-cirrus-row]')) {
      const rect = element.getBoundingClientRect();
      if (rect.height === 0) continue;
      const messageTop = element.querySelector('.message')!.getBoundingClientRect().top - viewport.top;
      visible.set(element.dataset.cirrusRow!, {
        element, top: rect.top - viewport.top, messageTop,
        left: rect.left - viewport.left, width: rect.width
      });
    }
    rowLayout.current = { key, top: viewport.top, scrollTop: scroller.scrollTop, rows: visible };
    if (previous.key !== key) {
      exits.replaceChildren();
      return;
    }
    if (!effectsEnabled) {
      exits.replaceChildren();
      for (const animation of rowAnimations.current.values()) animation.stop();
      rowAnimations.current.clear();
      for (const { element } of visible.values()) {
        (element.firstElementChild as HTMLElement).style.removeProperty('--cirrus-row-offset');
      }
      return;
    }

    const currentIds = new Set(rows.map((message) => message.messageId));
    const deleted = [...previous.rows].filter(([id]) => !currentIds.has(id));
    for (const [, position] of deleted) {
      const article = position.element.querySelector<HTMLElement>('.message');
      const bubble = article?.querySelector<HTMLElement>('.cirrus-bubble');
      if (!article || !bubble) continue;
      const ghost = article.cloneNode(true) as HTMLElement;
      ghost.querySelectorAll('[data-testid]').forEach((node) => node.removeAttribute('data-testid'));
      ghost.removeAttribute('data-testid');
      ghost.removeAttribute('data-entering');
      ghost.classList.add('cirrus-leaving');
      ghost.inert = true;
      Object.assign(ghost.style, { position: 'absolute', top: `${position.messageTop}px`, left: `${position.left}px`, width: `${position.width}px` });
      exits.append(ghost);
      ghost.addEventListener('animationend', () => ghost.remove(), { once: true });
      window.setTimeout(() => ghost.remove(), 450);
    }

    const distanceFromGap = deleted.length > 0 ? Math.min(...deleted.map(([, row]) => row.top)) : 0;
    let delay = .06;
    for (const [id, current] of [...visible].reverse()) {
      const prior = previous.rows.get(id);
      const inner = current.element.firstElementChild as HTMLElement;
      const scrollDelta = smooth && atBottomRef.current ? 0 : previous.scrollTop - scroller.scrollTop;
      if (!prior || Math.abs(previous.top - viewport.top) > 1) continue;
      const displacement = prior.top + scrollDelta - current.top;
      if (Math.abs(displacement) < 1) continue;
      const onScreenOffset = Number.parseFloat(inner.style.getPropertyValue('--cirrus-row-offset')) || 0;
      const initial = displacement + onScreenOffset;
      rowAnimations.current.get(id)?.stop();
      inner.style.setProperty('--cirrus-row-offset', `${initial}px`);
      const control = animate(initial, 0, {
        ...threadSpring,
        delay: displacement < 0 && prior.top < distanceFromGap && deleted.length ? (delay += .055) - .055 : 0,
        onUpdate: (offset) => inner.style.setProperty('--cirrus-row-offset', `${offset}px`),
        onComplete: () => { inner.style.removeProperty('--cirrus-row-offset'); rowAnimations.current.delete(id); }
      });
      rowAnimations.current.set(id, control);
    }
  }, [effectsEnabled, key, rows, smooth]);

  useEffect(() => {
    const animations = rowAnimations.current;
    const scroller = scrollRef.current;
    return () => {
      cancelGlide(scroller);
      for (const animation of animations.values()) animation.stop();
      animations.clear();
    };
  }, [key]);

  // Entrance flags are one-shot: clear them so a row re-mounted by the virtualiser does not replay.
  useEffect(() => {
    if (entering.size === 0) return undefined;
    if (!effectsEnabled) {
      setEntering(new Set());
      return undefined;
    }
    const timer = window.setTimeout(() => setEntering(new Set()), enterMs);
    return () => window.clearTimeout(timer);
  }, [effectsEnabled, entering]);

  useEffect(() => {
    if (!highlightId) return undefined;
    const timer = window.setTimeout(() => setHighlightId(null), highlightMs);
    return () => window.clearTimeout(timer);
  }, [highlightId]);

  useLayoutEffect(checkLayout, [checkLayout, rows.length]);

  useLayoutEffect(() => {
    if (entering.size === 0 || !sendAnchor?.current || !listRef.current || !effectsEnabled) return;
    const anchor = sendAnchor.current.querySelector('textarea')!.getBoundingClientRect();
    const arrivals = [...listRef.current.querySelectorAll<HTMLElement>('.message--self[data-entering="true"]')]
      .filter((row) => !row.style.getPropertyValue('--send-y'))
      .map((row) => ({ row, bounds: row.getBoundingClientRect() }));
    for (const { row, bounds } of arrivals) {
      row.style.setProperty('--send-x', `${anchor.right - bounds.right}px`);
      row.style.setProperty('--send-y', `${anchor.bottom - bounds.bottom}px`);
    }
  }, [effectsEnabled, entering, hasLayout, sendAnchor]);

  const jumpToQuote = useCallback((author: string, text: string) => {
    const target = [...rows].reverse().find((message) => !message.systemMessage
      && (!author || message.displayName === author)
      && (parseQuote(message.content).body.startsWith(text) || message.content.includes(text)));
    if (target && scrollToMessage(target.messageId)) setHighlightId(target.messageId);
  }, [rows, scrollToMessage]);

  const renderRow = (message: MessageItem, index: number) => {
    const position = positions[index];
    const date = dateLabels[index];
    const divider = message.messageId === dividerId
      ? <div key="divider" role="separator" aria-label="以下为新消息" className="unseen-divider my-3 flex items-center gap-3">
          <span aria-hidden="true" className="h-px flex-1 bg-accent/35" />
          <span className="shrink-0 rounded-full bg-accent-soft px-2.5 py-0.5 text-small font-medium text-accent-text">以下为新消息</span>
          <span aria-hidden="true" className="h-px flex-1 bg-accent/35" />
        </div>
      : null;
    return (
      <>
        {date && <div data-testid="date-separator" className="pointer-events-none flex justify-center pb-1 pt-3">
          <span className="text-small font-medium text-ink-3">{date}</span>
        </div>}
        {divider}
        <MessageBubble message={message} bridge={bridge} grouped={!position.first && !divider && !date} tail={position.last}
          isGroupChat={isGroupChat} onQuote={onQuote} onJumpToQuote={jumpToQuote} canRecall={canRecall?.(message)}
          showTime={settings.showSendTime} animateEntry={entering.has(message.messageId)} highlighted={highlightId === message.messageId} />
      </>
    );
  };

  const loading = rows.length === 0 && (state.connection.phase === 'connecting' || state.connection.phase === 'reconnecting');
  const activeConversation = state.navigation.activeConversation;
  const showWelcomeGuide = !loading && rows.length === 0
    && state.edition !== 'online'
    && activeConversation?.kind === 'room'
    && Boolean(state.joinCode);
  const virtualItems = hasLayout ? virtualizer.getVirtualItems() : [];

  return (
    <div className="cirrus-timeline relative flex min-h-0 flex-1 flex-col">
      <div className="cirrus-sky" aria-hidden="true" />
      <motion.div key={key} initial={effectsEnabled ? { opacity: 0 } : false} animate={{ opacity: 1 }} transition={{ duration: effectsEnabled ? scaled(0.18) : 0, ease }}
        ref={scrollRef} data-testid="message-timeline" role="log" aria-label="消息时间线" aria-live="polite" onScroll={onScroll} onScrollEnd={onScrollEnd}
        className="cirrus-history scroll-thin relative min-h-0 flex-1 overflow-y-auto overflow-x-hidden">
        <div className="chat-column cirrus-thread relative flex min-h-full flex-col justify-end pb-3">
          {loading ? <LoadingRows /> : showWelcomeGuide && state.joinCode && activeConversation ? (
            <EmptyRoomWelcomeCard
              roomName={activeConversation.title}
              joinCode={state.joinCode.code}
              onCopy={() => {
                bridge.dispatch(createCommand('message.copy', { text: state.joinCode!.code }));
                toast.success('已复制入房码');
              }}
              onShowQr={onShowJoinQr}
            />
          ) : rows.length === 0 ? (
            <EmptyState className="my-auto" icon={<MessageCircle />} title="这里还很安静" description="发送第一条消息开始聊天。" />
          ) : hasLayout ? (
            <div ref={listRef} className="relative w-full" style={{ height: virtualizer.getTotalSize() }}>
              {virtualItems.map((item) => (
                <div key={item.key} data-index={item.index} data-cirrus-row={rows[item.index].messageId} ref={virtualizer.measureElement}
                  className={cn('absolute left-0 top-0 w-full', positions[item.index].first ? 'pt-4' : 'pt-1')}
                  style={{ transform: `translateY(${item.start - virtualizer.options.scrollMargin}px)` }}>
                  <div className="cirrus-row-content">{renderRow(rows[item.index], item.index)}</div>
                </div>
              ))}
            </div>
          ) : (
            <div ref={listRef} className="flex w-full flex-col">
              {rows.map((message, index) => (
                <div key={message.messageId} data-cirrus-row={message.messageId} className={positions[index].first ? 'pt-2' : 'pt-1'}>
                  <div className="cirrus-row-content">{renderRow(message, index)}</div>
                </div>
              ))}
            </div>
          )}
        </div>
      </motion.div>
      <div className="cirrus-exits" ref={exitsRef} aria-hidden="true" />
      <AnimatePresence>
        {!atBottom && rows.length > 0 && (
          <motion.button type="button" onClick={scrollToBottom}
            aria-label={newCount > 0 ? `查看 ${newCount} 条新消息` : '回到底部'} title="回到底部"
            initial={effectsEnabled ? { opacity: 0, y: 8 } : false} animate={{ opacity: 1, y: 0 }} exit={effectsEnabled ? { opacity: 0, y: 8 } : undefined}
            transition={{ duration: effectsEnabled ? scaled(0.2) : 0, ease }}
            className="press absolute bottom-4 right-4 z-20 inline-flex h-10 cursor-pointer items-center gap-1.5 rounded-full border border-divider bg-elevated px-3.5 text-small font-medium text-ink shadow-float hover:bg-hover">
            <ChevronDown size={18} aria-hidden="true" className="shrink-0 text-accent-text" />
            <span className="num">{newCount > 0 ? `${newCount > 99 ? '99+' : newCount} 条新消息` : '回到底部'}</span>
          </motion.button>
        )}
      </AnimatePresence>
    </div>
  );
}

function EmptyRoomWelcomeCard({ roomName, joinCode, onCopy, onShowQr }: {
  roomName: string; joinCode: string; onCopy: () => void; onShowQr?: () => void;
}) {
  return (
    <section data-testid="empty-room-welcome" aria-label="邀请伙伴加入"
      className="my-auto mx-auto flex w-full max-w-[380px] flex-col items-center gap-4 rounded-card border border-divider bg-sidebar p-6 text-center">
      <div className="flex flex-col gap-1">
        <h2 className="text-title font-semibold text-ink">欢迎来到 #{roomName}</h2>
        <p className="text-small text-ink-2">把下面的 4 位入房码发给局域网里的伙伴，或让他们扫码加入。</p>
      </div>
      <div className="w-full rounded-md border border-divider bg-bg px-4 py-3">
        <span className="block text-small text-ink-3">4 位入房码</span>
        <strong className="num tabular-nums mt-1 block text-[36px] font-semibold leading-tight tracking-[0.25em] text-ink">
          {joinCode}
        </strong>
      </div>
      <div className="flex w-full flex-wrap justify-center gap-2">
        <Button variant="secondary" onClick={onCopy}>
          <Copy size={16} aria-hidden="true" />复制入房码
        </Button>
        {onShowQr && (
          <Button variant="primary" onClick={onShowQr}>
            <QrCode size={16} aria-hidden="true" />显示二维码
          </Button>
        )}
      </div>
    </section>
  );
}

function LoadingRows() {
  return (
    <div aria-label="正在加载消息" className="flex flex-col gap-3 py-3">
      {[60, 40, 72, 36].map((width, index) => (
        <div key={index} className={cn('flex', index % 2 ? 'justify-end' : 'justify-start')}>
          <Skeleton className="h-12 rounded-bubble" style={{ width: `${width}%` }} />
        </div>
      ))}
    </div>
  );
}
