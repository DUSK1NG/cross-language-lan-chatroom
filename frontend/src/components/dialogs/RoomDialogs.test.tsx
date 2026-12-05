import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { CreateRoomDialog, isValidRoomName } from './RoomDialogs';

const idleFeedback = { status: 'idle' as const, message: '' };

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
