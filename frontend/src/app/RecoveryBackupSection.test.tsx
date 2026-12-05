import { cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';

afterEach(cleanup);

import type { BridgeCommand, BridgeState, ChatBridgeClient, CommandResult } from '../bridge/types';
import { SettingsPage } from './SettingsPage';

function makeState(edition: 'online' | 'lan' = 'online'): BridgeState {
  return {
    schemaVersion: 1,
    edition,
    e2eeGroupText: true,
    recoveryBackup: edition === 'online',
    connection: { phase: 'connected', statusText: '已连接', retryable: false },
    identity: { displayName: 'Alice', userCode: 'A001', admin: false },
    navigation: { page: 'settings' },
    rooms: [],
    directMessages: [],
    activeMessages: [],
    members: [],
    permissions: { activeRoomCanManage: false },
    savedConnection: { serverIp: '127.0.0.1', serverPort: 8888, username: 'Alice', userCode: 'A001', caFile: '' }
  };
}

function makeBridge() {
  const dispatched: BridgeCommand[] = [];
  const resultListeners = new Set<(result: CommandResult) => void>();
  const bridge: ChatBridgeClient = {
    currentStateJson: () => JSON.stringify(makeState()),
    dispatch(command) {
      dispatched.push(command);
    },
    subscribe: () => () => {},
    subscribeCommandResult(listener) {
      resultListeners.add(listener);
      return () => resultListeners.delete(listener);
    },
    subscribeAttachmentEvents: () => () => {},
    subscribeBridgeError: () => () => {},
    subscribePresence: () => () => {}
  };
  const emitResult = (result: CommandResult) => {
    for (const listener of resultListeners) listener(result);
  };
  return { bridge, dispatched, emitResult };
}

describe('SettingsPage Privacy — 聊天记录恢复码与钥匙重置', () => {
  it('generates and copies 聊天记录恢复码 with accessible live status outside button and validates input after interaction', async () => {
    const user = userEvent.setup();
    const { bridge, dispatched, emitResult } = makeBridge();
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true });

    render(<SettingsPage bridge={bridge} state={makeState('online')} onBack={() => {}} />);

    await user.click(screen.getByRole('button', { name: '隐私与安全' }));
    expect(screen.getByRole('heading', { name: '聊天记录恢复码' })).toBeInTheDocument();

    // Initially aria-invalid is explicitly "false" and error text is not linked in aria-describedby.
    const input = screen.getByLabelText('聊天记录恢复码');
    expect(input).toHaveAttribute('aria-invalid', 'false');
    expect(input.getAttribute('aria-describedby') ?? '').not.toContain('recovery-code-error');

    // Entering a short recovery code and blurring flags aria-invalid="true" and links the error message.
    await user.type(input, 'short');
    await user.tab();
    expect(input).toHaveAttribute('aria-invalid', 'true');
    expect(input.getAttribute('aria-describedby')).toContain('recovery-code-error');
    expect(screen.getByText(/至少需要 12 个字符/)).toBeInTheDocument();

    // Generate recovery code via bridge command.
    await user.click(screen.getByRole('button', { name: '生成聊天记录恢复码' }));
    const genCmd = dispatched.find((cmd) => cmd.type === 'recovery.backup.generateCode');
    expect(genCmd).toBeDefined();
    emitResult({ id: genCmd!.id, ok: true, recoveryCode: 'ABCD-EFGH-JKLM-NPQR-STVW-1234' });

    await waitFor(() => expect(input).toHaveValue('ABCD-EFGH-JKLM-NPQR-STVW-1234'));
    expect(input).toHaveAttribute('aria-invalid', 'false');

    // Copy button remains enabled during feedback and announces via role="status" outside the button.
    const copyBtn = screen.getByRole('button', { name: '复制聊天记录恢复码' });
    await user.click(copyBtn);
    expect(writeText).toHaveBeenCalledWith('ABCD-EFGH-JKLM-NPQR-STVW-1234');
    expect(copyBtn).not.toBeDisabled();
    await waitFor(() => {
      const copyStatus = screen.getAllByRole('status').find((el) => el.textContent?.includes('已复制'));
      expect(copyStatus).toBeDefined();
      expect(copyBtn.contains(copyStatus!)).toBe(false);
    });

    // Backup & restore commands dispatch with the recovery code.
    await user.click(screen.getByRole('button', { name: '加密并备份到云端' }));
    const createCmd = dispatched.find((cmd) => cmd.type === 'recovery.backup.create');
    expect(createCmd?.payload).toMatchObject({ recoveryCode: 'ABCD-EFGH-JKLM-NPQR-STVW-1234' });
    emitResult({ id: createCmd!.id, ok: true, recoveryBackup: { revision: 1, byteSize: 512 } });
    await waitFor(() => expect(screen.getByText(/已加密备份到云端/)).toBeInTheDocument());

    await user.click(screen.getByRole('button', { name: '从云端恢复聊天记录' }));
    const restoreCmd = dispatched.find((cmd) => cmd.type === 'recovery.backup.restore');
    expect(restoreCmd?.payload).toMatchObject({ recoveryCode: 'ABCD-EFGH-JKLM-NPQR-STVW-1234' });
    emitResult({ id: restoreCmd!.id, ok: true, recoveryBackup: { restoredMessages: 12, restoredGroups: 2, revision: 1 } });
    await waitFor(() => expect(screen.getByText(/已恢复 12 条消息/)).toBeInTheDocument());
  });

  it('provides a two-step confirmation escape hatch to reset local MLS keys and rejoin', async () => {
    const user = userEvent.setup();
    const { bridge, dispatched, emitResult } = makeBridge();

    render(<SettingsPage bridge={bridge} state={makeState('lan')} onBack={() => {}} />);

    await user.click(screen.getByRole('button', { name: '隐私与安全' }));
    // LAN mode does not show cloud recovery backup, only the local key reset escape hatch.
    expect(screen.queryByRole('heading', { name: '聊天记录恢复码' })).not.toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: '重置本地加密钥匙' }));
    expect(dispatched.some((cmd) => cmd.type === 'e2ee.resetKeys')).toBe(false);

    await user.click(screen.getByRole('button', { name: '确认重置并重新入组' }));
    const resetCmd = dispatched.find((cmd) => cmd.type === 'e2ee.resetKeys');
    expect(resetCmd).toBeDefined();
    emitResult({ id: resetCmd!.id, ok: true });
    await waitFor(() => expect(screen.getByText(/本地加密钥匙已重置/)).toBeInTheDocument());
  });
});
