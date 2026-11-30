// End-to-end checks for the release asset verifier.
//
// Every case builds a real release directory: real bytes, real minisign signatures produced by the
// pinned Tauri CLI, and the real Rust verifier binary. Nothing is stubbed, because the whole point
// of this script is to catch a mismatch between what was signed and what ships.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { mkdtempSync, readFileSync, writeFileSync, copyFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { describe, it } from 'node:test';
import { fileURLToPath } from 'node:url';

import { buildSums, parseSums, pickManifestName, verifyReleaseAssets } from '../verify-release-assets.mjs';
import { checksumNames, createSums } from '../write-checksums.mjs';

const root = join(dirname(fileURLToPath(import.meta.url)), '..', '..');
const tauriCli = join(root, 'tools', 'release-signing', 'node_modules', '@tauri-apps', 'cli', 'tauri.js');
const verifier = join(root, 'target', 'debug', process.platform === 'win32'
  ? 'lan-chat-release-verify.exe'
  : 'lan-chat-release-verify');
const version = '1.4.1';

function tempLabel() {
  return 'release-assets-';
}

/** Generates a keypair and returns { privateKey, publicKeyFile }. */
function keypair(directory, label) {
  const key = join(directory, `${label}.pem`);
  execFileSync(process.execPath, [tauriCli, 'signer', 'generate', '-w', key, '--ci', '-p', 'test-password'], {
    stdio: ['ignore', 'pipe', 'pipe']
  });
  return { privateKey: key, publicKeyFile: `${key}.pub` };
}

function sign(directory, file, privateKey) {
  execFileSync(
    process.execPath,
    [tauriCli, 'signer', 'sign', join(directory, file), '--app-version', version],
    {
      env: {
        ...process.env,
        TAURI_SIGNING_PRIVATE_KEY_PATH: privateKey,
        TAURI_SIGNING_PRIVATE_KEY_PASSWORD: 'test-password'
      },
      stdio: ['ignore', 'pipe', 'pipe']
    }
  );
}

/** Builds a directory that a correct verifier must accept. */
function makeReleaseFixture({ skipZipSignature = false } = {}) {
  const directory = mkdtempSync(join(tmpdir(), tempLabel()));
  const keys = keypair(directory, 'lan');
  const installer = 'LANChat-Setup-x64.exe';
  const zip = 'LANChat-Desktop-Windows-x64.zip';
  writeFileSync(join(directory, installer), 'installer bytes');
  writeFileSync(join(directory, zip), 'zip bytes');
  sign(directory, installer, keys.privateKey);
  if (!skipZipSignature) sign(directory, zip, keys.privateKey);

  const assets = [installer, zip];
  writeFileSync(join(directory, 'SHA256SUMS'), buildSums(directory, assets));
  sign(directory, 'SHA256SUMS', keys.privateKey);
  const sumsSignature = join(directory, 'SHA256SUMS.sig');
  copyFileSync(sumsSignature, join(directory, 'SHA256SUMS.lan.sig'));

  const manifest = {
    version,
    pub_date: '2026-01-01T00:00:00.000Z',
    notes: 'notes',
    platforms: {
      'windows-x86_64-lan': {
        url: `https://github.com/example/releases/download/v${version}/${installer}`,
        signature: readFileSync(join(directory, `${installer}.sig`), 'utf8').trim(),
        size: readFileSync(join(directory, installer)).length
      }
    }
  };
  writeFileSync(join(directory, 'latest-lan.json'), `${JSON.stringify(manifest, null, 2)}\n`);
  return { directory, keys, installer, zip, manifest };
}

function verify(fixture, options = {}) {
  return () => verifyReleaseAssets({
    releaseDir: fixture.directory,
    edition: 'lan',
    verifier,
    publicKey: readFileSync(fixture.keys.publicKeyFile, 'utf8'),
    version,
    ...options
  });
}

const ready = (() => {
  try {
    readFileSync(tauriCli);
    readFileSync(verifier);
    return true;
  } catch {
    return false;
  }
})();

describe('verify-release-assets', { skip: ready ? false : 'run `cargo build -p lan-chat-release-verify` and `pnpm install` in tools/release-signing first' }, () => {
  it('accepts a fully signed release', () => {
    assert.doesNotThrow(verify(makeReleaseFixture()));
  });

  it('rejects an unsigned zip', () => {
    const fixture = makeReleaseFixture({ skipZipSignature: true });
    assert.throws(verify(fixture), /资产未签名|签名/);
  });

  it('rejects a tampered asset', () => {
    const fixture = makeReleaseFixture();
    writeFileSync(join(fixture.directory, fixture.zip), 'tampered');
    assert.throws(verify(fixture), /不一致|签名/);
  });

  it('rejects a signature from the wrong key', () => {
    const fixture = makeReleaseFixture();
    const other = keypair(fixture.directory, 'online');
    assert.throws(verify(fixture, { publicKey: readFileSync(other.publicKeyFile, 'utf8') }), /签名/);
  });

  it('rejects a renamed asset', () => {
    const fixture = makeReleaseFixture();
    const renamed = 'LANChat-Desktop-renamed.zip';
    copyFileSync(join(fixture.directory, fixture.zip), join(fixture.directory, renamed));
    copyFileSync(
      join(fixture.directory, `${fixture.zip}.sig`),
      join(fixture.directory, `${renamed}.sig`)
    );
    writeFileSync(join(fixture.directory, 'SHA256SUMS'), buildSums(fixture.directory, [
      fixture.installer,
      renamed
    ]));
    assert.throws(verify(fixture), /不一致|缺少资产/);
  });

  it('rejects a stale sums file', () => {
    const fixture = makeReleaseFixture();
    writeFileSync(join(fixture.directory, 'SHA256SUMS'), 'deadbeef  LANChat-Setup-x64.exe\n');
    assert.throws(verify(fixture), /SHA256SUMS/);
  });

  it('rejects a manifest whose version does not match', () => {
    const fixture = makeReleaseFixture();
    const manifest = { ...fixture.manifest, version: '1.4.2' };
    writeFileSync(join(fixture.directory, 'latest-lan.json'), `${JSON.stringify(manifest)}\n`);
    assert.throws(verify(fixture), /manifest 版本/);
  });

  it('rejects a manifest whose size does not match', () => {
    const fixture = makeReleaseFixture();
    const manifest = {
      ...fixture.manifest,
      platforms: { 'windows-x86_64-lan': { ...fixture.manifest.platforms['windows-x86_64-lan'], size: 1 } }
    };
    writeFileSync(join(fixture.directory, 'latest-lan.json'), `${JSON.stringify(manifest)}\n`);
    assert.throws(verify(fixture), /manifest size/);
  });
});

describe('sums helpers', () => {
  it('produces a sorted, sha256sum-compatible listing', () => {
    const directory = mkdtempSync(join(tmpdir(), tempLabel()));
    writeFileSync(join(directory, 'b.txt'), 'b');
    writeFileSync(join(directory, 'a.txt'), 'a');
    const text = buildSums(directory, ['b.txt', 'a.txt']);
    const lines = text.trim().split('\n');
    assert.ok(lines[0].endsWith('a.txt'));
    assert.ok(lines[1].endsWith('b.txt'));
    assert.equal(
      lines[0].split(' ')[0],
      createHash('sha256').update('a').digest('hex')
    );
  });

  it('rejects malformed and duplicate lines', () => {
    assert.throws(() => parseSums('not a sums line\n'), /格式无效/);
    const digest = 'a'.repeat(64);
    assert.throws(() => parseSums(`${digest}  x\n${digest}  x\n`), /重复条目/);
    assert.throws(() => parseSums(''), /为空/);
  });
});

describe('checksum manifest', () => {
  it('lists the RC updater manifests for a rehearsal tag', () => {
    const names = checksumNames('v1.4.1-rc.1');
    assert.ok(names.includes('latest-lan-rc.json'));
    assert.ok(names.includes('latest-online-rc.json'));
    assert.ok(!names.includes('latest-lan.json'));
  });

  it('lists the bare manifests for a final tag', () => {
    const names = checksumNames('v1.4.1');
    assert.ok(names.includes('latest-lan.json'));
    assert.ok(names.includes('latest-online.json'));
  });

  it('produces the exact bytes the verifier recomputes', () => {
    // The two sides used to keep separate lists and disagreed, which only showed up in the draft
    // job. Writing real files proves they now agree byte for byte.
    const directory = mkdtempSync(join(tmpdir(), tempLabel()));
    for (const name of checksumNames('v1.4.1-rc.1')) {
      writeFileSync(join(directory, name), `bytes of ${name}`);
    }
    const written = createSums(directory, 'v1.4.1-rc.1');
    assert.equal(written, buildSums(directory, checksumNames('v1.4.1-rc.1')));
    assert.equal(new Set(parseSums(written).keys()).size, checksumNames('v1.4.1-rc.1').length);
  });

  it('fails when a checksummed asset is missing', () => {
    const directory = mkdtempSync(join(tmpdir(), tempLabel()));
    assert.throws(() => createSums(directory, 'v1.4.1'), /ENOENT/);
  });
});

describe('manifest naming', () => {
  it('accepts the RC manifest a rehearsal tag produces', () => {
    assert.equal(pickManifestName(new Set(['latest-lan-rc.json']), 'lan'), 'latest-lan-rc.json');
    assert.equal(
      pickManifestName(new Set(['latest-online-rc.json']), 'online'),
      'latest-online-rc.json'
    );
  });

  it('accepts the bare manifest a final tag produces', () => {
    assert.equal(pickManifestName(new Set(['latest-lan.json']), 'lan'), 'latest-lan.json');
  });

  it('fails when neither name is present', () => {
    assert.throws(() => pickManifestName(new Set(['other.json']), 'lan'), /缺少/);
  });
});
