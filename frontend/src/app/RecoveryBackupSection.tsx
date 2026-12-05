import { useEffect, useId, useRef, useState } from 'react';
import { Check, CloudDownload, CloudUpload, Copy, KeyRound, RotateCcw } from 'lucide-react';

import { createCommand } from '../bridge/chatBridge';
import type { BridgeState, ChatBridgeClient } from '../bridge/types';
import { Button } from '../components/ui/button';

const RECOVERY_CODE_MIN_CHARS = 12;

type RecoveryBackupSectionProps = {
  bridge: ChatBridgeClient;
  state: BridgeState;
};

type PendingAction = 'generate' | 'create' | 'restore' | 'reset';

export function RecoveryBackupSection({ bridge, state }: RecoveryBackupSectionProps) {
  const inputId = useId();
  const hintId = `${inputId}-hint`;
  const errorId = `${inputId}-recovery-code-error`;

  const [code, setCode] = useState('');
  const [touched, setTouched] = useState(false);
  const [busy, setBusy] = useState<PendingAction | null>(null);
  const [feedback, setFeedback] = useState<{ tone: 'ok' | 'err'; text: string } | null>(null);
  const [confirmReset, setConfirmReset] = useState(false);
  const [resetFeedback, setResetFeedback] = useState<{ tone: 'ok' | 'err'; text: string } | null>(null);

  // Copy button feedback state (kept outside the <button> as role="status" per copy-button guidance).
  const [copyState, setCopyState] = useState<'idle' | 'copied' | 'failed'>('idle');
  const [copyStatusText, setCopyStatusText] = useState('');
  const copyTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const lastAnnouncedRef = useRef('');

  const pendingRef = useRef<{ id: string; action: PendingAction } | null>(null);
  const inputRef = useRef<HTMLInputElement>(null);

  const trimmed = code.trim();
  const validationError = trimmed.length === 0
    ? '请输入或生成聊天记录恢复码'
    : trimmed.length < RECOVERY_CODE_MIN_CHARS
      ? `聊天记录恢复码至少需要 ${RECOVERY_CODE_MIN_CHARS} 个字符`
      : null;
  const showError = touched && validationError !== null;

  useEffect(() => {
    const off = bridge.subscribeCommandResult((result) => {
      const pending = pendingRef.current;
      if (!pending || pending.id !== result.id) return;
      pendingRef.current = null;
      setBusy(null);

      if (!result.ok) {
        const msg = result.error?.message || '操作失败，请重试';
        if (pending.action === 'reset') {
          setResetFeedback({ tone: 'err', text: msg });
        } else {
          setFeedback({ tone: 'err', text: msg });
        }
        return;
      }

      if (pending.action === 'generate') {
        if (result.recoveryCode) {
          setCode(result.recoveryCode);
          setTouched(false);
          setFeedback({ tone: 'ok', text: '已生成新的聊天记录恢复码，请立即复制并妥善保存。' });
        }
      } else if (pending.action === 'create') {
        const rev = result.recoveryBackup?.revision ?? 1;
        setFeedback({ tone: 'ok', text: `已加密备份到云端（版本 #${rev}），服务器仅保存密文。` });
      } else if (pending.action === 'restore') {
        const msgs = result.recoveryBackup?.restoredMessages ?? 0;
        const groups = result.recoveryBackup?.restoredGroups ?? 0;
        setFeedback({ tone: 'ok', text: `已恢复 ${msgs} 条消息（涉及 ${groups} 个会话）。` });
      } else if (pending.action === 'reset') {
        setConfirmReset(false);
        setResetFeedback({ tone: 'ok', text: '本地加密钥匙已重置，已向当前群聊请求重新入组。' });
      }
    });
    return () => {
      off();
      if (copyTimerRef.current !== null) clearTimeout(copyTimerRef.current);
    };
  }, [bridge]);

  const sendCommand = (action: PendingAction, type: string, payload: Record<string, unknown>) => {
    const cmd = createCommand(type, payload);
    pendingRef.current = { id: cmd.id, action };
    setBusy(action);
    if (action === 'reset') {
      setResetFeedback(null);
    } else {
      setFeedback(null);
    }
    bridge.dispatch(cmd);
  };

  const announceCopy = (ok: boolean) => {
    if (copyTimerRef.current !== null) clearTimeout(copyTimerRef.current);
    let msg = ok ? '已复制' : '复制失败';
    if (msg === lastAnnouncedRef.current) msg += '\u00A0';
    lastAnnouncedRef.current = msg;
    setCopyState(ok ? 'copied' : 'failed');
    setCopyStatusText(msg);
    copyTimerRef.current = setTimeout(() => {
      setCopyState('idle');
      setCopyStatusText('');
    }, 2000);
  };

  const handleCopy = async () => {
    if (!trimmed) return;
    try {
      if (navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(trimmed);
      } else {
        bridge.dispatch(createCommand('message.copy', { text: trimmed }));
      }
      announceCopy(true);
    } catch {
      announceCopy(false);
    }
  };

  const ensureValidCode = () => {
    setTouched(true);
    if (validationError) {
      inputRef.current?.focus();
      return false;
    }
    return true;
  };

  return (
    <>
      {state.edition === 'online' && (
        <section aria-label="聊天记录恢复码备份" className="flex flex-col gap-2">
          <h3 className="px-1 text-small font-medium text-ink-3">聊天记录恢复码</h3>
          <div className="flex flex-col gap-3 rounded-[10px] border border-divider bg-sidebar p-4">
            <p id={hintId} className="text-small text-ink-2">
              聊天记录会先在本地使用「聊天记录恢复码」加密，再将密文备份到云端。服务器不保存明文也无法找回恢复码，请妥善保管。
            </p>
            <div className="flex flex-col gap-1.5">
              <label htmlFor={inputId} className="text-body font-medium text-ink">
                聊天记录恢复码
              </label>
              <div className="flex flex-wrap items-center gap-2">
                <input
                  ref={inputRef}
                  id={inputId}
                  type="text"
                  autoComplete="off"
                  spellCheck={false}
                  value={code}
                  placeholder="例如：ABCD-EFGH-JKLM-NPQR-STVW-1234"
                  aria-invalid={showError ? 'true' : 'false'}
                  aria-describedby={showError ? `${hintId} ${errorId}` : hintId}
                  onChange={(event) => setCode(event.target.value)}
                  onBlur={() => setTouched(true)}
                  className="num h-10 min-w-[220px] flex-1 rounded-md border border-divider bg-input px-3 font-mono text-body text-ink placeholder:text-placeholder focus-visible:outline-2 focus-visible:outline-accent aria-[invalid=true]:border-danger-border"
                />
                <span className="inline-flex items-center gap-2">
                  <Button
                    type="button"
                    variant="secondary"
                    aria-label="复制聊天记录恢复码"
                    data-copied={copyState === 'copied' ? '' : undefined}
                    data-failed={copyState === 'failed' ? '' : undefined}
                    onClick={handleCopy}
                    className="min-h-9 min-w-9"
                  >
                    {copyState === 'copied'
                      ? <Check size={16} aria-hidden="true" />
                      : <Copy size={16} aria-hidden="true" />}
                    <span>复制</span>
                  </Button>
                  <span
                    role="status"
                    aria-live="polite"
                    className={copyStatusText ? 'text-small text-ink-2 opacity-100 transition-opacity' : 'visually-hidden opacity-0'}
                  >
                    {copyStatusText}
                  </span>
                </span>
              </div>
              {showError && (
                <p id={errorId} className="text-small text-danger-text">
                  {validationError}
                </p>
              )}
            </div>
            <div className="flex flex-wrap items-center gap-2">
              <Button
                type="button"
                variant="secondary"
                disabled={busy !== null}
                onClick={() => sendCommand('generate', 'recovery.backup.generateCode', {})}
              >
                <KeyRound size={16} aria-hidden="true" />
                生成聊天记录恢复码
              </Button>
              <Button
                type="button"
                variant="primary"
                disabled={busy !== null}
                onClick={() => {
                  if (!ensureValidCode()) return;
                  sendCommand('create', 'recovery.backup.create', { recoveryCode: trimmed });
                }}
              >
                <CloudUpload size={16} aria-hidden="true" />
                加密并备份到云端
              </Button>
              <Button
                type="button"
                variant="secondary"
                disabled={busy !== null}
                onClick={() => {
                  if (!ensureValidCode()) return;
                  sendCommand('restore', 'recovery.backup.restore', { recoveryCode: trimmed });
                }}
              >
                <CloudDownload size={16} aria-hidden="true" />
                从云端恢复聊天记录
              </Button>
            </div>
            {feedback && (
              <p
                role={feedback.tone === 'err' ? 'alert' : 'status'}
                className={feedback.tone === 'err' ? 'text-small text-danger-text' : 'text-small text-ink-2'}
              >
                {feedback.text}
              </p>
            )}
          </div>
        </section>
      )}

      <section aria-label="加密钥匙维护" className="flex flex-col gap-2">
        <h3 className="px-1 text-small font-medium text-danger-text">加密钥匙维护</h3>
        <div className="flex flex-col gap-3 rounded-[10px] border border-danger-border bg-danger-surface px-4 py-3.5">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <span className="flex min-w-0 flex-col">
              <span className="text-body font-medium text-ink">重置本地加密钥匙并重新入组</span>
              <small className="text-small text-ink-2">
                当本地钥匙损坏或长期无法解密群消息时使用。重置后会生成新钥匙并请求群内在线成员重新拉你入组，不影响之前已恢复的本地历史。
              </small>
            </span>
            {!confirmReset ? (
              <Button
                type="button"
                variant="danger-outline"
                disabled={busy !== null}
                onClick={() => setConfirmReset(true)}
              >
                <RotateCcw size={16} aria-hidden="true" />
                重置本地加密钥匙
              </Button>
            ) : (
              <div className="flex flex-wrap items-center gap-2">
                <Button
                  type="button"
                  variant="secondary"
                  disabled={busy !== null}
                  onClick={() => setConfirmReset(false)}
                >
                  取消
                </Button>
                <Button
                  type="button"
                  variant="danger-outline"
                  disabled={busy !== null}
                  onClick={() => sendCommand('reset', 'e2ee.resetKeys', { forceReset: false })}
                >
                  确认重置并重新入组
                </Button>
              </div>
            )}
          </div>
          {resetFeedback && (
            <p
              role={resetFeedback.tone === 'err' ? 'alert' : 'status'}
              className={resetFeedback.tone === 'err' ? 'text-small text-danger-text' : 'text-small text-ink-2'}
            >
              {resetFeedback.text}
            </p>
          )}
        </div>
      </section>
    </>
  );
}
