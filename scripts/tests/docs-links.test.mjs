import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { describe, it } from 'node:test';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
// Archived documents keep the paths of their time on purpose, so only current documents are checked.
const ARCHIVE = 'docs/archive/';

/** Relative link targets in a Markdown text, without anchors. Web and mail links are skipped. */
function relativeLinks(text) {
  const targets = [];
  for (const match of text.matchAll(/\[[^\]]*\]\(([^)\s]+)\)/g)) {
    const target = match[1];
    if (/^(https?:|mailto:|#)/i.test(target)) continue;
    const file = target.split('#')[0];
    if (file) targets.push(file);
  }
  return targets;
}

function deadLinks(rootDirectory, files) {
  const dead = [];
  for (const file of files) {
    const text = fs.readFileSync(path.join(rootDirectory, file), 'utf8');
    for (const target of relativeLinks(text)) {
      const resolved = path.resolve(rootDirectory, path.dirname(file), decodeURIComponent(target));
      if (!fs.existsSync(resolved)) dead.push(`${file} -> ${target}`);
    }
  }
  return dead;
}

describe('documentation links', () => {
  it('reports a link whose file is missing and keeps the links that resolve', () => {
    const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'lanchat-docs-links-'));
    try {
      fs.writeFileSync(path.join(directory, 'page.md'),
        '[ok](present.md) [in a folder](dir/present.md) [missing](absent.md) [web](https://example.com/x.md) [mail](mailto:a@b.c) [anchor](#top)\n');
      fs.mkdirSync(path.join(directory, 'dir'));
      fs.writeFileSync(path.join(directory, 'present.md'), '# present\n');
      fs.writeFileSync(path.join(directory, 'dir', 'present.md'), '# present\n');
      assert.deepEqual(deadLinks(directory, ['page.md']), ['page.md -> absent.md']);
    } finally {
      fs.rmSync(directory, { recursive: true, force: true });
    }
  });

  it('every relative link in a current document points to a file that exists', () => {
    const files = execFileSync('git', ['ls-files', '*.md'], { cwd: root, encoding: 'utf8' })
      .split('\n')
      .filter((file) => file && !file.startsWith(ARCHIVE));
    assert.ok(files.length > 0, 'the tracked document list must not be empty');
    assert.deepEqual(deadLinks(root, files), []);
  });
});
