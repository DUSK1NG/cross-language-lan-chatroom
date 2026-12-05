import { cleanup, fireEvent, render } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { useInputMotion } from './inputMotion';

function Harness({ animateText, animateCaret }: { animateText: boolean; animateCaret: boolean }) {
  useInputMotion(animateText, animateCaret);
  return <textarea aria-label="message-input" defaultValue="" />;
}

describe('useInputMotion', () => {
  afterEach(() => {
    cleanup();
    delete document.documentElement.dataset.effects;
    vi.restoreAllMocks();
  });

  it('mounts the caret overlay on a focused textarea and follows caret position even when OS reduced motion is active if enabled in-app', () => {
    const originalMatchMedia = window.matchMedia.bind(window);
    vi.spyOn(window, 'matchMedia').mockImplementation((query) => ({
      ...originalMatchMedia(query),
      matches: query === '(prefers-reduced-motion: reduce)'
    }));
    document.documentElement.dataset.effects = 'on';

    const originalCreateRange = document.createRange.bind(document);
    let caretLeft = 10;
    vi.spyOn(document, 'createRange').mockImplementation(() => {
      const range = originalCreateRange();
      range.getBoundingClientRect = () => new DOMRect(caretLeft, 4, 0, 18);
      range.getClientRects = () => [new DOMRect(caretLeft, 4, 8, 18)] as unknown as DOMRectList;
      return range;
    });

    const originalRaf = window.requestAnimationFrame;
    vi.spyOn(window, 'requestAnimationFrame').mockImplementation((cb) => {
      cb(16);
      return 1;
    });
    if (!HTMLElement.prototype.animate) {
      HTMLElement.prototype.animate = vi.fn(() => ({ cancel: vi.fn(), onfinish: null })) as unknown as typeof HTMLElement.prototype.animate;
    } else {
      vi.spyOn(HTMLElement.prototype, 'animate').mockImplementation(() => ({ cancel: vi.fn(), onfinish: null }) as unknown as Animation);
    }

    const { getByLabelText, unmount } = render(<Harness animateText={true} animateCaret={true} />);
    const textarea = getByLabelText('message-input') as HTMLTextAreaElement;
    Object.defineProperties(textarea, {
      clientWidth: { configurable: true, value: 300 },
      clientHeight: { configurable: true, value: 48 },
      clientLeft: { configurable: true, value: 0 },
      clientTop: { configurable: true, value: 0 }
    });
    textarea.getBoundingClientRect = () => new DOMRect(20, 40, 300, 48);

    textarea.focus();
    fireEvent.focusIn(textarea);

    const overlay = document.querySelector<HTMLElement>('.input-motion-overlay');
    expect(overlay).not.toBeNull();
    expect(overlay?.dataset.caret).toBe('true');
    const caret = overlay?.querySelector<HTMLElement>('.input-motion-caret');
    expect(caret?.style.transform).toBe('translate(10px, 4px)');

    // Move caret and fire input + selectionchange
    caretLeft = 42;
    textarea.value = 'hello';
    textarea.selectionStart = 5;
    textarea.selectionEnd = 5;
    fireEvent.input(textarea);
    expect(caret?.style.transform).toBe('translate(42px, 4px)');

    unmount();
    expect(document.querySelector('.input-motion-overlay')).toBeNull();
    window.requestAnimationFrame = originalRaf;
  });

  it('does not mount the overlay when both animateText and animateCaret are disabled', () => {
    const { getByLabelText } = render(<Harness animateText={false} animateCaret={false} />);
    const textarea = getByLabelText('message-input') as HTMLTextAreaElement;
    Object.defineProperty(textarea, 'clientWidth', { configurable: true, value: 300 });
    textarea.focus();
    fireEvent.focusIn(textarea);
    expect(document.querySelector('.input-motion-overlay')).toBeNull();
  });
});
