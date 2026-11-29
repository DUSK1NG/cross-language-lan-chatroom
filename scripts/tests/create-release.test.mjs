// Checks that re-running a release is safe: reuse an identical draft, refuse a divergent one,
// and never touch a public release.
import assert from 'node:assert/strict';
import { mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, it } from 'node:test';

import { assetFingerprint, createRelease, parseArgs, viewRelease } from '../create-release.mjs';

function releaseDir() {
  const directory = mkdtempSync(join(tmpdir(), 'create-release-'));
  writeFileSync(join(directory, 'LANChat-Setup-x64.exe'), 'installer bytes');
  writeFileSync(join(directory, 'LANChat-Desktop-Windows-x64.zip'), 'zip bytes');
  return directory;
}

function notesFile() {
  const directory = mkdtempSync(join(tmpdir(), 'create-release-notes-'));
  const file = join(directory, 'v1.4.1.md');
  writeFileSync(file, 'release notes');
  return file;
}

/** A fake `gh` that records calls and replays a canned release view. */
function fakeGh(view) {
  const calls = [];
  const run = (args) => {
    calls.push(args);
    if (args[0] === 'release' && args[1] === 'view') {
      if (view === null) {
        const error = new Error('release not found');
        error.stderr = 'release not found';
        throw error;
      }
      return JSON.stringify(view);
    }
    if (args[0] === 'release' && args[1] === 'create') return 'https://example.test/draft\n';
    throw new Error(`unexpected gh ${args.join(' ')}`);
  };
  return { run, calls };
}

describe('parseArgs', () => {
  it('accepts a stable tag', () => {
    const options = parseArgs(['--tag', 'v1.4.1', '--release-dir', '.', '--notes', 'n.md']);
    assert.equal(options.tag, 'v1.4.1');
  });

  it('accepts an rc tag', () => {
    assert.doesNotThrow(() =>
      parseArgs(['--tag', 'v1.4.1-rc.2', '--release-dir', '.', '--notes', 'n.md'])
    );
  });

  it('rejects a malformed tag', () => {
    assert.throws(() => parseArgs(['--tag', '1.4.1', '--release-dir', '.', '--notes', 'n.md']), /vX\.Y\.Z/);
    assert.throws(() => parseArgs(['--tag', 'v1.4.1-rc.0', '--release-dir', '.', '--notes', 'n.md']), /vX\.Y\.Z/);
  });
});

describe('assetFingerprint', () => {
  it('is stable across identical directories and changes with content', () => {
    const left = releaseDir();
    const right = releaseDir();
    assert.equal(assetFingerprint(left), assetFingerprint(right));
    writeFileSync(join(right, 'LANChat-Setup-x64.exe'), 'different');
    assert.notEqual(assetFingerprint(left), assetFingerprint(right));
  });
});

describe('viewRelease', () => {
  it('returns null when the tag has no release', () => {
    const { run } = fakeGh(null);
    assert.equal(viewRelease({ tag: 'v1.4.1' }, run), null);
  });

  it('rethrows unexpected failures', () => {
    const run = () => {
      const error = new Error('boom');
      error.stderr = 'authentication failed';
      throw error;
    };
    assert.throws(() => viewRelease({ tag: 'v1.4.1' }, run), /authentication failed/);
  });
});

describe('createRelease', () => {
  it('creates a draft when none exists', () => {
    const { run, calls } = fakeGh(null);
    const directory = releaseDir();
    const result = createRelease(
      { tag: 'v1.4.1', releaseDir: directory, notes: notesFile() },
      run
    );
    assert.equal(result.created, true);
    const create = calls.find((args) => args[1] === 'create');
    assert.ok(create.includes('--draft'));
    assert.ok(create.includes('--verify-tag'));
  });

  it('reuses a draft whose assets match', () => {
    const directory = releaseDir();
    const { run } = fakeGh({
      isDraft: true,
      url: 'https://example.test/draft',
      body: 'notes',
      assets: [
        { name: 'LANChat-Setup-x64.exe', size: 15, digest: '' },
        { name: 'LANChat-Desktop-Windows-x64.zip', size: 9, digest: '' }
      ]
    });
    const result = createRelease(
      { tag: 'v1.4.1', releaseDir: directory, notes: notesFile() },
      run
    );
    assert.equal(result.created, false);
  });

  it('refuses a divergent draft instead of overwriting it', () => {
    const directory = releaseDir();
    const { run } = fakeGh({
      isDraft: true,
      url: 'https://example.test/draft',
      body: 'notes',
      assets: [{ name: 'LANChat-Setup-x64.exe', size: 999, digest: '' }]
    });
    assert.throws(
      () => createRelease({ tag: 'v1.4.1', releaseDir: directory, notes: notesFile() }, run),
      /资产与本次构建不一致/
    );
  });

  it('refuses a public release', () => {
    const { run } = fakeGh({
      isDraft: false,
      url: 'https://example.test/v1.4.1',
      body: 'notes',
      assets: []
    });
    assert.throws(
      () => createRelease({ tag: 'v1.4.1', releaseDir: releaseDir(), notes: notesFile() }, run),
      /已公开/
    );
  });

  it('refuses a missing release directory', () => {
    assert.throws(
      () =>
        createRelease(
          { tag: 'v1.4.1', releaseDir: join(tmpdir(), 'does-not-exist-xyz'), notes: notesFile() },
          fakeGh(null).run
        ),
      /发布目录不存在/
    );
  });
});
