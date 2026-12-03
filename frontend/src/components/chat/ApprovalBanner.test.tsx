import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import type { ConnectionApprovalRequest } from '../../bridge/types';
import { ApprovalBanner } from './ApprovalBanner';

const start = Date.parse('2026-10-21T10:00:00Z');

function request(id: string, ageMs = 0): ConnectionApprovalRequest {
  return { id, displayName: `User${id}`, userCode: `U00${id}`, requestedAt: new Date(start - ageMs).toISOString() };
}

describe('ApprovalBanner', () => {
  let now = start;
  const clock = () => now;
  const advance = async (ms: number) => {
    now += ms;
    await act(async () => { vi.advanceTimersByTime(ms); });
  };

  beforeEach(() => { vi.useFakeTimers(); now = start; });
  afterEach(() => { cleanup(); vi.useRealTimers(); });

  it('is a non-blocking region, not a dialog, with the oldest request and its countdown', () => {
    render(<ApprovalBanner requests={[request('1', 15_000), request('2')]} onResolve={vi.fn()} onOpenAll={vi.fn()} now={clock} />);

    const banner = screen.getByRole('region', { name: '待审批连接' });
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    expect(banner).toHaveTextContent('User1#U001');
    expect(screen.getByRole('timer', { name: '剩余 45 秒' })).toBeInTheDocument();
  });

  it('allows or denies the shown request', () => {
    const onResolve = vi.fn();
    const first = request('1');
    render(<ApprovalBanner requests={[first]} onResolve={onResolve} onOpenAll={vi.fn()} now={clock} />);

    fireEvent.click(screen.getByRole('button', { name: '允许' }));
    fireEvent.click(screen.getByRole('button', { name: '拒绝' }));

    expect(onResolve).toHaveBeenNthCalledWith(1, first, true);
    expect(onResolve).toHaveBeenNthCalledWith(2, first, false);
  });

  it('offers the full list when more than one request is waiting', () => {
    const onOpenAll = vi.fn();
    render(<ApprovalBanner requests={[request('1'), request('2'), request('3')]} onResolve={vi.fn()} onOpenAll={onOpenAll} now={clock} />);

    fireEvent.click(screen.getByRole('button', { name: '还有 2 条待处理' }));

    expect(onOpenAll).toHaveBeenCalledTimes(1);
  });

  it('shows no list button for a single request', () => {
    render(<ApprovalBanner requests={[request('1')]} onResolve={vi.fn()} onOpenAll={vi.fn()} now={clock} />);
    expect(screen.queryByRole('button', { name: /待处理/ })).not.toBeInTheDocument();
  });

  it('expires the request at the 60 second server timeout and then disappears', async () => {
    const onResolve = vi.fn();
    render(<ApprovalBanner requests={[request('1', 50_000)]} onResolve={onResolve} onOpenAll={vi.fn()} now={clock} />);

    await advance(10_000);
    expect(screen.getByText('请求已超时')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: '允许' })).toBeDisabled();
    fireEvent.click(screen.getByRole('button', { name: '允许' }));
    expect(onResolve).not.toHaveBeenCalled();

    await advance(1_600);
    expect(screen.queryByRole('region', { name: '待审批连接' })).not.toBeInTheDocument();
  });

  it('renders nothing without requests', () => {
    render(<ApprovalBanner requests={[]} onResolve={vi.fn()} onOpenAll={vi.fn()} now={clock} />);
    expect(screen.queryByRole('region', { name: '待审批连接' })).not.toBeInTheDocument();
  });
});
