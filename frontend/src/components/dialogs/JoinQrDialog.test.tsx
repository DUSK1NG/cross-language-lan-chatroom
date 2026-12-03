import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { createFakeBridge } from '../../bridge/chatBridge';
import type { BridgeState, JoinCodeState, JoinInvite } from '../../bridge/types';
import { JoinQrDialog } from './JoinQrDialog';

const base: BridgeState = {
  schemaVersion: 1,
  connection: { phase: 'connected', statusText: '已连接', retryable: false },
  identity: { displayName: 'Alice', userCode: 'A001', admin: true },
  navigation: { page: 'workspace' },
  rooms: [], directMessages: [], activeMessages: [], members: [],
  permissions: { activeRoomCanManage: false },
  savedConnection: { serverIp: '127.0.0.1', serverPort: 8888, username: 'Alice', userCode: 'A001', caFile: '' }
};
const join = (code = 'AB3D'): JoinCodeState => ({ code, secondsLeft: 200, open: true, manualApproval: false });
const invite = (code = 'AB3D'): JoinInvite => ({
  uri: `lanchat://join?v=1&host=192.168.1.20&port=8888&code=${code}&fp=0427&name=Alice`,
  host: '192.168.1.20', port: 8888, code, certificateCode: '0427'
});
const requests = (bridge: ReturnType<typeof createFakeBridge>) => bridge.commands.filter((command) => command.type === 'session.joinInvite');

describe('JoinQrDialog', () => {
  beforeEach(() => { vi.useFakeTimers(); });
  afterEach(() => { cleanup(); vi.useRealTimers(); });

  it('asks the host for the invitation and shows the QR, the big code and the certificate code', async () => {
    const bridge = createFakeBridge(base);
    render(<JoinQrDialog bridge={bridge} open onOpenChange={vi.fn()} join={join()} />);
    expect(requests(bridge)).toHaveLength(1);

    await act(async () => { bridge.publishResult({ id: requests(bridge)[0].id, ok: true, joinInvite: invite() }); });

    const dialog = screen.getByRole('dialog', { name: '入房二维码' });
    const qr = screen.getByRole('img', { name: '入房二维码' });
    expect(dialog).toContainElement(qr);
    // Four modules of quiet zone on every side, as the QR standard asks.
    expect(qr.getAttribute('viewBox')).toMatch(/^-4 -4 (\d+) \1$/);
    expect(screen.getByLabelText('当前入房码')).toHaveTextContent('AB3D');
    expect(screen.getByLabelText('当前入房码')).toHaveClass('tabular-nums');
    expect(screen.getByText('0427')).toBeInTheDocument();
    expect(screen.getByRole('timer', { name: '入房码剩余 3:20' })).toBeInTheDocument();
  });

  it('asks again when the owner refreshes the code', async () => {
    const bridge = createFakeBridge(base);
    const { rerender } = render(<JoinQrDialog bridge={bridge} open onOpenChange={vi.fn()} join={join()} />);
    await act(async () => { bridge.publishResult({ id: requests(bridge)[0].id, ok: true, joinInvite: invite() }); });

    rerender(<JoinQrDialog bridge={bridge} open onOpenChange={vi.fn()} join={join('WXYZ')} />);
    expect(requests(bridge)).toHaveLength(2);
    await act(async () => { bridge.publishResult({ id: requests(bridge)[1].id, ok: true, joinInvite: invite('WXYZ') }); });

    expect(screen.getByLabelText('当前入房码')).toHaveTextContent('WXYZ');
  });

  it('does not ask while closed', () => {
    const bridge = createFakeBridge(base);
    render(<JoinQrDialog bridge={bridge} open={false} onOpenChange={vi.fn()} join={join()} />);
    expect(requests(bridge)).toHaveLength(0);
  });

  it('explains a failure and lets the owner type the address by hand', async () => {
    const bridge = createFakeBridge(base);
    render(<JoinQrDialog bridge={bridge} open onOpenChange={vi.fn()} join={join()} />);
    await act(async () => {
      bridge.publishResult({ id: requests(bridge)[0].id, ok: false, error: { code: 'command_failed', message: '无法确定本机局域网地址，请手动填写', retryable: false, source: 'controller' } });
    });

    expect(screen.getByRole('alert')).toHaveTextContent('无法确定本机局域网地址');
    expect(screen.queryByRole('img', { name: '入房二维码' })).not.toBeInTheDocument();
    fireEvent.change(screen.getByLabelText('房主地址'), { target: { value: '192.168.1.20' } });
    fireEvent.click(screen.getByRole('button', { name: '重新生成' }));

    expect(requests(bridge).at(-1)).toMatchObject({ payload: { serverIp: '192.168.1.20' } });
  });
});
