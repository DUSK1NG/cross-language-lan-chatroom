import { describe, expect, it } from 'vitest';

import { qrMatrix, qrPath } from './qr';

const uri = 'lanchat://join?v=1&host=192.168.1.20&port=8888&code=AB3D&fp=0427&name=Alice';

describe('qr', () => {
  it('builds a square matrix with the three finder patterns', () => {
    const matrix = qrMatrix(uri);
    const size = matrix.length;
    expect(size).toBeGreaterThanOrEqual(21);
    expect((size - 17) % 4).toBe(0);
    expect(matrix.every((row) => row.length === size)).toBe(true);
    for (const [row, column] of [[0, 0], [0, size - 7], [size - 7, 0]]) {
      // The outer ring of a finder pattern is solid and its centre is dark.
      for (let offset = 0; offset < 7; offset += 1) {
        expect(matrix[row][column + offset]).toBe(true);
        expect(matrix[row + 6][column + offset]).toBe(true);
        expect(matrix[row + offset][column]).toBe(true);
        expect(matrix[row + offset][column + 6]).toBe(true);
      }
      expect(matrix[row + 3][column + 3]).toBe(true);
      expect(matrix[row + 1][column + 1]).toBe(false);
    }
  });

  it('is deterministic for the same text and differs for another', () => {
    expect(qrMatrix(uri)).toEqual(qrMatrix(uri));
    expect(qrMatrix(uri)).not.toEqual(qrMatrix(uri.replace('AB3D', 'WXYZ')));
  });

  it('draws one square per dark module', () => {
    const matrix = qrMatrix(uri);
    const dark = matrix.flat().filter(Boolean).length;
    expect(qrPath(matrix).split('M').length - 1).toBe(dark);
  });
});
