import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { useState } from 'react';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { JoinCodeInput } from './JoinCodeInput';

function Harness({ onComplete, disabled = false, shakeToken = 0 }: { onComplete: (code: string) => void; disabled?: boolean; shakeToken?: number }) {
  const [value, setValue] = useState('');
  return <JoinCodeInput value={value} onChange={setValue} onComplete={onComplete} disabled={disabled} shakeToken={shakeToken} />;
}

const cell = (index: number) => screen.getByRole('textbox', { name: `入房码第 ${index} 位` });

describe('JoinCodeInput', () => {
  afterEach(cleanup);

  it('shows four large tabular cells', () => {
    render(<Harness onComplete={vi.fn()} />);
    for (const index of [1, 2, 3, 4]) {
      expect(cell(index)).toHaveClass('tabular-nums');
      expect(cell(index)).toHaveAttribute('maxlength', '1');
    }
  });

  it('uppercases typed characters, moves on, and submits once the fourth is in', () => {
    const onComplete = vi.fn();
    render(<Harness onComplete={onComplete} />);

    fireEvent.change(cell(1), { target: { value: 'a' } });
    expect(cell(1)).toHaveValue('A');
    expect(cell(2)).toHaveFocus();
    fireEvent.change(cell(2), { target: { value: 'b' } });
    fireEvent.change(cell(3), { target: { value: '3' } });
    expect(onComplete).not.toHaveBeenCalled();
    fireEvent.change(cell(4), { target: { value: 'd' } });

    expect(onComplete).toHaveBeenCalledTimes(1);
    expect(onComplete).toHaveBeenCalledWith('AB3D');
  });

  it('takes a pasted code, ignoring case, spaces and dashes', () => {
    const onComplete = vi.fn();
    render(<Harness onComplete={onComplete} />);

    fireEvent.paste(cell(3), { clipboardData: { getData: () => ' ab-3d ' } });

    expect([1, 2, 3, 4].map((index) => (cell(index) as HTMLInputElement).value)).toEqual(['A', 'B', '3', 'D']);
    expect(onComplete).toHaveBeenCalledWith('AB3D');
  });

  it('backspace on an empty cell clears and returns to the previous one', () => {
    render(<Harness onComplete={vi.fn()} />);
    fireEvent.change(cell(1), { target: { value: 'a' } });
    fireEvent.change(cell(2), { target: { value: 'b' } });

    fireEvent.keyDown(cell(3), { key: 'Backspace' });

    expect(cell(2)).toHaveFocus();
    expect(cell(2)).toHaveValue('');
    expect(cell(1)).toHaveValue('A');
  });

  it('ignores characters that are not letters or digits', () => {
    render(<Harness onComplete={vi.fn()} />);
    fireEvent.change(cell(1), { target: { value: '-' } });
    expect(cell(1)).toHaveValue('');
  });

  it('disables every cell while a connection is in progress', () => {
    render(<Harness onComplete={vi.fn()} disabled />);
    for (const index of [1, 2, 3, 4]) expect(cell(index)).toBeDisabled();
  });

  it('shakes and refocuses the first cell each time the shake token changes', () => {
    const { rerender } = render(<JoinCodeInput value="" onChange={vi.fn()} onComplete={vi.fn()} shakeToken={0} />);
    const group = screen.getByRole('group', { name: '入房码' });
    expect(group).not.toHaveAttribute('data-shake');

    rerender(<JoinCodeInput value="" onChange={vi.fn()} onComplete={vi.fn()} shakeToken={1} />);
    expect(group).toHaveAttribute('data-shake', 'true');
    expect(cell(1)).toHaveFocus();
  });
});
