import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { createFakeBridge } from '../../bridge/chatBridge';
import type { BridgeState, JoinCodeState } from '../../bridge/types';
import { JoinCodeCapsule } from './JoinCodeCapsule';

const base: BridgeState = {
  schemaVersion: 1,
  connection: { phase: 'connected', statusText: '已连接', retryable: false },
  identity: { displayName: 'Alice', userCode: 'A001', admin: true },
  navigation: { page: 'workspace' },
  rooms: [], directMessages: [], activeMessages: [], members: [],
  permissions: { activeRoomCanManage: false },
  savedConnection: { serverIp: '127.0.0.1', serverPort: 8888, username: 'Alice', userCode: 'A001', caFile: '' }
};
const join = (patch: Partial<JoinCodeState> = {}): JoinCodeState => ({ code: 'AB3D', secondsLeft: 272, open: true, manualApproval: false, ...patch });

function setup(patch: Partial<JoinCodeState> = {}) {
  const bridge = createFakeBridge(base);
  const onShowQr = vi.fn();
  render(<JoinCodeCapsule bridge={bridge} join={join(patch)} onShowQr={onShowQr} />);
  return { bridge, onShowQr };
}

describe('JoinCodeCapsule', () => {
  beforeEach(() => { vi.useFakeTimers(); });
  afterEach(() => { cleanup(); vi.useRealTimers(); });

  it('shows the code in tabular digits with a live countdown', () => {
    setup();
    const code = screen.getByLabelText('当前入房码');
    expect(code).toHaveTextContent('AB3D');
    expect(code).toHaveClass('tabular-nums');
    expect(screen.getByRole('timer', { name: '入房码剩余 4:32' })).toBeInTheDocument();

    act(() => { vi.advanceTimersByTime(3_000); });

    expect(screen.getByRole('timer', { name: '入房码剩余 4:29' })).toBeInTheDocument();
  });

  it('says so when the code has expired', () => {
    setup({ secondsLeft: 2 });
    act(() => { vi.advanceTimersByTime(2_000); });
    expect(screen.getByText('已过期')).toBeInTheDocument();
  });

  it('shows a closed entrance instead of a countdown', () => {
    setup({ open: false });
    expect(screen.getByText('已关闭')).toBeInTheDocument();
    expect(screen.queryByRole('timer')).not.toBeInTheDocument();
  });

  it('copies the code with one click', () => {
    const { bridge } = setup();
    fireEvent.click(screen.getByRole('button', { name: '复制入房码' }));
    expect(bridge.commands.at(-1)).toMatchObject({ type: 'message.copy', payload: { text: 'AB3D' } });
  });

  it('refreshes the code', () => {
    const { bridge } = setup();
    fireEvent.click(screen.getByRole('button', { name: '刷新入房码' }));
    expect(bridge.commands.at(-1)).toMatchObject({ type: 'admin.action', payload: { action: 'join_code_refresh' } });
  });

  it('turns the entrance off and on', () => {
    const { bridge } = setup();
    fireEvent.click(screen.getByRole('switch', { name: '允许新人加入' }));
    expect(bridge.commands.at(-1)).toMatchObject({ type: 'admin.action', payload: { action: 'join_code_open', enabled: false } });
  });

  it('opens the QR code', () => {
    const { onShowQr } = setup();
    fireEvent.click(screen.getByRole('button', { name: '显示入房二维码' }));
    expect(onShowQr).toHaveBeenCalledTimes(1);
  });

  it('sets a custom four character code in uppercase and only when it is complete', () => {
    const { bridge } = setup();
    fireEvent.click(screen.getByRole('button', { name: '自定义入房码' }));
    const dialog = screen.getByRole('dialog', { name: '入房设置' });
    const save = within(dialog).getByRole('button', { name: '保存入房码' });
    expect(save).toBeDisabled();

    for (const [index, character] of ['k', '7', 'm'].entries()) {
      fireEvent.change(within(dialog).getByRole('textbox', { name: `入房码第 ${index + 1} 位` }), { target: { value: character } });
    }
    expect(save).toBeDisabled();
    fireEvent.change(within(dialog).getByRole('textbox', { name: '入房码第 4 位' }), { target: { value: '2' } });
    expect(save).toBeEnabled();
    fireEvent.click(save);

    expect(bridge.commands.at(-1)).toMatchObject({ type: 'admin.action', payload: { action: 'join_code_set', joinCode: 'K7M2' } });
  });

  it('keeps manual approval as an optional switch in the settings', () => {
    const { bridge } = setup();
    fireEvent.click(screen.getByRole('button', { name: '自定义入房码' }));
    const dialog = screen.getByRole('dialog', { name: '入房设置' });
    const manual = within(dialog).getByRole('switch', { name: '新人需要我批准' });
    expect(manual).toHaveAttribute('aria-checked', 'false');

    fireEvent.click(manual);

    expect(bridge.commands.at(-1)).toMatchObject({ type: 'admin.action', payload: { action: 'join_manual_approval', enabled: true } });
  });
});
