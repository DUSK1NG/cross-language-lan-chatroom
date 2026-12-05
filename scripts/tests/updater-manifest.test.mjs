import assert from 'node:assert/strict';
import { describe, it } from 'node:test';

import {
  DEFAULT_MIRROR_PREFIX,
  buildAndroidManifest,
  buildManifest,
  mirrorUrl,
  officialDownloadUrl,
  plainNotes,
  releaseNotesPath,
  signedVersion
} from '../updater-manifest.mjs';

const notesFile = [
  '# LAN Chat 1.5.0',
  '',
  '这一版加入了入房码。',
  '',
  '## 更新说明',
  '',
  '- 进房间只要输入 4 位入房码，不用再等房主批准。',
  '- 国内网络打不开 GitHub 时，可以在设置里改用镜像源更新。',
  '',
  '## 技术说明',
  '',
  '- 新增能力 lan-join-code-v1。',
  ''
].join('\n');

const inputs = {
  tag: 'v1.5.0',
  version: '1.5.0',
  edition: 'lan',
  installer: 'LANChat-Setup-x64.exe',
  signature: 'c2lnbmF0dXJl',
  size: 1234,
  notes: '更新说明',
  keyId: '0123456789abcdef',
  now: new Date('2026-12-03T00:00:00Z')
};

describe('release notes', () => {
  it('finds the notes file for a version, final or release candidate', () => {
    assert.equal(releaseNotesPath('1.5.0'), 'docs/release-notes/v1.5.0.md');
  });

  it('uses only the plain-language section when the file has one', () => {
    assert.equal(plainNotes(notesFile), [
      '- 进房间只要输入 4 位入房码，不用再等房主批准。',
      '- 国内网络打不开 GitHub 时，可以在设置里改用镜像源更新。'
    ].join('\n'));
  });

  it('uses the whole file when it has no plain-language section', () => {
    assert.equal(plainNotes('# LAN Chat 1.4.3\n\n修复了一个问题。\n'), '# LAN Chat 1.4.3\n\n修复了一个问题。');
  });

  it('refuses an empty note or an empty plain-language section', () => {
    assert.throws(() => plainNotes('  \n'), /更新说明为空/);
    assert.throws(() => plainNotes('# x\n\n## 更新说明\n\n## 技术说明\n- a\n'), /更新说明为空/);
  });
});

describe('mirror links', () => {
  it('prefixes the official URL', () => {
    assert.equal(DEFAULT_MIRROR_PREFIX, 'https://dl.dusk1ng.dev/');
    assert.equal(
      mirrorUrl(DEFAULT_MIRROR_PREFIX, 'https://github.com/o/r/releases/download/v1.5.0/a.exe'),
      'https://dl.dusk1ng.dev/https://github.com/o/r/releases/download/v1.5.0/a.exe'
    );
  });

  it('refuses a prefix that is not a plain https directory', () => {
    for (const prefix of ['http://dl.example/', 'https://dl.example', 'https://u@dl.example/', 'https://dl.example/?x=1', 'dl.example/']) {
      assert.throws(() => mirrorUrl(prefix, 'https://github.com/o/r/a.exe'), /镜像前缀/, prefix);
    }
  });
});

describe('updater manifest', () => {
  it('carries the official link, the mirror link, the signature and the notes', () => {
    const manifest = buildManifest(inputs);
    const official = officialDownloadUrl('v1.5.0', 'LANChat-Setup-x64.exe');
    const platform = manifest.platforms['windows-x86_64-lan'];

    assert.equal(manifest.version, '1.5.0');
    assert.equal(manifest.pub_date, '2026-12-03T00:00:00.000Z');
    assert.equal(manifest.notes, '更新说明');
    assert.equal(platform.url, official);
    assert.equal(platform.mirror_url, `${DEFAULT_MIRROR_PREFIX}${official}`);
    assert.equal(platform.signature, 'c2lnbmF0dXJl');
    assert.equal(platform.size, 1234);
    assert.equal(manifest.signature_key_id, '0123456789abcdef');
  });

  it('honours a different mirror prefix', () => {
    const manifest = buildManifest({ ...inputs, mirrorPrefix: 'https://mirror.example/gh/' });
    assert.match(manifest.platforms['windows-x86_64-lan'].mirror_url, /^https:\/\/mirror\.example\/gh\/https:\/\/github\.com\//);
  });

  it('names the online edition target', () => {
    const manifest = buildManifest({ ...inputs, edition: 'online', installer: 'LANChat-Online-Setup-x64.exe' });
    assert.ok(manifest.platforms['windows-x86_64-online']);
  });

  it('rejects a signature that is not base64', () => {
    assert.throws(() => buildManifest({ ...inputs, signature: 'not base64!' }), /签名格式无效/);
  });

  it('rejects a key id that is not 16 hex digits', () => {
    assert.throws(() => buildManifest({ ...inputs, keyId: 'nope' }), /key_id/);
  });
});

// A real signature from the pinned Tauri signer, over a file signed as version 1.4.9.
const apkSignature = 'dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVTM0l4Vmt1aUNCYmk3TE5ORjdWQUlnczBWSmQvd2RQajRmY0w5dlNERVNDS1ljZTBoUDF2bE5nWXRtZ211VnRwZzl0SzhVSTVDWGhJc3Jyd2U4Zk5rZEVic0pZWTNvbmdvPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk2Mjg4MTM5CWZpbGU6cGF5bG9hZC5iaW4JdmVyc2lvbjoxLjQuOQo1a1d0R0Zib2o3bm5FOXRRM1BBdjhXZEVoNFRpV1FTRmlYdzJVMnpXcFBKaXcwMXRTUSs5N05wNTJvemNCQWdidFVOTWwwUHAvNUdiR3NvR21OVUNEUT09Cg==';

describe('android manifest', () => {
  const android = {
    tag: 'v1.4.9',
    version: '1.4.9',
    signature: apkSignature,
    size: 4321,
    notes: '更新说明',
    keyId: '0123456789abcdef',
    now: new Date('2026-12-03T00:00:00Z')
  };

  it('reads the version the signer bound into the signature', () => {
    assert.equal(signedVersion(apkSignature), '1.4.9');
    assert.throws(() => signedVersion('not a signature'), /签名/);
  });

  it('describes the APK for the android-arm64 target with both download links', () => {
    const manifest = buildAndroidManifest(android);
    const official = 'https://github.com/DUSK1NG/LetsChat/releases/download/v1.4.9/LetsChat-Android-arm64.apk';
    const platform = manifest.platforms['android-arm64'];

    assert.deepEqual(Object.keys(manifest.platforms), ['android-arm64']);
    assert.equal(manifest.version, '1.4.9');
    assert.equal(platform.url, official);
    assert.equal(platform.mirror_url, `${DEFAULT_MIRROR_PREFIX}${official}`);
    assert.equal(platform.signature, apkSignature);
    assert.equal(platform.size, 4321);
    assert.equal(manifest.signature_key_id, '0123456789abcdef');
  });

  it('refuses a signature made for another release', () => {
    assert.throws(() => buildAndroidManifest({ ...android, version: '1.4.10', tag: 'v1.4.10' }), /签名里的版本/);
  });
});

describe('v2.0.0 LetsChat release notes and official/mirror manifests', () => {
  it('extracts plain-language user notes from docs/release-notes/v2.0.0.md and builds official + mirror links', async () => {
    const fs = await import('node:fs');
    const path = await import('node:path');
    const { fileURLToPath } = await import('node:url');
    const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
    const notesPath = path.join(root, releaseNotesPath('2.0.0'));
    const raw = fs.readFileSync(notesPath, 'utf8');
    const notes = plainNotes(raw);

    assert.match(notes, /LetsChat/);
    assert.match(notes, /端到端加密/);
    assert.match(notes, /文件传输助手/);
    assert.doesNotMatch(notes, /升级与安装说明/, 'plainNotes must extract only the ## 更新说明 section');

    const online = buildManifest({
      tag: 'v2.0.0',
      version: '2.0.0',
      edition: 'online',
      installer: 'LANChat-Online-Setup-x64.exe',
      signature: 'c2lnbmF0dXJl',
      size: 2048,
      notes,
      keyId: '0123456789abcdef',
      now: new Date('2026-12-05T00:00:00Z')
    });
    const officialOnline = 'https://github.com/DUSK1NG/LetsChat/releases/download/v2.0.0/LANChat-Online-Setup-x64.exe';
    assert.equal(online.platforms['windows-x86_64-online'].url, officialOnline);
    assert.equal(online.platforms['windows-x86_64-online'].mirror_url, `${DEFAULT_MIRROR_PREFIX}${officialOnline}`);

    const lan = buildManifest({
      tag: 'v2.0.0',
      version: '2.0.0',
      edition: 'lan',
      installer: 'LANChat-Setup-x64.exe',
      signature: 'c2lnbmF0dXJl',
      size: 2048,
      notes,
      keyId: '0123456789abcdef',
      now: new Date('2026-12-05T00:00:00Z')
    });
    const officialLan = 'https://github.com/DUSK1NG/LetsChat/releases/download/v2.0.0/LANChat-Setup-x64.exe';
    assert.equal(lan.platforms['windows-x86_64-lan'].url, officialLan);
    assert.equal(lan.platforms['windows-x86_64-lan'].mirror_url, `${DEFAULT_MIRROR_PREFIX}${officialLan}`);
  });
});

describe('v2.0.1 LetsChat release notes and unified official/mirror manifests', () => {
  it('extracts plain-language user notes from docs/release-notes/v2.0.1.md and points both manifests at LetsChat-Setup-x64.exe', async () => {
    const fs = await import('node:fs');
    const path = await import('node:path');
    const { fileURLToPath } = await import('node:url');
    const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
    const notesPath = path.join(root, releaseNotesPath('2.0.1'));
    const raw = fs.readFileSync(notesPath, 'utf8');
    const notes = plainNotes(raw);

    assert.match(notes, /LetsChat/);
    assert.match(notes, /合二为一/);
    assert.match(notes, /动效/);
    assert.match(notes, /工具栏|离线重发/);
    assert.doesNotMatch(notes, /升级与安装说明/, 'plainNotes must extract only the ## 更新说明 section');

    const officialExe = 'https://github.com/DUSK1NG/LetsChat/releases/download/v2.0.1/LetsChat-Setup-x64.exe';
    for (const edition of ['online', 'lan']) {
      const manifest = buildManifest({
        tag: 'v2.0.1',
        version: '2.0.1',
        edition,
        installer: 'LetsChat-Setup-x64.exe',
        signature: 'c2lnbmF0dXJl',
        size: 4096,
        notes,
        keyId: '0123456789abcdef',
        now: new Date('2026-12-05T14:00:00Z')
      });
      assert.equal(manifest.platforms[`windows-x86_64-${edition}`].url, officialExe);
      assert.equal(manifest.platforms[`windows-x86_64-${edition}`].mirror_url, `${DEFAULT_MIRROR_PREFIX}${officialExe}`);
    }

    const androidManifest = buildAndroidManifest({
      tag: 'v2.0.1',
      version: '1.4.9',
      signature: apkSignature,
      size: 8192,
      notes,
      keyId: '0123456789abcdef',
      now: new Date('2026-12-05T14:00:00Z')
    });
    const officialApk = 'https://github.com/DUSK1NG/LetsChat/releases/download/v2.0.1/LetsChat-Android-arm64.apk';
    assert.equal(androidManifest.platforms['android-arm64'].url, officialApk);
    assert.equal(androidManifest.platforms['android-arm64'].mirror_url, `${DEFAULT_MIRROR_PREFIX}${officialApk}`);
  });
});
