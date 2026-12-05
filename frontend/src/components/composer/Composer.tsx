import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type ClipboardEvent, type KeyboardEvent, type RefObject } from 'react';
import { AnimatePresence, motion } from 'framer-motion';
import { ImagePlus, Paperclip, SendHorizontal, Smile, X } from 'lucide-react';

import { createCommand } from '../../bridge/chatBridge';
import type { BridgeState, ChatBridgeClient, CommandResult, MemberSummary } from '../../bridge/types';
import { useAttachmentUploads } from '../../state/useAttachmentUploads';
import { cn } from '../../lib/cn';
import { ease, easeExit, scaled } from '../../lib/motion';
import { CommandFeedback } from '../CommandFeedback';
import { Avatar } from '../ui/avatar';
import { IconButton } from '../ui/icon-button';
import { toast } from '../ui/toast';
import { EmojiPopover } from './EmojiPopover';
import { UploadCard } from './UploadCard';

export type QuoteDraft = { displayName: string; content: string };

export type ComposerProps = {
  state: BridgeState;
  bridge: ChatBridgeClient;
  quote?: QuoteDraft | null;
  onClearQuote?(): void;
  draft: string;
  onDraftChange(value: string): void;
  onCommandResult(result: CommandResult): void;
  /** Called immediately when a message is queued while disconnected (等待网络). */
  onQueueOffline?(content: string): void;
  /** Called immediately when a connected send is dispatched for optimistic UI display. */
  onOptimisticSend?(commandId: string, content: string): void;
  /** Called when the optimistic send resolves or times out. */
  onOptimisticSettle?(commandId: string, ok: boolean): void;
  focusAtEndToken?: number;
  /** Increment to start an upload (drag-and-drop onto the chat area). */
  uploadRequestToken?: number;
  theme?: 'dark' | 'light';
  sendAnchor?: RefObject<HTMLFormElement | null>;
};

type Feedback = { status: 'idle' | 'pending' | 'success' | 'error'; message: string };
const lineHeightPx = 24;
const maxLines = 6;
const COMMAND_TIMEOUT_MS = 15_000;

/** Formats a single- or multi-line quote so continuation lines stay inside the quote block. */
export function formatQuotedMessage(quote: QuoteDraft, reply: string): string {
  const lines = quote.content.replace(/\r\n/g, '\n').split('\n');
  const quoted = lines.map((line, index) => (index === 0 ? `> ${quote.displayName}: ${line}` : `> ${line}`)).join('\n');
  return `${quoted}\n${reply}`;
}

type MentionMatch = { start: number; end: number; query: string };

function findMentionMatch(text: string, caret: number): MentionMatch | null {
  const before = text.slice(0, caret);
  const match = /(?:^|[\s(（【])@([^\s@]{0,24})$/.exec(before);
  if (!match) return null;
  const query = match[1];
  const atIndex = before.length - query.length - 1;
  return { start: atIndex, end: caret, query };
}

/**
 * Bottom composer (spec §8): attach · auto-growing textarea (1–6 lines) · emoji · send.
 * Enter sends, Shift+Enter breaks the line, Enter during IME composition never sends.
 * Supports unified 15s timeout unlock, multi-line quotes, @ mention picker, and Ctrl+V image paste.
 */
export function Composer({
  state, bridge, quote = null, onClearQuote, draft, onDraftChange, onCommandResult,
  onQueueOffline, onOptimisticSend, onOptimisticSettle,
  focusAtEndToken = 0, uploadRequestToken = 0, theme = 'dark', sendAnchor
}: ComposerProps) {
  const [feedback, setFeedback] = useState<Feedback>({ status: 'idle', message: '' });
  const [emojiOpen, setEmojiOpen] = useState(false);
  const [pending, setPending] = useState(false);
  const [caret, setCaret] = useState<number | null>(null);
  const [mentionIndex, setMentionIndex] = useState(0);
  const [mentionDismissedAt, setMentionDismissedAt] = useState<number | null>(null);
  const { uploads, beginUpload, dismissUpload } = useAttachmentUploads(bridge);
  const mountedRef = useRef(true);
  const latestDraftRef = useRef(draft);
  const pendingIdRef = useRef<string | null>(null);
  const unsubscribeRef = useRef<(() => void) | null>(null);
  const timeoutRef = useRef<number | null>(null);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  // IME 组字期间（拼音未上屏）不发送：否则会把 "nei'r" 这样的原始拼音当成消息。
  const composingRef = useRef(false);
  const emojiButtonRef = useRef<HTMLButtonElement>(null);
  const active = state.navigation.activeConversation;
  const groupId = active?.kind === 'group' && state.groupAttachments ? active.id : undefined;
  const canSendImage = state.edition === 'online' && (active?.kind === 'dm' || Boolean(groupId));
  const fileTarget = state.onlineFiles ? active?.kind === 'dm' ? active.userCode : groupId : undefined;
  const uploadConversation = active?.kind === 'room' ? active.id
    : active?.kind === 'dm' ? `dm:${active.userCode}` : active?.kind === 'group' ? `group:${active.id}` : undefined;
  latestDraftRef.current = draft;
  const hasText = draft.trim().length > 0;
  const closeEmoji = useCallback((restoreFocus: boolean) => {
    setEmojiOpen(false);
    if (restoreFocus) emojiButtonRef.current?.focus();
  }, []);

  const clearPendingTimer = useCallback(() => {
    if (timeoutRef.current !== null) {
      window.clearTimeout(timeoutRef.current);
      timeoutRef.current = null;
    }
  }, []);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      clearPendingTimer();
      unsubscribeRef.current?.();
      unsubscribeRef.current = null;
      pendingIdRef.current = null;
    };
  }, [clearPendingTimer]);

  useLayoutEffect(() => {
    if (focusAtEndToken === 0 || !textareaRef.current) return;
    const textarea = textareaRef.current;
    textarea.focus();
    textarea.setSelectionRange(textarea.value.length, textarea.value.length);
  }, [focusAtEndToken]);

  // Auto-grow between one and six lines; beyond that the textarea scrolls internally.
  const resizeInput = useCallback(() => {
    const textarea = textareaRef.current;
    if (!textarea) return;
    textarea.style.height = 'auto';
    const contentHeight = textarea.scrollHeight;
    const maxHeight = lineHeightPx * maxLines + 16;
    const next = Math.min(contentHeight, maxHeight);
    textarea.style.height = next > 0 ? `${next}px` : '';
    textarea.style.overflowY = contentHeight > maxHeight ? 'auto' : 'hidden';
  }, []);

  useLayoutEffect(resizeInput, [draft, resizeInput]);

  useLayoutEffect(() => {
    const textarea = textareaRef.current;
    if (!textarea) return;
    let previousWidth = textarea.getBoundingClientRect().width;
    let frame = 0;
    const observer = new ResizeObserver(([entry]) => {
      const width = entry.borderBoxSize[0].inlineSize;
      if (width === previousWidth) return;
      previousWidth = width;
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(resizeInput);
    });
    observer.observe(textarea, { box: 'border-box' });
    return () => {
      observer.disconnect();
      cancelAnimationFrame(frame);
    };
  }, [resizeInput]);

  const mentionMatch = useMemo(() => {
    if (caret === null || active?.kind === 'dm' || state.members.length === 0) return null;
    const match = findMentionMatch(draft, caret);
    if (!match || match.start === mentionDismissedAt) return null;
    return match;
  }, [active?.kind, caret, draft, mentionDismissedAt, state.members.length]);

  const mentionCandidates = useMemo(() => {
    if (!mentionMatch) return [];
    const q = mentionMatch.query.toLowerCase();
    return state.members
      .filter((member) => member.userCode.toLowerCase() !== state.identity.userCode.toLowerCase())
      .filter((member) => !q || `${member.displayName} ${member.userCode}`.toLowerCase().includes(q))
      .slice(0, 6);
  }, [mentionMatch, state.identity.userCode, state.members]);

  const mentionOpen = Boolean(mentionMatch && mentionCandidates.length > 0);
  const clampedMentionIndex = mentionCandidates.length > 0 ? Math.min(mentionIndex, mentionCandidates.length - 1) : 0;

  const insertMention = useCallback((member: MemberSummary) => {
    if (!mentionMatch) return;
    const value = latestDraftRef.current;
    const insertion = `@${member.displayName} `;
    const next = `${value.slice(0, mentionMatch.start)}${insertion}${value.slice(mentionMatch.end)}`;
    onDraftChange(next);
    const nextCaret = mentionMatch.start + insertion.length;
    setCaret(nextCaret);
    setMentionIndex(0);
    setMentionDismissedAt(null);
    requestAnimationFrame(() => {
      const textarea = textareaRef.current;
      if (!textarea) return;
      textarea.focus();
      textarea.setSelectionRange(nextCaret, nextCaret);
    });
  }, [mentionMatch, onDraftChange]);

  function submit() {
    if (composingRef.current) return;
    const submittedDraft = draft;
    const trimmed = submittedDraft.trim();
    if (!trimmed || !active || pendingIdRef.current) return;
    const content = quote ? formatQuotedMessage(quote, trimmed) : trimmed;

    // When offline/reconnecting and the workspace provides an offline outbox, queue locally instead of failing.
    if (state.connection.phase !== 'connected' && onQueueOffline) {
      onQueueOffline(content);
      onDraftChange('');
      if (quote) onClearQuote?.();
      setFeedback({ status: 'idle', message: '' });
      return;
    }

    const command = active.kind === 'room'
      ? createCommand('chat.sendRoom', { room: active.id, content })
      : active.kind === 'group' ? createCommand('chat.sendGroup', { groupId: active.id, content })
      : createCommand('chat.sendPrivate', { targetUserCode: active.userCode, content });
    pendingIdRef.current = command.id;
    setPending(true);
    setFeedback({ status: 'pending', message: '正在发送…' });
    onOptimisticSend?.(command.id, content);

    const settle = () => {
      clearPendingTimer();
      unsubscribeRef.current?.();
      unsubscribeRef.current = null;
      pendingIdRef.current = null;
    };

    const unsubscribe = bridge.subscribeCommandResult((result) => {
      if (result.id !== command.id || pendingIdRef.current !== command.id) return;
      settle();
      onOptimisticSettle?.(command.id, result.ok);
      if (!mountedRef.current) return;
      setPending(false);
      onCommandResult(result);
      if (result.ok) {
        if (latestDraftRef.current === submittedDraft) onDraftChange('');
        if (quote) onClearQuote?.();
        setFeedback({ status: 'idle', message: '' });
        return;
      }
      setFeedback({ status: 'error', message: result.error?.message ?? '消息发送失败。' });
    });
    unsubscribeRef.current = unsubscribe;
    timeoutRef.current = window.setTimeout(() => {
      if (pendingIdRef.current !== command.id) return;
      settle();
      onOptimisticSettle?.(command.id, false);
      if (!mountedRef.current) return;
      setPending(false);
      setFeedback({ status: 'error', message: '发送超时（15 秒未收到响应），请重试。' });
    }, COMMAND_TIMEOUT_MS);
    bridge.dispatch(command);
  }

  function onKeyDown(event: KeyboardEvent<HTMLTextAreaElement>) {
    if (mentionOpen) {
      if (event.key === 'ArrowDown') {
        event.preventDefault();
        setMentionIndex((index) => (index + 1) % mentionCandidates.length);
        return;
      }
      if (event.key === 'ArrowUp') {
        event.preventDefault();
        setMentionIndex((index) => (index - 1 + mentionCandidates.length) % mentionCandidates.length);
        return;
      }
      if (event.key === 'Enter' || event.key === 'Tab') {
        event.preventDefault();
        const picked = mentionCandidates[clampedMentionIndex];
        if (picked) insertMention(picked);
        return;
      }
      if (event.key === 'Escape') {
        event.preventDefault();
        event.stopPropagation();
        if (mentionMatch) setMentionDismissedAt(mentionMatch.start);
        return;
      }
    }
    if (event.key === 'Escape' && quote) {
      event.preventDefault();
      event.stopPropagation();
      onClearQuote?.();
      return;
    }
    // keyCode 229 is reported by some IMEs before isComposing is set.
    if (event.key !== 'Enter' || event.shiftKey || event.nativeEvent.isComposing || event.keyCode === 229) return;
    event.preventDefault();
    submit();
  }

  const insertEmoji = useCallback((emoji: string) => {
    const textarea = textareaRef.current;
    const value = latestDraftRef.current;
    const start = textarea?.selectionStart ?? value.length;
    const end = textarea?.selectionEnd ?? start;
    onDraftChange(`${value.slice(0, start)}${emoji}${value.slice(end)}`);
    setEmojiOpen(false);
    requestAnimationFrame(() => {
      if (!textarea) return;
      textarea.focus();
      const cursor = start + emoji.length;
      textarea.setSelectionRange(cursor, cursor);
    });
  }, [onDraftChange]);

  const chooseUpload = useCallback(() => {
    if (!active || pendingIdRef.current) return;
    if (active.kind !== 'room') return;
    const command = createCommand('attachment.chooseUpload', { room: active.id });
    beginUpload(command.id, active.id);
    bridge.dispatch(command);
  }, [active, beginUpload, bridge]);

  const sendFiles = useCallback((dropId?: string) => {
    if (!fileTarget) return;
    const scope = groupId ? { groupId } : { targetUserCode: fileTarget };
    const command = createCommand(dropId ? 'onlineFile.dropUpload' : 'onlineFile.chooseUpload', { ...scope, ...(dropId ? { dropId } : {}) });
    beginUpload(command.id, groupId ? `group:${groupId}` : `dm:${fileTarget}`);
    bridge.dispatch(command);
  }, [fileTarget, groupId, beginUpload, bridge]);

  useEffect(() => {
    const runtime = window.runtime;
    if (!fileTarget || !runtime?.OnFileDrop) return;
    runtime.OnFileDrop((_x, _y, dropId) => sendFiles(dropId), true);
    return () => runtime.OnFileDropOff?.();
  }, [fileTarget, sendFiles]);

  const chooseImage = useCallback(() => {
    if (!active || pendingIdRef.current) return;
    if (canSendImage && (active.kind === 'dm' || groupId)) {
      const command = createCommand('image.chooseUpload', active.kind === 'dm' ? { targetUserCode: active.userCode } : { groupId });
      pendingIdRef.current = command.id;
      setPending(true);
      setFeedback({ status: 'pending', message: '正在发送图片…' });
      const settle = () => {
        clearPendingTimer();
        unsubscribeRef.current?.();
        unsubscribeRef.current = null;
        pendingIdRef.current = null;
      };
      const unsubscribe = bridge.subscribeCommandResult((result) => {
        if (result.id !== command.id) return;
        settle();
        if (!mountedRef.current) return;
        setPending(false);
        setFeedback(result.ok ? { status: 'idle', message: '' } : { status: 'error', message: result.error?.message ?? '图片发送失败。' });
      });
      unsubscribeRef.current = unsubscribe;
      timeoutRef.current = window.setTimeout(() => {
        if (pendingIdRef.current !== command.id) return;
        settle();
        if (!mountedRef.current) return;
        setPending(false);
        setFeedback({ status: 'error', message: '图片发送超时（15 秒未收到响应），请重试。' });
      }, COMMAND_TIMEOUT_MS);
      bridge.dispatch(command);
    }
  }, [active, bridge, canSendImage, clearPendingTimer, groupId]);

  function onPaste(event: ClipboardEvent<HTMLTextAreaElement>) {
    const clipboard = event.clipboardData;
    if (!clipboard) return;
    const hasImageItem = Array.from(clipboard.items ?? []).some((item) => item.type.startsWith('image/'));
    const hasImageFile = Array.from(clipboard.files ?? []).some((file) => file.type.startsWith('image/'));
    if (!hasImageItem && !hasImageFile) return;
    event.preventDefault();
    if (canSendImage) {
      chooseImage();
      return;
    }
    if (fileTarget) {
      sendFiles();
      return;
    }
    if (active?.kind === 'room') {
      chooseUpload();
      toast('检测到粘贴图片，请选择要加密发送的图片文件');
    }
  }

  const firstUploadToken = useRef(uploadRequestToken);
  useEffect(() => {
    if (uploadRequestToken !== firstUploadToken.current) chooseUpload();
    // Only react to a new token, not to chooseUpload's identity.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [uploadRequestToken]);

  function retryUpload(commandId: string) {
    const upload = uploads[commandId];
    if (!upload || upload.room !== uploadConversation) return;
    dismissUpload(commandId);
    if (fileTarget) sendFiles();
    else chooseUpload();
  }

  const visibleUploads = Object.entries(uploads).filter(([, upload]) => upload.phase !== 'completed' && upload.room === uploadConversation);

  return (
    <div className="shrink-0 bg-transparent pb-4 pt-2">
      <div className="chat-column flex flex-col gap-2">
        {feedback.status === 'error' && <CommandFeedback {...feedback} />}
        <div data-testid="upload-cards" className="flex flex-col gap-2 empty:hidden">
          {visibleUploads.map(([commandId, upload]) => (
            <UploadCard key={commandId} commandId={commandId} upload={upload} onRemove={() => dismissUpload(commandId)} onRetry={() => retryUpload(commandId)} />
          ))}
        </div>
        <div className="composer-surface surface-glass relative rounded-card shadow-float transition-colors duration-[var(--dur-hover)]">
          {mentionOpen && (
            <div role="listbox" aria-label="提及成员"
              className="surface-glass absolute bottom-full left-2 right-2 z-30 mb-2 flex max-h-52 flex-col gap-0.5 overflow-y-auto rounded-[10px] border border-divider bg-elevated p-1 shadow-dialog">
              {mentionCandidates.map((member, index) => {
                const activeOption = index === clampedMentionIndex;
                return (
                  <button key={member.userCode} type="button" role="option" aria-selected={activeOption}
                    onMouseDown={(event) => { event.preventDefault(); insertMention(member); }}
                    className={cn('press flex w-full cursor-pointer items-center gap-2 rounded-sm px-2.5 py-1.5 text-left text-body text-ink',
                      activeOption ? 'bg-active font-medium' : 'hover:bg-hover')}>
                    <Avatar name={member.displayName} seed={member.userCode} size={22} online={member.online} ringClass={activeOption ? 'ring-active' : 'ring-elevated'} />
                    <span className="min-w-0 flex-1 truncate">{member.displayName}</span>
                    <span className="num shrink-0 text-small text-ink-3">#{member.userCode}</span>
                  </button>
                );
              })}
            </div>
          )}
          <AnimatePresence initial={false}>
            {quote && (
              <motion.div data-testid="composer-quote" initial={{ opacity: 0, y: 8 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0, y: 8 }} transition={{ duration: 0.2, ease }}
                className="flex items-center gap-3 border-b border-divider px-4 py-2">
                <span aria-hidden="true" className="h-8 w-[3px] shrink-0 rounded-full bg-accent" />
                <blockquote className="min-w-0 flex-1 text-small">
                  <span className="visually-hidden">&gt; </span>
                  <strong className="block truncate font-semibold text-accent-text">{quote.displayName}</strong>
                  <span className="visually-hidden">: </span>
                  <span className="block line-clamp-2 whitespace-pre-line text-ink-2">{quote.content}</span>
                </blockquote>
                {onClearQuote && <IconButton size="sm" label="移除引用" tooltip="取消回复（Esc）" onClick={onClearQuote}><X size={16} aria-hidden="true" /></IconButton>}
              </motion.div>
            )}
          </AnimatePresence>
          <form ref={sendAnchor} className="flex items-end gap-1 p-1" onSubmit={(event) => { event.preventDefault(); submit(); }}>
            <IconButton label="添加附件" tooltip="发送附件" disabled={!fileTarget && active?.kind !== 'room'}
              onClick={fileTarget ? () => sendFiles() : chooseUpload}>
              <Paperclip size={20} aria-hidden="true" />
            </IconButton>
            {canSendImage && <IconButton label="发送图片" tooltip="发送图片" disabled={pending} onClick={chooseImage}>
              <ImagePlus size={20} aria-hidden="true" />
            </IconButton>}
            <textarea ref={textareaRef} aria-label="消息输入框" rows={1} value={draft} data-hotkey="composer"
              onChange={(event) => {
                onDraftChange(event.target.value);
                setCaret(event.target.selectionStart);
                setMentionDismissedAt(null);
              }}
              onSelect={(event) => setCaret(event.currentTarget.selectionStart)}
              onClick={(event) => setCaret(event.currentTarget.selectionStart)}
              onKeyUp={(event) => setCaret(event.currentTarget.selectionStart)}
              onKeyDown={onKeyDown}
              onPaste={onPaste}
              onCompositionStart={() => { composingRef.current = true; }}
              onCompositionEnd={(event) => { composingRef.current = false; onDraftChange(event.currentTarget.value); }}
              placeholder={active ? (active.kind === 'room' ? `发送到 #${active.title}` : `发消息给 ${active.title}`) : '输入消息…'}
              style={{ lineHeight: lineHeightPx + 'px' }}
              className="min-h-9 min-w-0 flex-1 resize-none bg-transparent px-2 py-2 text-message text-ink outline-none placeholder:text-placeholder focus-visible:outline-none" />
            <span className="relative">
              <span data-emoji-trigger="">
                <IconButton ref={emojiButtonRef} label="表情" tooltip="表情" aria-expanded={emojiOpen} onClick={() => setEmojiOpen((open) => !open)}>
                  <Smile size={20} aria-hidden="true" />
                </IconButton>
              </span>
              <AnimatePresence>
                {emojiOpen && <EmojiPopover theme={theme} onSelect={insertEmoji} onClose={closeEmoji} />}
              </AnimatePresence>
            </span>
            <AnimatePresence initial={false}>
              {hasText && (
                <motion.span key="send" initial={{ opacity: 0, scale: 0.85 }} animate={{ opacity: 1, scale: 1 }}
                  exit={{ opacity: 0, scale: 0.85, transition: { duration: scaled(0.13), ease: easeExit } }}
                  transition={{ duration: scaled(0.2), ease }}>
                  <button type="submit" aria-label="发送消息" title="发送（Enter）" disabled={pending}
                    className={cn('press inline-flex size-8 cursor-pointer items-center justify-center rounded-md bg-accent-strong text-on-accent disabled:cursor-not-allowed disabled:opacity-50')}>
                    <SendHorizontal size={18} aria-hidden="true" />
                  </button>
                </motion.span>
              )}
            </AnimatePresence>
          </form>
        </div>
      </div>
    </div>
  );
}
