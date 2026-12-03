import { useEffect, useState } from 'react';
import { Check, Copy, Pencil, QrCode, RefreshCw } from 'lucide-react';

import { createCommand } from '../../bridge/chatBridge';
import type { ChatBridgeClient, JoinCodeState } from '../../bridge/types';
import { useCountdown } from '../../hooks/useCountdown';
import { cn } from '../../lib/cn';
import { formatCountdown, joinCodeLength } from '../../lib/joinCode';
import { JoinCodeInput } from '../connect/JoinCodeInput';
import { Button } from '../ui/button';
import { Switch } from '../ui/controls';
import { Dialog } from '../ui/dialog';
import { IconButton } from '../ui/icon-button';

type JoinCodeCapsuleProps = {
  bridge: ChatBridgeClient;
  join: JoinCodeState;
  onShowQr: () => void;
};

const ownerAction = (bridge: ChatBridgeClient, payload: Record<string, unknown>) =>
  bridge.dispatch(createCommand('admin.action', payload));

/** The owner's join code: the code, its time left, copy / refresh / custom, and the entrance switch. */
export function JoinCodeCapsule({ bridge, join, onShowQr }: JoinCodeCapsuleProps) {
  const remaining = useCountdown(join.secondsLeft, join.code);
  const [copied, setCopied] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const expired = join.open && remaining === 0;

  useEffect(() => {
    if (!copied) return undefined;
    const timer = window.setTimeout(() => setCopied(false), 1500);
    return () => window.clearTimeout(timer);
  }, [copied]);

  const copy = () => {
    bridge.dispatch(createCommand('message.copy', { text: join.code }));
    setCopied(true);
  };

  return (
    <div className="join-code-capsule flex shrink-0 items-center gap-1 rounded-full border-[0.5px] border-divider bg-input py-0.5 pl-3 pr-1">
      <span aria-label="当前入房码" className={cn('tabular-nums text-[17px] font-semibold tracking-[0.18em]', join.open && !expired ? 'text-ink' : 'text-ink-3')}>{join.code}</span>
      {join.open
        ? (expired
          ? <span className="px-1.5 text-small text-warning">已过期</span>
          : <span role="timer" aria-label={`入房码剩余 ${formatCountdown(remaining)}`} className="tabular-nums px-1.5 text-small text-ink-3">{formatCountdown(remaining)}</span>)
        : <span className="px-1.5 text-small text-ink-3">已关闭</span>}
      <IconButton size="sm" label="复制入房码" tooltip={copied ? '已复制' : '复制入房码'} onClick={copy}>
        {copied ? <Check size={16} aria-hidden="true" /> : <Copy size={16} aria-hidden="true" />}
      </IconButton>
      <IconButton size="sm" label="刷新入房码" tooltip="换一个新的入房码" onClick={() => ownerAction(bridge, { action: 'join_code_refresh' })}>
        <RefreshCw size={16} aria-hidden="true" />
      </IconButton>
      <IconButton size="sm" label="自定义入房码" tooltip="入房设置" onClick={() => setSettingsOpen(true)}>
        <Pencil size={16} aria-hidden="true" />
      </IconButton>
      <Switch label="允许新人加入" checked={join.open} onCheckedChange={(open) => ownerAction(bridge, { action: 'join_code_open', enabled: open })} />
      <IconButton size="sm" label="显示入房二维码" tooltip="二维码" onClick={onShowQr}>
        <QrCode size={16} aria-hidden="true" />
      </IconButton>
      <JoinSettingsDialog open={settingsOpen} onOpenChange={setSettingsOpen} bridge={bridge} join={join} />
    </div>
  );
}

function JoinSettingsDialog({ open, onOpenChange, bridge, join }: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  bridge: ChatBridgeClient;
  join: JoinCodeState;
}) {
  const [custom, setCustom] = useState('');
  const save = () => {
    if (custom.length !== joinCodeLength) return;
    ownerAction(bridge, { action: 'join_code_set', joinCode: custom });
    setCustom('');
    onOpenChange(false);
  };
  return (
    <Dialog open={open} onOpenChange={onOpenChange} title="入房设置"
      description="自定义的入房码和自动生成的一样，5 分钟后过期。">
      <div className="flex flex-col gap-5">
        <section className="flex flex-col gap-3">
          <h3 className="text-body font-medium">自定义 4 位入房码</h3>
          <JoinCodeInput value={custom} onChange={setCustom} />
          <Button variant="primary" disabled={custom.length !== joinCodeLength} onClick={save} aria-label="保存入房码">保存入房码</Button>
        </section>
        <section className="flex items-center gap-3 border-t border-divider pt-4">
          <span className="flex min-w-0 flex-1 flex-col">
            <strong className="text-body font-medium">新人需要我批准</strong>
            <small className="text-small text-ink-2">打开后，没有入房码的新人会在聊天区顶部请求你的批准。</small>
          </span>
          <Switch label="新人需要我批准" checked={join.manualApproval}
            onCheckedChange={(enabled) => ownerAction(bridge, { action: 'join_manual_approval', enabled })} />
        </section>
      </div>
    </Dialog>
  );
}
