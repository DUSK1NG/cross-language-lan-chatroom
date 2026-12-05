import { memo, useEffect, useRef, useState, type ReactNode } from 'react';
import { AlertCircle, Check, Clock3, Copy, CornerUpLeft, EyeOff, MoreHorizontal, RotateCcw, ShieldAlert, Square, Trash2, Undo2, WifiOff } from 'lucide-react';

import type { BridgeCommand, ChatBridgeClient, MessageItem as MessageItemData } from '../../bridge/types';
import { createCommand } from '../../bridge/chatBridge';
import { cn } from '../../lib/cn';
import { Avatar } from '../ui/avatar';
import { Dialog } from '../ui/dialog';
import { ContextMenu, DropdownMenu, type MenuItem } from '../ui/menu';
import { toast } from '../ui/toast';
import { CommandFeedback } from '../CommandFeedback';
import { FileCard } from './FileCard';
import { RichText } from './RichText';

type Feedback = { status: 'idle' | 'pending' | 'success' | 'error'; message: string };

export type MessageBubbleProps = {
  message: MessageItemData;
  bridge: ChatBridgeClient;
  /** Not the first message of its group: hides the sender line. */
  grouped?: boolean;
  /** Last message of its group: carries the tail corner and the avatar. */
  tail?: boolean;
  /** Group chats show sender name and avatar for others; DMs do not. */
  isGroupChat?: boolean;
  onQuote?: (message: MessageItemData) => void;
  onCopy?: (message: MessageItemData) => void;
  onLocalDelete?: (message: MessageItemData) => void;
  onRecall?: (message: MessageItemData) => void;
  onJumpToQuote?: (author: string, text: string) => void;
  onRetryInterrupted?: (message: MessageItemData) => void;
  canRecall?: boolean;
  showTime?: boolean;
  /** New arrivals animate once, including the frosted-glass entry. */
  animateEntry?: boolean;
  highlighted?: boolean;
};

const COMMAND_TIMEOUT_MS = 15_000;
const HOVER_COYOTE_MS = 150;
const QUICK_REACTIONS = ['👍', '❤️', '😂'] as const;

const deliveryCopy: Record<NonNullable<MessageItemData['deliveryState']>, string> = {
  queued: '发送中',
  waiting: '等待网络',
  sent: '已发送',
  delivered: '已送达',
  failed: '发送失败，点击重试'
};

/** Rejects SVG data URIs/URLs and unsafe schemes so OnlineImage never executes embedded SVG scripts. */
export function isSafeImageUrl(url: string): boolean {
  const trimmed = url.trim();
  if (!trimmed) return false;
  const lower = trimmed.toLowerCase();
  if (lower.includes('image/svg+xml')) return false;
  if (lower.startsWith('data:')) {
    return /^data:image\/(png|jpeg|jpg|gif|webp|avif|bmp);/i.test(trimmed);
  }
  if (lower.startsWith('blob:')) return true;
  try {
    const parsed = new URL(trimmed);
    if (parsed.protocol !== 'https:' && parsed.protocol !== 'http:') return false;
    return !parsed.pathname.toLowerCase().endsWith('.svg');
  } catch {
    return false;
  }
}

/** Splits the stored "> 作者: 原文\n> 续行\n回复" form (protocol unchanged) into quote and reply. */
export function parseQuote(content: string) {
  const lines = content.split('\n');
  if (lines.length < 2 || !lines[0].startsWith('> ')) return { quote: null, body: content };
  let quoteEnd = 0;
  while (quoteEnd < lines.length && lines[quoteEnd].startsWith('> ')) {
    quoteEnd += 1;
  }
  if (quoteEnd >= lines.length) return { quote: null, body: content };
  const quoteLines = lines.slice(0, quoteEnd);
  const rest = lines.slice(quoteEnd);
  const firstLine = quoteLines[0];
  const match = /^> ([^:：]{1,40})[:：] ?(.*)$/.exec(firstLine);
  const firstText = match ? match[2] : firstLine.slice(2);
  const continuation = quoteLines.slice(1).map((line) => line.slice(2));
  const text = [firstText, ...continuation].join('\n');
  return {
    quote: { raw: quoteLines.join('\n'), author: match?.[1] ?? '', text },
    body: rest.join('\n')
  };
}

export const MessageBubble = memo(function MessageBubble({
  message, bridge, grouped = false, tail = true, isGroupChat = true, onQuote, onCopy, onLocalDelete, onRecall, onJumpToQuote, onRetryInterrupted,
  canRecall = false, showTime = true, animateEntry = false, highlighted = false
}: MessageBubbleProps) {
  const [feedback, setFeedback] = useState<Feedback>({ status: 'idle', message: '' });
  const [reactions, setReactions] = useState<string[]>([]);
  const [actionsHovered, setActionsHovered] = useState(false);
  const [moreOpen, setMoreOpen] = useState(false);
  const pendingRef = useRef<string | null>(null);
  const unsubscribeRef = useRef<(() => void) | null>(null);
  const timeoutRef = useRef<number | null>(null);
  const leaveTimerRef = useRef<number | null>(null);
  useEffect(() => () => {
    unsubscribeRef.current?.();
    if (timeoutRef.current !== null) window.clearTimeout(timeoutRef.current);
    if (leaveTimerRef.current !== null) window.clearTimeout(leaveTimerRef.current);
  }, []);

  const enterActions = () => {
    if (leaveTimerRef.current !== null) {
      window.clearTimeout(leaveTimerRef.current);
      leaveTimerRef.current = null;
    }
    setActionsHovered(true);
  };
  const leaveActions = () => {
    if (leaveTimerRef.current !== null) window.clearTimeout(leaveTimerRef.current);
    leaveTimerRef.current = window.setTimeout(() => {
      leaveTimerRef.current = null;
      setActionsHovered(false);
    }, HOVER_COYOTE_MS);
  };
  const actionsVisible = actionsHovered || moreOpen;

  const self = message.selfMessage;
  const toggleReaction = (emoji: string) => {
    setReactions((current) => (current.includes(emoji) ? current.filter((item) => item !== emoji) : [...current, emoji]));
  };

  const run = (type: string, label: string, payload: Record<string, unknown> = { messageId: message.messageId }) => {
    if (pendingRef.current) return;
    const command: BridgeCommand = createCommand(type, payload);
    pendingRef.current = command.id;
    setFeedback({ status: 'pending', message: `${label}…` });
    const clearPending = () => {
      if (timeoutRef.current !== null) {
        window.clearTimeout(timeoutRef.current);
        timeoutRef.current = null;
      }
      unsubscribeRef.current?.();
      unsubscribeRef.current = null;
      pendingRef.current = null;
    };
    const unsubscribe = bridge.subscribeCommandResult((result) => {
      if (result.id !== command.id || pendingRef.current !== command.id) return;
      clearPending();
      setFeedback(result.ok ? { status: 'success', message: `${label}完成。` } : { status: 'error', message: result.error?.message ?? `${label}失败。` });
    });
    unsubscribeRef.current = unsubscribe;
    timeoutRef.current = window.setTimeout(() => {
      if (pendingRef.current !== command.id) return;
      clearPending();
      setFeedback({ status: 'error', message: `${label}超时（15 秒未收到响应），请重试。` });
    }, COMMAND_TIMEOUT_MS);
    bridge.dispatch(command);
  };

  if (message.systemMessage) {
    return (
      <article data-testid={`message-${message.messageId}`} className="message message--system flex justify-center py-1">
        <p data-testid={`message-content-${message.messageId}`}
          className="message-system-text px-3 py-1 text-center text-small text-ink-3">{message.content}</p>
      </article>
    );
  }

  const { quote, body } = parseQuote(message.content);
  const copy = () => (onCopy ?? (() => { bridge.dispatch(createCommand('message.copy', { text: message.content })); toast.success('已复制'); }))(message);
  const reply = () => onQuote?.(message);
  const remove = () => (onLocalDelete ?? (() => run('message.removeLocal', '已在本地删除')))(message);
  const recall = () => (onRecall ?? (() => run('message.recall', '撤回')))(message);
  const retry = () => run('message.retry', '重新发送');
  const busy = pendingRef.current !== null;

  const menu: MenuItem[] = [
    { label: '回复', icon: <CornerUpLeft />, onSelect: reply },
    { label: '复制', icon: <Copy />, onSelect: copy },
    ...(self && message.deliveryState === 'failed' ? [{ label: '重新发送', icon: <RotateCcw />, onSelect: retry }] : []),
    ...(canRecall ? [{ label: '撤回', icon: <Undo2 />, onSelect: recall, disabled: busy }] : []),
    ...(self ? [{ label: '删除', icon: <Trash2 />, onSelect: remove, danger: true, disabled: busy }] : [])
  ];

  const showSender = isGroupChat && !self && !grouped;
  const showAvatar = isGroupChat && !self;
  const visibleTime = showTime && message.time && !grouped;
  const delivery = self ? message.deliveryState : undefined;
  const group = grouped ? (tail ? 'last' : 'middle') : (tail ? 'single' : 'first');
  const longReply = !self && body.length >= 72 && !quote && !message.attachment;

  return (
    <article data-testid={`message-${message.messageId}`} data-entering={animateEntry ? 'true' : undefined}
      data-group={group} data-long-reply={longReply || undefined}
      className={cn('message relative flex w-full select-none items-end gap-2',
        self ? 'message--self justify-end' : 'message--peer justify-start',
        grouped && 'message--grouped', tail && 'message--tail')}>
      {showAvatar && (
        <span className="w-9 shrink-0 self-end">{tail ? <Avatar name={message.displayName} seed={message.userCode} size={36} /> : null}</span>
      )}
      <div className={cn('cirrus-bubble-column relative flex min-w-0 flex-col', self ? 'items-end' : 'items-start')}>
        {(showSender || visibleTime || delivery || message.ephemeral) && (
          <div className="message-meta num mb-1 flex items-baseline gap-1.5 whitespace-nowrap px-1 text-small leading-none text-ink-3">
            {showSender && <span className="message-sender truncate text-small font-medium text-ink-2">{message.displayName}<span className="visually-hidden"> #{message.userCode}</span></span>}
            {message.ephemeral && (
              <span data-testid={`message-ephemeral-${message.messageId}`}
                className="inline-flex items-center gap-1 rounded-sm bg-hover px-1.5 py-0.5 text-small text-ink-2">
                <EyeOff size={12} aria-hidden="true" />仅你可见
              </span>
            )}
            {visibleTime && <time dateTime={message.createdAt || message.time}>{message.time}</time>}
            {delivery && <DeliveryMark state={delivery} onRetry={retry} />}
          </div>
        )}
        <div className={cn('group/bubble relative min-w-0 max-w-full', actionsVisible && 'z-20')}
          onPointerEnter={enterActions} onPointerLeave={leaveActions}>
          <ContextMenu items={menu}>
            <div className={cn('message-bubble cirrus-bubble relative flow-root min-w-0 max-w-full select-text',
              highlighted && 'ring-2 ring-inset ring-accent',
              delivery === 'waiting' && 'opacity-60')}>
              {message.attachment && <div className="mb-1"><FileCard attachment={message.attachment} bridge={bridge} self={self} /></div>}
              {message.imageSize && <OnlineImage message={message} bridge={bridge} />}
              {message.reasoningContent && (
                <details data-testid={`message-reasoning-${message.messageId}`}
                  className="mb-2 rounded-md border border-divider bg-surface/60 px-2.5 py-1.5 text-small text-ink-2">
                  <summary className="cursor-pointer select-none font-medium text-ink-2">思考过程</summary>
                  <p className="mt-1 whitespace-pre-wrap break-words">{message.reasoningContent}</p>
                </details>
              )}
              {quote && (
                <blockquote data-testid={`message-quote-${message.messageId}`}
                  className={cn('message-quote mb-1 cursor-pointer rounded-sm border-l-[3px] py-1 pl-2 pr-2 text-small', self ? 'border-read-tick bg-quote-out-bg' : 'border-accent bg-quote-in-bg')}
                  onClick={() => onJumpToQuote?.(quote.author, quote.text)}>
                  {quote.author
                    ? <><span className="visually-hidden">&gt; </span><strong className={cn('block truncate font-semibold', self ? 'text-quote-out-name' : 'text-accent-text')}>{quote.author}</strong><span className="visually-hidden">: </span><span className={cn('block line-clamp-2 whitespace-pre-line', self ? 'text-quote-out-text' : 'text-bubble-in-meta')}>{quote.text}</span></>
                    : <span className={cn('block line-clamp-2 whitespace-pre-line', self ? 'text-quote-out-text' : 'text-bubble-in-meta')}>{quote.raw}</span>}
                </blockquote>
              )}
              {!message.imageSize && message.attachment?.transport !== 'tls' && (!quote || body) && (
                <p data-testid={`message-content-${message.messageId}`} className="message-content message-content--wrap inline whitespace-pre-wrap break-words [overflow-wrap:anywhere] select-text">
                  <RichText text={body} self={self} onCopyPath={(path) => { bridge.dispatch(createCommand('message.copy', { text: path })); toast.success('路径已复制'); }} />
                </p>
              )}
              {message.streamState === 'streaming' && (
                <div data-testid={`message-streaming-${message.messageId}`} className="mt-2 flex items-center justify-between gap-2 border-t border-divider pt-1.5 text-small text-ink-2">
                  <span>正在生成…</span>
                  <button type="button" disabled={busy}
                    onClick={() => run('bot.streamCancel', '停止生成', { messageId: message.messageId })}
                    className="press inline-flex cursor-pointer items-center gap-1 rounded-sm border border-divider bg-surface px-2 py-0.5 text-small font-medium text-ink hover:bg-hover disabled:opacity-50">
                    <Square size={11} aria-hidden="true" />停止生成
                  </button>
                </div>
              )}
              {message.streamState === 'interrupted' && (
                <div data-testid={`message-interrupted-${message.messageId}`} className="mt-2 flex items-center justify-between gap-2 border-t border-danger-border/60 pt-1.5 text-small text-danger-text">
                  <span className="inline-flex items-center gap-1"><AlertCircle size={13} aria-hidden="true" />回复已中断</span>
                  <button type="button"
                    onClick={() => (onRetryInterrupted ? onRetryInterrupted(message) : onQuote?.(message))}
                    className="press inline-flex cursor-pointer items-center gap-1 rounded-sm border border-danger-border bg-danger-surface px-2 py-0.5 text-small font-medium text-danger-text hover:opacity-90">
                    <RotateCcw size={12} aria-hidden="true" />回复中断，点击重试
                  </button>
                </div>
              )}
              {message.confirmCard && (
                <div data-testid={`message-confirm-card-${message.confirmCard.card_id}`}
                  className="mt-2 rounded-md border border-divider bg-surface p-2.5 text-small">
                  <div className="flex items-center gap-1.5 font-semibold text-ink">
                    <ShieldAlert size={14} aria-hidden="true" className="text-warning" />
                    <span>{message.confirmCard.title}</span>
                  </div>
                  {message.confirmCard.description && (
                    <p className="mt-1 whitespace-pre-wrap text-ink-2">{message.confirmCard.description}</p>
                  )}
                  {message.confirmCard.status === 'pending' ? (
                    <div className="mt-2 flex flex-wrap gap-2">
                      <button type="button" disabled={busy}
                        onClick={() => run('bot.confirmRespond', '允许一次', { cardId: message.confirmCard!.card_id, decision: 'approve' })}
                        className="press cursor-pointer rounded-sm bg-accent px-2.5 py-1 text-small font-medium text-white hover:opacity-90 disabled:opacity-50">
                        {message.confirmCard.allow_label || '允许一次'}
                      </button>
                      <button type="button" disabled={busy}
                        onClick={() => run('bot.confirmRespond', '拒绝', { cardId: message.confirmCard!.card_id, decision: 'reject' })}
                        className="press cursor-pointer rounded-sm border border-danger-border bg-danger-surface px-2.5 py-1 text-small font-medium text-danger-text hover:opacity-90 disabled:opacity-50">
                        {message.confirmCard.deny_label || '拒绝'}
                      </button>
                    </div>
                  ) : (
                    <p className="mt-1.5 font-medium text-ink-2">
                      {message.confirmCard.status === 'approved' ? '已允许执行' : '已拒绝'}
                    </p>
                  )}
                </div>
              )}
            </div>
          </ContextMenu>
          <MessageActions id={message.messageId} self={self} visible={actionsVisible}
            onPointerEnter={enterActions} onPointerLeave={leaveActions} onMenuOpenChange={setMoreOpen}
            onReply={reply} onCopy={copy}
            onRecall={canRecall ? recall : undefined} recallDisabled={busy}
            reactions={reactions} onReact={toggleReaction} menu={menu.slice(2)} />
        </div>
        {reactions.length > 0 && (
          <div data-testid={`message-reactions-${message.messageId}`} className="mt-1 flex flex-wrap gap-1 px-1">
            {reactions.map((emoji) => (
              <button key={emoji} type="button" aria-pressed="true" onClick={() => toggleReaction(emoji)}
                className="press inline-flex h-6 cursor-pointer items-center gap-1 rounded-full border border-accent/40 bg-accent-soft px-2 text-small text-ink">
                <span>{emoji}</span><span className="num text-small text-accent-text">1</span>
              </button>
            ))}
          </div>
        )}
        <CommandFeedback {...feedback} />
      </div>
    </article>
  );
}, areEqual);

function OnlineImage({ message, bridge }: { message: MessageItemData; bridge: ChatBridgeClient }) {
  const holder = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const [source, setSource] = useState('');
  const [error, setError] = useState('');
  const [attempt, setAttempt] = useState(0);
  const [open, setOpen] = useState(false);
  const { messageId, userCode, imagePeer, imageGroup, imageSize } = message;

  useEffect(() => {
    const node = holder.current;
    if (!node) return;
    let unsubscribe: (() => void) | undefined;
    let active = true;
    const requestImage = () => {
      setError('');
      const command = createCommand('image.read', { messageId, userCode, targetUserCode: imagePeer, groupId: imageGroup, imageSize });
      unsubscribe = bridge.subscribeCommandResult((result) => {
        if (!active || result.id !== command.id) return;
        unsubscribe?.();
        if (result.ok && result.imageUrl) {
          if (isSafeImageUrl(result.imageUrl)) {
            setSource(result.imageUrl);
          } else {
            setSource('');
            setError('已拦截不安全的图片格式');
          }
        } else {
          setError(result.error?.message ?? '图片加载失败');
        }
      });
      bridge.dispatch(command);
    };
    if (attempt > 0) {
      requestImage();
      return () => { active = false; unsubscribe?.(); };
    }
    const observer = new IntersectionObserver((entries) => {
      if (!entries.some((entry) => entry.isIntersecting)) return;
      observer.disconnect();
      requestImage();
    });
    observer.observe(node);
    return () => { active = false; observer.disconnect(); unsubscribe?.(); };
  }, [bridge, messageId, userCode, imagePeer, imageGroup, imageSize, attempt]);

  return (
    <div ref={holder}>
      {source ? (
        <button ref={trigger} type="button" aria-label="打开大图" onClick={() => setOpen(true)} className="block cursor-zoom-in overflow-hidden rounded-card">
          <img src={source} alt="聊天图片" width={192} height={144} className="h-36 w-48 object-cover" decoding="async" />
        </button>
      ) : error ? (
        <div className="flex h-36 w-48 flex-col items-center justify-center gap-2 rounded-md border border-divider bg-bg px-3 text-center text-small text-ink-2" role="status">
          <span>{error}</span>
          <button type="button" onClick={() => setAttempt((count) => count + 1)}
            className="press inline-flex h-8 cursor-pointer items-center gap-1 rounded-md border border-control bg-elevated px-2.5 text-small text-ink hover:bg-hover">
            <RotateCcw size={14} aria-hidden="true" />点击重试
          </button>
        </div>
      ) : <p className="grid h-36 w-48 place-items-center text-small text-ink-2" role="status">正在加载图片…</p>}
      <Dialog open={open} onOpenChange={(next) => { setOpen(next); if (!next) requestAnimationFrame(() => trigger.current?.focus()); }}
        title="聊天图片" hideTitle className="max-w-[min(92vw,1000px)]">
        <img src={source} alt="聊天图片大图" className="mx-auto max-h-[76vh] max-w-full object-contain" />
      </Dialog>
    </div>
  );
}

function DeliveryMark({ state, onRetry }: { state: NonNullable<MessageItemData['deliveryState']>; onRetry: () => void }) {
  const label = deliveryCopy[state];
  const className = cn('message-delivery inline-flex items-center gap-1', `message-delivery--${state}`);
  if (state === 'failed') {
    return (
      <span aria-label="投递状态：failed" title={label} className={className}>
        <button type="button" onClick={onRetry} aria-label="重试发送" className="press inline-flex cursor-pointer text-danger-text">
          <AlertCircle size={16} aria-hidden="true" />
        </button>
        <span className="visually-hidden">发送失败</span>
      </span>
    );
  }
  if (state === 'waiting') {
    return (
      <span aria-label="投递状态：waiting" title={label} className={cn(className, 'text-warning')}>
        <WifiOff size={13} aria-hidden="true" />
        <span>等待网络</span>
      </span>
    );
  }
  const icon: ReactNode = state === 'queued' ? <Clock3 size={14} aria-hidden="true" />
    : state === 'delivered' ? <><Check size={14} aria-hidden="true" className="-mr-2" /><Check size={14} aria-hidden="true" /></>
      : <Check size={14} aria-hidden="true" />;
  return (
    <span aria-label={`投递状态：${state}`} title={label} className={className}>
      {icon}
      {state === 'queued' && <span className="visually-hidden">发送中</span>}
    </span>
  );
}

/** Hover bar outside the bubble (spec §6). Uses 150ms coyote time + pointer bridge to prevent accidental dismissal. */
function MessageActions({ id, self, visible, onPointerEnter, onPointerLeave, onMenuOpenChange, onReply, onCopy, onRecall, recallDisabled, reactions, onReact, menu }: {
  id: string; self: boolean; visible: boolean;
  onPointerEnter: () => void; onPointerLeave: () => void; onMenuOpenChange: (open: boolean) => void;
  onReply: () => void; onCopy: () => void;
  onRecall?: () => void; recallDisabled?: boolean;
  reactions: string[]; onReact: (emoji: string) => void;
  menu: MenuItem[];
}) {
  const button = 'press inline-flex size-8 cursor-pointer items-center justify-center rounded-full text-ink-2 hover:bg-hover hover:text-ink disabled:cursor-not-allowed disabled:opacity-50';
  return (
    <div aria-label={`actions-${id}`} data-actions-visible={visible ? 'true' : 'false'}
      onPointerEnter={onPointerEnter} onPointerLeave={onPointerLeave}
      className={cn('message-actions absolute -top-1 z-20 py-1',
        'transition-opacity duration-[var(--dur-hover)] focus-within:opacity-100 focus-within:pointer-events-auto',
        visible ? 'opacity-100 pointer-events-auto' : 'opacity-0 pointer-events-none group-hover/bubble:opacity-100 group-hover/bubble:pointer-events-auto',
        '[@media(hover:none)]:hidden',
        self ? 'right-full pr-2' : 'left-full pl-2')}>
      <div className="flex items-center gap-0.5 rounded-full bg-elevated p-1 shadow-float">
        {QUICK_REACTIONS.map((emoji) => (
          <button key={emoji} type="button" aria-label={`回应 ${emoji}`} title={`回应 ${emoji}`} aria-pressed={reactions.includes(emoji)}
            onClick={() => onReact(emoji)}
            className={cn(button, reactions.includes(emoji) && 'bg-accent-soft')}>
            <span aria-hidden="true" className="text-[14px] leading-none">{emoji}</span>
          </button>
        ))}
        <button type="button" aria-label="回复" title="回复" onClick={onReply} className={button}><CornerUpLeft size={16} aria-hidden="true" /></button>
        <button type="button" aria-label="复制" title="复制" onClick={onCopy} className={button}><Copy size={16} aria-hidden="true" /></button>
        {onRecall && (
          <button type="button" aria-label="撤回" title="撤回" disabled={recallDisabled} onClick={onRecall} className={button}>
            <Undo2 size={16} aria-hidden="true" />
          </button>
        )}
        {menu.length > 0 && (
          <DropdownMenu align="end" items={menu} onOpenChange={onMenuOpenChange}
            trigger={<button type="button" aria-label="更多操作" title="更多" className={button}><MoreHorizontal size={16} aria-hidden="true" /></button>} />
        )}
      </div>
    </div>
  );
}

function areEqual(previous: MessageBubbleProps, next: MessageBubbleProps) {
  const a = previous.message;
  const b = next.message;
  return previous.bridge === next.bridge && previous.grouped === next.grouped && previous.tail === next.tail
    && previous.isGroupChat === next.isGroupChat && previous.canRecall === next.canRecall && previous.showTime === next.showTime
    && previous.animateEntry === next.animateEntry && previous.highlighted === next.highlighted
    && previous.onQuote === next.onQuote && previous.onCopy === next.onCopy && previous.onLocalDelete === next.onLocalDelete
    && previous.onRecall === next.onRecall && previous.onJumpToQuote === next.onJumpToQuote && previous.onRetryInterrupted === next.onRetryInterrupted
    && a.messageId === b.messageId && a.content === b.content && a.time === b.time && a.createdAt === b.createdAt && a.displayName === b.displayName
    && a.userCode === b.userCode && a.selfMessage === b.selfMessage && a.systemMessage === b.systemMessage
    && a.deliveryState === b.deliveryState && a.attachment === b.attachment && a.imageSize === b.imageSize && a.imagePeer === b.imagePeer && a.imageGroup === b.imageGroup
    && a.reasoningContent === b.reasoningContent && a.streamState === b.streamState && a.ephemeral === b.ephemeral && a.confirmCard === b.confirmCard;
}

