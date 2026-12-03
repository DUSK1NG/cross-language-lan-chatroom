import qrcode from 'qrcode-generator';

/** Dark (true) and light (false) modules of the smallest QR code that holds `text` at level M. */
export function qrMatrix(text: string): boolean[][] {
  const code = qrcode(0, 'M');
  code.addData(text, 'Byte');
  code.make();
  const size = code.getModuleCount();
  return Array.from({ length: size }, (_, row) => Array.from({ length: size }, (_, column) => code.isDark(row, column)));
}

/** One unit square per dark module as an SVG path; scale it with the SVG viewBox. */
export function qrPath(matrix: boolean[][]): string {
  const squares: string[] = [];
  matrix.forEach((row, y) => row.forEach((dark, x) => { if (dark) squares.push(`M${x} ${y}h1v1h-1z`); }));
  return squares.join('');
}
