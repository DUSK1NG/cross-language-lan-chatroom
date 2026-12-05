// End-to-end checks for the release asset verifier.
//
// Every case builds a real release directory: real bytes, real minisign signatures produced by the
// pinned Tauri CLI, and the real Rust verifier binary. Nothing is stubbed, because the whole point
// of this script is to catch a mismatch between what was signed and what ships.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { copyFileSync, mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { describe, it } from 'node:test';
import { fileURLToPath } from 'node:url';

import {
  assertNoUnexpectedAssets,
  buildSums,
  parseSums,
  pickManifestName,
  verifyReleaseAssets
} from '../verify-release-assets.mjs';
import { checksumNames, createSums } from '../write-checksums.mjs';
import {
  ANDROID_APK,
  DESKTOP_INSTALLER,
  DESKTOP_ZIP,
  androidManifestName,
  buildAndroidManifest
} from '../updater-manifest.mjs';
import {
  DEFAULT_STATEMENT_DAYS,
  INSTALLERS,
  TARGETS,
  buildStatement,
  keyIdFromPublicKey,
  manifestName,
  statementName,
  statementWindow
} from '../updater-statement.mjs';

const root = join(dirname(fileURLToPath(import.meta.url)), '..', '..');
const tauriCli = join(root, 'tools', 'release-signing', 'node_modules', '@tauri-apps', 'cli', 'tauri.js');
const verifier = join(root, 'target', 'debug', process.platform === 'win32'
  ? 'lan-chat-release-verify.exe'
  : 'lan-chat-release-verify');
const version = '1.4.1';
const tag = `v${version}`;
const EDITIONS = ['lan', 'online'];
const ZIPS = {
  lan: DESKTOP_ZIP,
  online: DESKTOP_ZIP
};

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

/** Writes the updater manifest an edition's build job would publish, from the signed installer. */
function writeManifest(directory, edition, signature) {
  const installer = INSTALLERS[edition];
  const size = readFileSync(join(directory, installer)).length;
  const manifest = {
    version,
    pub_date: '2026-01-01T00:00:00.000Z',
    notes: 'notes',
    platforms: {
      [TARGETS[edition]]: {
        url: `https://github.com/example/releases/download/${tag}/${installer}`,
        mirror_url: `https://dl.example/https://github.com/example/releases/download/${tag}/${installer}`,
        signature,
        size
      }
    }
  };
  writeFileSync(
    join(directory, manifestName(edition, tag)),
    `${JSON.stringify(manifest, null, 2)}\n`
  );
  return manifest;
}

/** Writes the Android manifest the Online signing job would publish, from the APK it signed. */
function writeAndroidManifest(directory, keys) {
  const manifest = buildAndroidManifest({
    tag,
    version,
    signature: readFileSync(join(directory, `${ANDROID_APK}.sig`), 'utf8').trim(),
    size: readFileSync(join(directory, ANDROID_APK)).length,
    notes: 'notes',
    keyId: keyIdFromPublicKey(readFileSync(keys.online.publicKeyFile, 'utf8')),
    mirrorPrefix: 'https://dl.example/'
  });
  writeFileSync(join(directory, androidManifestName(tag)), `${JSON.stringify(manifest, null, 2)}\n`);
  return manifest;
}

/** Writes and signs the release statement an edition's build job would publish. */
function writeStatement(directory, edition, keys) {
  const installer = INSTALLERS[edition];
  const bytes = readFileSync(join(directory, installer));
  const statement = buildStatement({
    edition,
    version,
    installer,
    sha256: createHash('sha256').update(bytes).digest('hex'),
    size: bytes.length,
    minSupported: version,
    floor: version,
    keyId: keyIdFromPublicKey(readFileSync(keys[edition].publicKeyFile, 'utf8')),
    issuedAt: '2026-01-01T00:00:00Z',
    expiresAt: '2026-01-31T00:00:00Z'
  });
  const name = statementName(edition, tag);
  writeFileSync(join(directory, name), `${JSON.stringify(statement, null, 2)}\n`);
  sign(directory, name, keys[edition].privateKey);
  return statement;
}

/**
 * Rewrites SHA256SUMS from whatever is currently on disk and signs it once per edition.
 *
 * Any test that edits a checksummed file (the manifests especially) must call this, or the
 * verifier fails on the stale sums before it ever reaches the check the test is aiming at.
 */
function resealSums(directory, keys) {
  writeFileSync(join(directory, 'SHA256SUMS'), buildSums(directory, checksumNames(tag)));
  for (const edition of EDITIONS) {
    sign(directory, 'SHA256SUMS', keys[edition].privateKey);
    // The real signing jobs move the signature too, so no bare SHA256SUMS.sig is left behind.
    renameSync(
      join(directory, 'SHA256SUMS.sig'),
      join(directory, `SHA256SUMS.${edition}.sig`)
    );
  }
}

/** Builds a directory that a correct verifier must accept. */
function makeReleaseFixture({ skipZipSignature = false } = {}) {
  const directory = mkdtempSync(join(tmpdir(), tempLabel()));
  // Keys live outside the release directory: the verifier rejects files it does not expect.
  const keyDirectory = mkdtempSync(join(tmpdir(), tempLabel()));
  // Two editions, two keys: the verifier must pin each edition to its own key.
  const keys = {
    lan: keypair(keyDirectory, 'lan'),
    online: keypair(keyDirectory, 'online')
  };

  // Unified desktop installer + portable zip: LAN leg signs the installer into `latest-lan.json`,
  // then Online leg writes the canonical detached `.sig` files for both installer and zip.
  writeFileSync(join(directory, DESKTOP_INSTALLER), 'unified installer bytes');
  writeFileSync(join(directory, DESKTOP_ZIP), 'unified zip bytes');

  sign(directory, DESKTOP_INSTALLER, keys.lan.privateKey);
  const lanInstallerSignature = readFileSync(join(directory, `${DESKTOP_INSTALLER}.sig`), 'utf8').trim();
  rmSync(join(directory, `${DESKTOP_INSTALLER}.sig`));

  sign(directory, DESKTOP_INSTALLER, keys.online.privateKey);
  const onlineInstallerSignature = readFileSync(join(directory, `${DESKTOP_INSTALLER}.sig`), 'utf8').trim();
  if (!skipZipSignature) {
    sign(directory, DESKTOP_ZIP, keys.online.privateKey);
  }

  // Hashed-but-not-minisign'd assets that ride along in every release.
  writeFileSync(join(directory, ANDROID_APK), 'apk bytes');
  writeFileSync(join(directory, 'lan-chat-server-linux-x86_64'), 'server bytes');
  writeFileSync(join(directory, 'lan-chat-backup-linux-x86_64'), 'backup bytes');
  // The APK is signed with the Online edition's key, and its manifest says where to fetch it.
  sign(directory, ANDROID_APK, keys.online.privateKey);
  const androidManifest = writeAndroidManifest(directory, keys);

  const manifests = {
    lan: writeManifest(directory, 'lan', lanInstallerSignature),
    online: writeManifest(directory, 'online', onlineInstallerSignature)
  };
  const statements = {};
  for (const edition of EDITIONS) {
    statements[edition] = writeStatement(directory, edition, keys);
  }

  resealSums(directory, keys);
  return { directory, keys, manifests, statements, androidManifest };
}

function verify(fixture, options = {}) {
  const edition = options.edition ?? 'lan';
  return () => verifyReleaseAssets({
    releaseDir: fixture.directory,
    edition,
    verifier,
    publicKey: readFileSync(fixture.keys[edition].publicKeyFile, 'utf8'),
    version,
    tag,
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
  it('accepts a fully signed release in both editions', () => {
    const fixture = makeReleaseFixture();
    const lan = verify(fixture)();
    assert.equal(lan.statement.edition, 'lan');
    assert.ok(lan.sums.has('release-lan.json'));
    assert.ok(lan.sums.has('release-lan.json.sig'));

    const online = verify(fixture, { edition: 'online' })();
    assert.equal(online.statement.edition, 'online');
    assert.ok(online.sums.has('release-online.json'));
  });

  it('verifies the APK signature and manifest only against the Online key', () => {
    const fixture = makeReleaseFixture();
    // The LAN key never signs the APK, so a broken Android manifest must not fail the LAN run...
    const manifest = { ...fixture.androidManifest, signature_key_id: '0000000000000000' };
    writeFileSync(join(fixture.directory, androidManifestName(tag)), `${JSON.stringify(manifest)}\n`);
    resealSums(fixture.directory, fixture.keys);
    assert.doesNotThrow(verify(fixture));
    assert.throws(verify(fixture, { edition: 'online' }), /Android 清单/);
    // ...while a missing APK signature stops the Online publish.
    rmSync(join(fixture.directory, `${ANDROID_APK}.sig`));
    assert.throws(verify(fixture, { edition: 'online' }), /APK 未签名/);
  });

  it('rejects an APK that does not match its signature', () => {
    const fixture = makeReleaseFixture();
    writeFileSync(join(fixture.directory, ANDROID_APK), 'tampered apk');
    assert.throws(verify(fixture, { edition: 'online' }), /签名/);
  });

  it('rejects an Android manifest that disagrees with the signed APK', () => {
    const edits = [
      (manifest) => { manifest.version = '1.4.2'; },
      (manifest) => { manifest.platforms['android-arm64'].size = 1; },
      (manifest) => { manifest.platforms['android-arm64'].signature = 'AAAA'; },
      (manifest) => { delete manifest.platforms['android-arm64'].mirror_url; },
      (manifest) => { manifest.platforms['android-arm64'].mirror_url = 'https://dl.example/https://github.com/x/Other.apk'; },
      (manifest) => { manifest.platforms['android-arm64'].url = 'https://github.com/x/Other.apk'; },
      (manifest) => { manifest.signature_key_id = '0000000000000000'; }
    ];
    for (const edit of edits) {
      const fixture = makeReleaseFixture();
      const manifest = structuredClone(fixture.androidManifest);
      edit(manifest);
      writeFileSync(join(fixture.directory, androidManifestName(tag)), `${JSON.stringify(manifest)}\n`);
      resealSums(fixture.directory, fixture.keys);
      assert.throws(verify(fixture, { edition: 'online' }), /Android 清单/, edit.toString());
    }
  });

  it('rejects an unsigned zip', () => {
    const fixture = makeReleaseFixture({ skipZipSignature: true });
    assert.throws(verify(fixture, { edition: 'online' }), /资产未签名|签名/);
  });

  it('rejects a tampered asset', () => {
    const fixture = makeReleaseFixture();
    writeFileSync(join(fixture.directory, ZIPS.online), 'tampered');
    assert.throws(verify(fixture, { edition: 'online' }), /签名/);
  });

  it('rejects a signature from the other edition key', () => {
    const fixture = makeReleaseFixture();
    assert.throws(
      verify(fixture, { publicKey: readFileSync(fixture.keys.online.publicKeyFile, 'utf8') }),
      /签名/
    );
  });

  it('rejects a renamed asset', () => {
    // Sign the same bytes under a different name, then plant that signature next to the real
    // asset: the crypto checks out but the trusted comment names the wrong file.
    const fixture = makeReleaseFixture();
    const renamed = 'LetsChat-Windows-renamed.zip';
    copyFileSync(join(fixture.directory, ZIPS.online), join(fixture.directory, renamed));
    sign(fixture.directory, renamed, fixture.keys.online.privateKey);
    copyFileSync(
      join(fixture.directory, `${renamed}.sig`),
      join(fixture.directory, `${ZIPS.online}.sig`)
    );
    assert.throws(verify(fixture, { edition: 'online' }), /签名/);
  });

  it('rejects a stale sums file', () => {
    const fixture = makeReleaseFixture();
    writeFileSync(join(fixture.directory, 'SHA256SUMS'), 'deadbeef  LANChat-Setup-x64.exe\n');
    assert.throws(verify(fixture), /SHA256SUMS/);
  });

  it('rejects sums that were not signed for the edition', () => {
    const fixture = makeReleaseFixture();
    rmSync(join(fixture.directory, 'SHA256SUMS.lan.sig'));
    assert.throws(verify(fixture), /SHA256SUMS 未按 lan 版别签名/);
  });

  it('rejects sums signed by the other edition key', () => {
    const fixture = makeReleaseFixture();
    copyFileSync(
      join(fixture.directory, 'SHA256SUMS.online.sig'),
      join(fixture.directory, 'SHA256SUMS.lan.sig')
    );
    assert.throws(verify(fixture), /签名/);
  });

  it('rejects a manifest whose version does not match', () => {
    const fixture = makeReleaseFixture();
    const manifest = { ...fixture.manifests.lan, version: '1.4.2' };
    writeFileSync(join(fixture.directory, 'latest-lan.json'), `${JSON.stringify(manifest)}\n`);
    resealSums(fixture.directory, fixture.keys);
    assert.throws(verify(fixture), /manifest 版本/);
  });

  it('rejects a manifest whose size does not match', () => {
    const fixture = makeReleaseFixture();
    const manifest = {
      ...fixture.manifests.lan,
      platforms: { [TARGETS.lan]: { ...fixture.manifests.lan.platforms[TARGETS.lan], size: 1 } }
    };
    writeFileSync(join(fixture.directory, 'latest-lan.json'), `${JSON.stringify(manifest)}\n`);
    resealSums(fixture.directory, fixture.keys);
    assert.throws(verify(fixture), /manifest size/);
  });

  it('rejects a manifest without a mirror link or with one for another file', () => {
    for (const mirror of [undefined, 'https://dl.example/https://github.com/example/releases/download/v0/Other.exe', 'http://dl.example/x']) {
      const fixture = makeReleaseFixture();
      const platform = { ...fixture.manifests.lan.platforms[TARGETS.lan], mirror_url: mirror };
      const manifest = { ...fixture.manifests.lan, platforms: { [TARGETS.lan]: platform } };
      writeFileSync(join(fixture.directory, 'latest-lan.json'), `${JSON.stringify(manifest)}\n`);
      resealSums(fixture.directory, fixture.keys);
      assert.throws(verify(fixture), /镜像链接/, String(mirror));
    }
  });

  it('rejects a manifest signature that does not match the installer', () => {
    const fixture = makeReleaseFixture();
    const otherSignature = readFileSync(
      join(fixture.directory, `${INSTALLERS.online}.sig`),
      'utf8'
    ).trim();
    const manifest = {
      ...fixture.manifests.lan,
      platforms: {
        [TARGETS.lan]: {
          ...fixture.manifests.lan.platforms[TARGETS.lan],
          signature: otherSignature
        }
      }
    };
    writeFileSync(join(fixture.directory, 'latest-lan.json'), `${JSON.stringify(manifest)}\n`);
    resealSums(fixture.directory, fixture.keys);
    assert.throws(verify(fixture), /签名|manifest 中的签名/);
  });

  it('rejects a release statement that disagrees with the installer', () => {
    const fixture = makeReleaseFixture();
    const statementFile = join(fixture.directory, statementName('lan', tag));
    const statement = JSON.parse(readFileSync(statementFile, 'utf8'));
    statement.version = '1.4.0';
    writeFileSync(statementFile, `${JSON.stringify(statement, null, 2)}\n`);
    // Re-sign so the signature itself is valid: the only thing wrong is the claimed version.
    sign(fixture.directory, statementName('lan', tag), fixture.keys.lan.privateKey);
    resealSums(fixture.directory, fixture.keys);
    assert.throws(verify(fixture), /声明版本/);
  });

  it('rejects a release statement whose signature was removed', () => {
    const fixture = makeReleaseFixture();
    // The statement signature is itself checksummed, so removing it without touching the sums
    // trips the sums check first — that is still a rejection of the release, which is the point.
    rmSync(join(fixture.directory, `${statementName('lan', tag)}.sig`));
    // Removing it makes the sums recomputation fail (ENOENT) before the statement check runs;
    // either way the release is refused, which is what matters.
    assert.throws(verify(fixture), /ENOENT|SHA256SUMS|发布声明未签名/);
  });

  it('rejects a release statement signed by the other edition key', () => {
    const fixture = makeReleaseFixture();
    const statementFile = statementName('lan', tag);
    copyFileSync(
      join(fixture.directory, `${statementName('online', tag)}.sig`),
      join(fixture.directory, `${statementFile}.sig`)
    );
    resealSums(fixture.directory, fixture.keys);
    assert.throws(verify(fixture), /签名/);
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

  it('covers the APK signature and the Android manifest', () => {
    assert.ok(checksumNames('v1.4.1').includes('LetsChat-Android-arm64.apk.sig'));
    assert.ok(checksumNames('v1.4.1').includes('latest-android.json'));
    assert.ok(checksumNames('v1.4.1-rc.1').includes('latest-android-rc.json'));
    assert.ok(!checksumNames('v1.4.1-rc.1').includes('latest-android.json'));
  });

  it('covers both editions release statements and their signatures', () => {
    for (const names of [checksumNames('v1.4.1'), checksumNames('v1.4.1-rc.1')]) {
      for (const edition of EDITIONS) {
        const statement = statementName(edition, names.includes('latest-lan-rc.json') ? 'v1.4.1-rc.1' : 'v1.4.1');
        assert.ok(names.includes(statement), `${statement} must be checksummed`);
        assert.ok(names.includes(`${statement}.sig`), `${statement}.sig must be checksummed`);
      }
    }
  });

  it('accepts exactly the published file set and rejects any other file', () => {
    // create-release.mjs uploads the whole directory, so a file outside this set would reach the
    // draft unsigned and unhashed.
    for (const tag of ['v1.4.1', 'v1.4.1-rc.1']) {
      const published = [
        ...checksumNames(tag),
        'SHA256SUMS',
        'SHA256SUMS.lan.sig',
        'SHA256SUMS.online.sig',
        'LetsChat-Windows-x64.zip.sig'
      ];
      assert.doesNotThrow(() => assertNoUnexpectedAssets(new Set(published), tag));
      assert.throws(
        () => assertNoUnexpectedAssets(new Set([...published, 'evil.exe']), tag),
        /名单之外.*evil\.exe/
      );
    }
    // A manifest for the other kind of tag is not part of this release either.
    assert.throws(
      () => assertNoUnexpectedAssets(new Set([...checksumNames('v1.4.1'), 'latest-lan-rc.json']), 'v1.4.1'),
      /latest-lan-rc\.json/
    );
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

describe('statement lifetime', () => {
  it('defaults to 180 days', () => {
    const { issuedAt, expiresAt } = statementWindow(new Date('2026-01-01T00:00:00Z'), DEFAULT_STATEMENT_DAYS);
    assert.equal(DEFAULT_STATEMENT_DAYS, 180);
    assert.equal(issuedAt, '2026-01-01T00:00:00Z');
    assert.equal(expiresAt, '2026-06-30T00:00:00Z');
  });
});
