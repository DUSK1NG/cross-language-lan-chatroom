import assert from 'node:assert/strict';
import { mkdtempSync, mkdirSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, it } from 'node:test';

import { main, parseArgs, privateKeyEnv, sign, signerEnv, signerPath } from '../sign.mjs';

function tempDir() {
  return mkdtempSync(join(tmpdir(), 'release-signing-'));
}

describe('parseArgs', () => {
  it('accepts a well-formed lan invocation', () => {
    const options = parseArgs(['--file', 'asset.zip', '--version', '1.4.1', '--edition', 'lan']);
    assert.equal(options.version, '1.4.1');
    assert.equal(options.edition, 'lan');
    assert.ok(options.file.endsWith('asset.zip'));
  });

  it('rejects an unknown edition', () => {
    assert.throws(
      () => parseArgs(['--file', 'a.zip', '--version', '1.4.1', '--edition', 'beta']),
      /edition must be lan or online/
    );
  });

  it('rejects a malformed version', () => {
    assert.throws(
      () => parseArgs(['--file', 'a.zip', '--version', '1.4', '--edition', 'lan']),
      /version must be X.Y.Z/
    );
  });

  it('rejects a missing flag value', () => {
    assert.throws(() => parseArgs(['--file']), /needs a value/);
  });

  it('rejects an unknown flag', () => {
    assert.throws(() => parseArgs(['--nope', 'x', '--file', 'a.zip', '--version', '1.4.1', '--edition', 'lan']), /unexpected argument/);
  });
});

describe('edition keys', () => {
  it('maps each edition to its own environment variable', () => {
    assert.equal(privateKeyEnv('lan'), 'RELEASE_LAN_PRIVATE_KEY_PATH');
    assert.equal(privateKeyEnv('online'), 'RELEASE_ONLINE_PRIVATE_KEY_PATH');
    assert.notEqual(privateKeyEnv('lan'), privateKeyEnv('online'));
  });

  it('points at the pinned Tauri CLI', () => {
    assert.ok(signerPath().includes('@tauri-apps'));
    assert.ok(signerPath().endsWith('tauri.js'));
  });
});

describe('signer environment', () => {
  it('hands the CLI a path, never the key value it rejects alongside it', () => {
    const child = signerEnv(
      { TAURI_SIGNING_PRIVATE_KEY: 'untrusted comment: secret', TAURI_SIGNING_PRIVATE_KEY_PASSWORD: 'pw' },
      '/tmp/key'
    );
    assert.equal(child.TAURI_SIGNING_PRIVATE_KEY_PATH, '/tmp/key');
    assert.equal(child.TAURI_SIGNING_PRIVATE_KEY_PASSWORD, 'pw');
    // tauri errors with "the argument '--private-key' cannot be used with '--private-key-path'".
    assert.ok(!('TAURI_SIGNING_PRIVATE_KEY' in child), 'the value form must be stripped');
  });

  it('defaults the password to an empty string', () => {
    const child = signerEnv({}, '/tmp/key');
    assert.equal(child.TAURI_SIGNING_PRIVATE_KEY_PASSWORD, '');
  });
});

describe('sign', () => {
  it('refuses a missing asset', () => {
    assert.throws(
      () => sign({ file: join(tempDir(), 'absent.zip'), version: '1.4.1', edition: 'lan' }, {}),
      /asset not found/
    );
  });

  it('refuses when the edition key is not configured', () => {
    const dir = tempDir();
    const asset = join(dir, 'asset.zip');
    writeFileSync(asset, 'trusted asset');
    assert.throws(
      () => sign({ file: asset, version: '1.4.1', edition: 'lan' }, {}),
      /RELEASE_LAN_PRIVATE_KEY_PATH is not set/
    );
  });

  it('refuses a key path that does not exist', () => {
    const dir = tempDir();
    const asset = join(dir, 'asset.zip');
    writeFileSync(asset, 'trusted asset');
    assert.throws(
      () => sign({ file: asset, version: '1.4.1', edition: 'lan' }, {
        RELEASE_LAN_PRIVATE_KEY_PATH: join(dir, 'missing.pem')
      }),
      /private key not found/
    );
  });
});

describe('main', () => {
  it('reports a missing file through the CLI entry point', () => {
    const dir = tempDir();
    mkdirSync(dir, { recursive: true });
    assert.throws(() => main(['--file', join(dir, 'absent.zip'), '--version', '1.4.1', '--edition', 'lan'], {}));
  });
});
