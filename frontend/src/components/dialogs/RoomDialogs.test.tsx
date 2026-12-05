import { cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { CreateRoomDialog, isValidRoomName, RoomManageDialog, StartPrivateDialog } from './RoomDialogs';

const idleFeedback = { status: 'idle' as const, message: '' };
const sampleMembers = [
  { displayName: 'Alice', userCode: 'A001', online: true, admin: true },
  { displayName: 'Bob', userCode: 'B002', online: true, admin: false },
  { displayName: '陈晨', userCode: 'C003', online: false, admin: false }
];

describe('RoomDialogs room name validation', () => {
  afterEach(cleanup);

  it('accepts Chinese, Unicode, alphanumeric, underscore and hyphen room names', () => {
    for (const valid of ['产品讨论', '设计-1组', 'release_team', '茶水间2026', 'Café_1']) {
      expect(isValidRoomName(valid), valid).toBe(true);
    }
  });

  it('rejects blank, whitespace, control, path-separator or overly long room names', () => {
    for (const invalid of ['', '   ', '产品 讨论', 'a/b', 'a\\b', 'a:b', 'a*b', 'a?b', 'a"b', 'a<b>c', 'a|b', 'a\nb', '中'.repeat(33)]) {
      expect(isValidRoomName(invalid), JSON.stringify(invalid)).toBe(false);
    }
  });

  it('lets a user create a Chinese room and describes the format hint', () => {
    const onSubmit = vi.fn();
    render(<CreateRoomDialog open onOpenChange={vi.fn()} pending={false} feedback={idleFeedback} onSubmit={onSubmit} />);

    const input = screen.getByLabelText('频道名称');
    expect(input).toHaveAttribute('aria-describedby');
    const hintId = input.getAttribute('aria-describedby')!;
    expect(document.getElementById(hintId)?.textContent).toContain('中文');

    fireEvent.change(input, { target: { value: '产品讨论' } });
    const submit = screen.getByRole('button', { name: '确认新建频道' });
    expect(submit).toBeEnabled();
    fireEvent.click(submit);

    expect(onSubmit).toHaveBeenCalledWith('产品讨论', false, '', expect.any(Function));
  });

  it('blocks invalid room names with spaces or slashes', () => {
    const onSubmit = vi.fn();
    render(<CreateRoomDialog open onOpenChange={vi.fn()} pending={false} feedback={idleFeedback} onSubmit={onSubmit} />);

    const input = screen.getByLabelText('频道名称');
    fireEvent.change(input, { target: { value: '非法/频道' } });
    const submit = screen.getByRole('button', { name: '确认新建频道' });
    expect(submit).toBeDisabled();
    fireEvent.click(submit);

    expect(onSubmit).not.toHaveBeenCalled();
  });
});

describe('RoomManageDialog 3-tab layout and member picker', () => {
  afterEach(cleanup);

  it('splits channel management into three independent-feedback tabs and lets users pick a member by search', () => {
    const onAction = vi.fn();
    render(
      <RoomManageDialog
        open
        onOpenChange={vi.fn()}
        room="产品讨论"
        pending={false}
        feedback={idleFeedback}
        tabFeedbacks={{
          members: { status: 'success', message: '成员已邀请' },
          password: { status: 'error', message: '密码更新失败' },
          danger: { status: 'idle', message: '' }
        }}
        members={sampleMembers}
        localUserCode="A001"
        canDelete
        canEditRoles
        canSetPassword
        onAction={onAction}
      />
    );

    const dialog = screen.getByRole('dialog', { name: '频道管理' });
    expect(within(dialog).getByRole('tab', { name: '成员' })).toHaveAttribute('aria-selected', 'true');
    expect(within(dialog).getByText('成员已邀请')).toBeInTheDocument();
    expect(within(dialog).queryByText('密码更新失败')).not.toBeInTheDocument();

    // Search and click a member instead of typing B002 by hand
    fireEvent.change(within(dialog).getByLabelText('搜索成员'), { target: { value: '陈晨' } });
    fireEvent.click(within(dialog).getByRole('button', { name: /陈晨/ }));
    expect(within(dialog).getByRole('textbox', { name: '成员代码' })).toHaveValue('C003');
    fireEvent.click(within(dialog).getByRole('button', { name: '邀请成员' }));
    expect(onAction).toHaveBeenCalledWith('invite', 'C003', expect.any(Function));

    // Switch to Password tab: shows only password feedback
    fireEvent.mouseDown(within(dialog).getByRole('tab', { name: '密码' }));
    expect(within(dialog).getByText('密码更新失败')).toBeInTheDocument();
    expect(within(dialog).queryByText('成员已邀请')).not.toBeInTheDocument();

    // Switch to Danger tab: delete sits in a dedicated danger zone
    fireEvent.mouseDown(within(dialog).getByRole('tab', { name: '危险操作' }));
    expect(within(dialog).getByRole('button', { name: '删除频道' })).toBeInTheDocument();
    expect(within(dialog).queryByText('密码更新失败')).not.toBeInTheDocument();
  });

  it('lets StartPrivateDialog pick a member from the searchable list', () => {
    const onSubmit = vi.fn();
    render(
      <StartPrivateDialog
        pending={false}
        feedback={idleFeedback}
        members={sampleMembers}
        localUserCode="A001"
        onClose={vi.fn()}
        onSubmit={onSubmit}
      />
    );

    fireEvent.change(screen.getByLabelText('搜索成员'), { target: { value: 'Bob' } });
    fireEvent.click(screen.getByRole('button', { name: /Bob/ }));
    fireEvent.click(screen.getByRole('button', { name: '打开会话' }));
    expect(onSubmit).toHaveBeenCalledWith('B002');
  });
});
