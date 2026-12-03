import { useEffect, useMemo, useRef, useState } from 'react';
import { ShieldCheck } from 'lucide-react';

import type { ConnectionApprovalRequest } from '../../bridge/types';
import { Avatar } from '../ui/avatar';
import { Button } from '../ui/button';
import { deadlineFor, fadeAfterExpiryMs } from '../dialogs/ApprovalDialog';

type ApprovalBannerProps = {
  requests: ConnectionApprovalRequest[];
  onResolve: (request: ConnectionApprovalRequest, approve: boolean) => void;
  /** Opens the full list when several requests are waiting. */
  onOpenAll: () => void;
  /** Injectable clock for tests. */
  now?: () => number;
};

/**
 * A new member asking to join, shown above the messages with a countdown. It never takes focus
 * or blocks the composer, so the owner keeps typing and decides when ready.
 */
export function ApprovalBanner({ requests, onResolve, onOpenAll, now = Date.now }: ApprovalBannerProps) {
  const firstSeen = useRef(new Map<string, number>());
  const [clock, setClock] = useState(now);
  const deadlines = useMemo(() => {
    const map = new Map<string, number>();
    for (const request of requests) {
      if (!firstSeen.current.has(request.id)) firstSeen.current.set(request.id, now());
      map.set(request.id, deadlineFor(request, firstSeen.current.get(request.id)!));
    }
    return map;
  }, [requests, now]);

  useEffect(() => {
    if (requests.length === 0) return undefined;
    const timer = window.setInterval(() => setClock(now()), 250);
    return () => window.clearInterval(timer);
  }, [requests.length, now]);

  const visible = requests.filter((request) => clock < (deadlines.get(request.id) ?? 0) + fadeAfterExpiryMs);
  const current = visible[0];
  if (!current) return null;
  const remaining = Math.max(0, (deadlines.get(current.id) ?? 0) - clock);
  const expired = remaining === 0;
  const seconds = Math.ceil(remaining / 1000);
  const others = visible.length - 1;

  return (
    <section role="region" aria-label="待审批连接"
      className="approval-banner flex shrink-0 flex-wrap items-center gap-3 border-b border-divider bg-sidebar px-4 py-2.5">
      <Avatar name={current.displayName} seed={current.userCode} size={32} ringClass="ring-sidebar" />
      <div className="flex min-w-0 flex-1 flex-col">
        <strong className="flex min-w-0 items-center gap-1.5 text-body font-medium text-ink">
          <ShieldCheck size={16} aria-hidden="true" className="shrink-0 text-accent-text" />
          <span className="truncate">{current.displayName}#{current.userCode}</span>
          <span className="shrink-0 font-normal text-ink-2">请求加入</span>
        </strong>
        <span className="text-small text-ink-3">
          {expired ? '请求已超时' : <>剩余 <span role="timer" aria-label={`剩余 ${seconds} 秒`} className="tabular-nums">{seconds}</span> 秒，请通过可信渠道核对对方身份</>}
        </span>
      </div>
      {others > 0 && (
        <button type="button" onClick={onOpenAll} className="press cursor-pointer text-small text-accent-text hover:underline">还有 {others} 条待处理</button>
      )}
      <div className="flex shrink-0 gap-2">
        <Button variant="danger-outline" size="sm" disabled={expired} onClick={() => onResolve(current, false)}>拒绝</Button>
        <Button variant="primary" size="sm" disabled={expired} onClick={() => onResolve(current, true)}>允许</Button>
      </div>
    </section>
  );
}
