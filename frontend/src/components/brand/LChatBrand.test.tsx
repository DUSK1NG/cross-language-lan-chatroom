import { render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';

import { LChatMark, LChatWordmark } from './LChatBrand';

describe('LChatBrand', () => {
  it('renders a layered pure-vector LChatMark with zero <text> nodes', () => {
    render(<LChatMark label="LChat 标识" />);
    const img = screen.getByRole('img', { name: 'LChat 标识' });
    expect(img.querySelector('text')).toBeNull();
    expect(img.querySelector('#layer-badge')).not.toBeNull();
    expect(img.querySelector('#layer-glyph-L')).not.toBeNull();
    expect(img.querySelector('#layer-chat-spark')).not.toBeNull();
    expect(img.querySelectorAll('path').length).toBeGreaterThanOrEqual(4);
  });

  it('renders a layered pure-vector LChatWordmark with separate L badge and C/h/a/t glyph groups', () => {
    render(<LChatWordmark label="LChat 字标" />);
    const img = screen.getByRole('img', { name: 'LChat 字标' });
    expect(img.querySelector('text')).toBeNull();
    for (const id of ['layer-badge', 'badge-backplate', 'glyph-L', 'layer-chat-spark', 'layer-wordmark-chat', 'glyph-C', 'glyph-h', 'glyph-a', 'glyph-t']) {
      expect(img.querySelector(`#${id}`), `missing layer #${id}`).not.toBeNull();
    }
  });
});
