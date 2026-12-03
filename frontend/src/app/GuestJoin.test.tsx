import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { createFakeBridge } from '../bridge/chatBridge';
import type { BridgeState, LanDiscoveredHost } from '../bridge/types';
import { RemoteConnectionPage } from './ConnectPages';

const host = (known: boolean): LanDiscoveredHost => ({
  id: 'a'.repeat(64), hostName: 'Alice PC', serverIp: '192.168.8.23', serverPort: 8888,
  fingerprintSha256: 'a'.repeat(64), certificateCode: '0427', known
});

const base: BridgeState = {
  schemaVersion: 1,
  connection: { phase: 'idle', statusText: '未连接', retryable: false },
  identity: { displayName: 'Bob', userCode: 'B001', admin: false },
  navigation: { page: 'connect' },
  rooms: [], directMessages: [], activeMessages: [], members: [],
  permissions: { activeRoomCanManage: false },
  savedConnection: { serverIp: '127.0.0.1', serverPort: 8888, username: 'Alice', userCode: 'A001', caFile: '' }
};
const withHost = (known: boolean, patch: Partial<BridgeState> = {}): BridgeState => ({
  ...base, lanDiscovery: { scanning: false, hosts: [host(known)] }, ...patch
});

function open(state: BridgeState) {
  const bridge = createFakeBridge(state);
  const view = render(<RemoteConnectionPage bridge={bridge} state={state} mode="guest" onBack={vi.fn()} />);
  fireEvent.click(screen.getByRole('button', { name: 'select-lan-host-Alice PC' }));
  return { bridge, ...view };
}
const connects = (bridge: ReturnType<typeof createFakeBridge>) => bridge.commands.filter((command) => command.type === 'session.connectDiscoveredHost');
const cell = (index: number) => screen.getByRole('textbox', { name: `入房码第 ${index} 位` });
const typeCode = (code: string) => [...code].forEach((character, index) => fireEvent.change(cell(index + 1), { target: { value: character } }));

describe('guest join page', () => {
  beforeEach(() => { vi.useFakeTimers(); });
  afterEach(() => { cleanup(); vi.useRealTimers(); });

  it('shows four code cells and the certificate check code of the chosen host', () => {
    open(withHost(false));
    expect(screen.getByRole('group', { name: '入房码' })).toBeInTheDocument();
    expect(screen.getByLabelText('房主证书核对码')).toHaveTextContent('0427');
    expect(screen.getByLabelText('房主证书核对码')).toHaveClass('tabular-nums');
  });

  it('submits as soon as the fourth character is typed on a host that is already trusted', () => {
    const { bridge } = open(withHost(true));
    typeCode('ab3');
    expect(connects(bridge)).toHaveLength(0);
    typeCode('ab3d');

    expect(connects(bridge)).toHaveLength(1);
    expect(connects(bridge)[0].payload).toMatchObject({ hostId: 'a'.repeat(64), joinCode: 'AB3D', username: 'Bob', userCode: 'B001' });
    expect(connects(bridge)[0].payload).not.toHaveProperty('fingerprintSha256');
  });

  it('submits a pasted code', () => {
    const { bridge } = open(withHost(true));
    fireEvent.paste(cell(1), { clipboardData: { getData: () => 'wx yz' } });
    expect(connects(bridge)[0].payload).toMatchObject({ joinCode: 'WXYZ' });
  });

  it('waits for the certificate code to be checked before joining a host for the first time', () => {
    const { bridge } = open(withHost(false));
    typeCode('AB3D');
    expect(connects(bridge)).toHaveLength(0);

    fireEvent.click(screen.getByRole('checkbox', { name: /证书核对码 0427/ }));

    expect(connects(bridge)).toHaveLength(1);
    expect(connects(bridge)[0].payload).toMatchObject({ joinCode: 'AB3D', fingerprintSha256: 'a'.repeat(64) });
  });

  it('can still join without a code, for a host that approves by hand', () => {
    const { bridge } = open(withHost(true));
    fireEvent.click(screen.getByRole('button', { name: 'one-click-join' }));
    expect(connects(bridge)[0].payload).not.toHaveProperty('joinCode');
  });

  it('shows the tries left after a wrong code, clears the cells and shakes', () => {
    const { bridge, rerender } = open(withHost(true));
    typeCode('AB3D');
    const failed = withHost(true, { connection: {
      phase: 'error', statusText: '连接中断', retryable: true,
      lastError: { code: 'connection_failed', message: '服务器拒绝登录: Wrong join code（还可尝试 3 次）', retryable: true, source: 'controller', joinFailure: { attemptsLeft: 3, lockSeconds: 0 } }
    } });
    rerender(<RemoteConnectionPage bridge={bridge} state={failed} mode="guest" onBack={vi.fn()} />);

    expect(screen.getByRole('status')).toHaveTextContent('入房码不对，还可以再试 3 次');
    expect(cell(1)).toHaveValue('');
    expect(screen.getByRole('group', { name: '入房码' })).toHaveAttribute('data-shake', 'true');
  });

  it('locks the cells for the lock time the host reports, then frees them', () => {
    const { bridge, rerender } = open(withHost(true));
    typeCode('AB3D');
    const locked = withHost(true, { connection: {
      phase: 'error', statusText: '连接中断', retryable: true,
      lastError: { code: 'connection_failed', message: '服务器拒绝登录: Too many wrong join codes', retryable: true, source: 'controller', joinFailure: { attemptsLeft: 0, lockSeconds: 60 } }
    } });
    rerender(<RemoteConnectionPage bridge={bridge} state={locked} mode="guest" onBack={vi.fn()} />);

    expect(screen.getByRole('status')).toHaveTextContent('错误次数过多，60 秒后可重试');
    expect(cell(1)).toBeDisabled();

    act(() => { vi.advanceTimersByTime(60_000); });

    expect(cell(1)).toBeEnabled();
    expect(screen.queryByText(/秒后可重试/)).not.toBeInTheDocument();
  });

  it('blocks a changed certificate with a red warning and lets the guest remove the old record', async () => {
    const { bridge } = open(withHost(true));
    typeCode('AB3D');
    const request = connects(bridge)[0];
    await act(async () => {
      bridge.publishResult({ id: request.id, ok: false, error: {
        code: 'certificate_changed', message: '房主「Alice PC」的证书与首次记住的不一致，已拦截连接。', retryable: false, source: 'controller'
      } });
    });

    const warning = screen.getByRole('alert');
    expect(warning).toHaveTextContent('证书与首次记住的不一致');
    fireEvent.click(within(warning).getByRole('button', { name: '移除旧记录' }));
    expect(bridge.commands.at(-1)).toMatchObject({ type: 'session.forgetHostPin', payload: { hostId: 'a'.repeat(64) } });
  });

  it('reports any other connection failure instead of dropping it', async () => {
    const { bridge } = open(withHost(true));
    typeCode('AB3D');
    await act(async () => {
      bridge.publishResult({ id: connects(bridge)[0].id, ok: false, error: { code: 'command_failed', message: '房主已离开，请重新搜索', retryable: false, source: 'controller' } });
    });
    expect(screen.getByRole('alert')).toHaveTextContent('房主已离开，请重新搜索');
  });
});
