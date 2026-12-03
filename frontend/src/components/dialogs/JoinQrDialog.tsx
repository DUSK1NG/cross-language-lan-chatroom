import { useCallback, useEffect, useMemo, useRef, useState } from 'react';

import { createCommand } from '../../bridge/chatBridge';
import type { ChatBridgeClient, JoinCodeState, JoinInvite } from '../../bridge/types';
import { useCountdown } from '../../hooks/useCountdown';
import { formatCountdown } from '../../lib/joinCode';
import { qrMatrix, qrPath } from '../../lib/qr';
import { Button } from '../ui/button';
import { Dialog } from '../ui/dialog';

type JoinQrDialogProps = {
  bridge: ChatBridgeClient;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  join: JoinCodeState;
};

/** The owner's invitation as a QR code, with the code and certificate check code in large type. */
export function JoinQrDialog({ bridge, open, onOpenChange, join }: JoinQrDialogProps) {
  const [invite, setInvite] = useState<JoinInvite | null>(null);
  const [error, setError] = useState('');
  const [host, setHost] = useState('');
  const hostRef = useRef('');
  const pending = useRef('');
  const remaining = useCountdown(join.secondsLeft, join.code);

  const request = useCallback(() => {
    const address = hostRef.current.trim();
    const command = createCommand('session.joinInvite', address ? { serverIp: address } : {});
    pending.current = command.id;
    setError('');
    bridge.dispatch(command);
  }, [bridge]);

  useEffect(() => bridge.subscribeCommandResult((result) => {
    if (result.id !== pending.current) return;
    if (!result.ok) {
      pending.current = '';
      setInvite(null);
      setError(result.error?.message ?? '无法生成二维码');
    } else if (result.joinInvite) {
      pending.current = '';
      setInvite(result.joinInvite);
    }
  }), [bridge]);

  // A new code means a new link, so the QR is requested again each time it changes.
  useEffect(() => {
    if (open) request();
  }, [open, join.code, request]);

  const matrix = useMemo(() => (invite ? qrMatrix(invite.uri) : null), [invite]);

  return (
    <Dialog open={open} onOpenChange={onOpenChange} title="入房二维码"
      description="同一局域网内的新人扫码即可进入。二维码里没有密码或密钥。">
      <div className="flex flex-col items-center gap-4">
        {matrix && invite && (
          <svg role="img" aria-label="入房二维码" viewBox={`-4 -4 ${matrix.length + 8} ${matrix.length + 8}`}
            className="size-[240px] rounded-[10px] bg-white text-black" shapeRendering="crispEdges">
            <path d={qrPath(matrix)} fill="currentColor" />
          </svg>
        )}
        {error && (
          <div className="flex w-full flex-col gap-2">
            <p role="alert" className="text-small text-danger-text">{error}</p>
            <label htmlFor="join-qr-host" className="text-small font-medium text-ink-2">房主地址</label>
            <div className="flex gap-2">
              <input id="join-qr-host" value={host} placeholder="例如 192.168.1.20" autoComplete="off"
                onChange={(event) => { setHost(event.target.value); hostRef.current = event.target.value; }}
                className="h-10 min-w-0 flex-1 rounded-[8px] border-[0.5px] border-divider bg-input px-3 text-body text-ink outline-none focus:border-accent" />
              <Button variant="primary" onClick={request}>重新生成</Button>
            </div>
          </div>
        )}
        <div className="flex flex-col items-center gap-1">
          <span aria-label="当前入房码" className="tabular-nums text-[44px] font-semibold leading-none tracking-[0.2em] text-ink">{join.code}</span>
          <span role="timer" aria-label={`入房码剩余 ${formatCountdown(remaining)}`} className="tabular-nums text-small text-ink-3">
            {remaining > 0 ? `${formatCountdown(remaining)} 后过期` : '已过期，请刷新'}
          </span>
        </div>
        {invite && (
          <p className="text-center text-small text-ink-2">
            证书核对码 <strong className="tabular-nums text-body text-ink">{invite.certificateCode}</strong>
            <span className="block">新人首次连接时会看到同样的 4 位数，对不上请不要继续。</span>
          </p>
        )}
      </div>
    </Dialog>
  );
}
