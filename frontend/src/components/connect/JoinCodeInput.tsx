import { useEffect, useRef, useState, type ClipboardEvent, type KeyboardEvent } from 'react';

import { cn } from '../../lib/cn';
import { joinCodeLength, normalizeJoinCode } from '../../lib/joinCode';

type JoinCodeInputProps = {
  value: string;
  onChange: (value: string) => void;
  /** Called once the fourth character is in; the page submits the connection from here. */
  onComplete?: (code: string) => void;
  disabled?: boolean;
  /** Increase to shake the cells and return focus to the first one (a wrong code). */
  shakeToken?: number;
};

const cells = Array.from({ length: joinCodeLength }, (_, index) => index);

/** Four large cells for the owner's join code: paste a whole code, type it, or backspace through it. */
export function JoinCodeInput({ value, onChange, onComplete, disabled = false, shakeToken = 0 }: JoinCodeInputProps) {
  const refs = useRef<(HTMLInputElement | null)[]>([]);
  const [shaking, setShaking] = useState(false);
  const code = normalizeJoinCode(value);
  const characters = cells.map((index) => code[index] ?? '');

  useEffect(() => {
    if (shakeToken === 0) return;
    setShaking(true);
    refs.current[0]?.focus();
  }, [shakeToken]);

  const commit = (next: string, focus: number) => {
    onChange(next);
    refs.current[Math.min(focus, joinCodeLength - 1)]?.focus();
    if (next.length === joinCodeLength) onComplete?.(next);
  };

  const type = (index: number, raw: string) => {
    const typed = normalizeJoinCode(raw);
    const next = normalizeJoinCode(characters.slice(0, index).join('') + typed + characters.slice(index + 1).join(''));
    if (!typed) return;
    commit(next, index + typed.length);
  };

  const paste = (event: ClipboardEvent<HTMLInputElement>) => {
    event.preventDefault();
    const pasted = normalizeJoinCode(event.clipboardData.getData('text'));
    if (pasted) commit(pasted, pasted.length);
  };

  const keyDown = (index: number, event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === 'Backspace' && !characters[index] && index > 0) {
      event.preventDefault();
      onChange(characters.slice(0, index - 1).join(''));
      refs.current[index - 1]?.focus();
    } else if (event.key === 'ArrowLeft' && index > 0) {
      refs.current[index - 1]?.focus();
    } else if (event.key === 'ArrowRight' && index < joinCodeLength - 1) {
      refs.current[index + 1]?.focus();
    }
  };

  return (
    <div role="group" aria-label="入房码" data-shake={shaking || undefined} onAnimationEnd={() => setShaking(false)}
      className="join-code-input flex justify-center gap-2">
      {cells.map((index) => (
        <input key={index} ref={(element) => { refs.current[index] = element; }} type="text" inputMode="text"
          aria-label={`入房码第 ${index + 1} 位`} maxLength={1} autoComplete="off" autoCapitalize="characters" spellCheck={false}
          disabled={disabled} value={characters[index]}
          onChange={(event) => type(index, event.target.value)} onPaste={paste} onKeyDown={(event) => keyDown(index, event)}
          onFocus={(event) => event.currentTarget.select()}
          className={cn('tabular-nums h-14 w-12 rounded-[10px] border-[0.5px] border-divider bg-input text-center text-[28px] font-semibold uppercase text-ink outline-none',
            'transition-colors transition-ui focus:border-accent disabled:opacity-50')} />
      ))}
    </div>
  );
}
