#!/usr/bin/env node
// Verifies every published release asset before a draft is created.
//
// A release is only trustworthy if the thing users download is the thing that was signed. This
// script therefore re-derives everything from the files on disk: it verifies each asset's
// minisign signature with the Rust verifier (the Tauri CLI has no `verify`), recomputes
// SHA256SUMS, and cross-checks the updater manifest's version, URL and size against the assets.
import { createHash } from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { checksumNames } from './write-checksums.mjs';
import { keyIdFromPublicKey, readStatement, statementName } from './updater-statement.mjs';
import {
  ANDROID_APK,
  ANDROID_TARGET,
  DESKTOP_INSTALLER,
  DESKTOP_ZIP,
  androidManifestName
} from './updater-manifest.mjs';

const EDITIONS = ['lan', 'online'];
const DESKTOP = {
  lan: { installer: DESKTOP_INSTALLER, zip: DESKTOP_ZIP },
  online: { installer: DESKTOP_INSTALLER, zip: DESKTOP_ZIP }
};

export function parseArgs(argv) {
  const known = new Set(['release-dir', 'edition', 'verifier']);
  const options = {};
  for (let index = 0; index < argv.length; index += 1) {
    const flag = argv[index];
    if (!flag.startsWith('--')) throw new Error(`unexpected argument: ${flag}`);
    const name = flag.slice(2);
    if (!known.has(name)) throw new Error(`unexpected argument: ${flag}`);
    const value = argv[index + 1];
    if (value === undefined) throw new Error(`${flag} needs a value`);
    options[name] = value;
    index += 1;
  }
  if (!options['release-dir']) throw new Error('--release-dir is required');
  const edition = options.edition ?? 'lan';
  if (!EDITIONS.includes(edition)) throw new Error(`--edition must be one of ${EDITIONS.join(', ')}`);
  if (!options.verifier) throw new Error('--verifier is required (path to lan-chat-release-verify)');
  return { releaseDir: resolve(options['release-dir']), edition, verifier: options.verifier };
}

/** `sha256sum`-compatible line: "<hex>  <name>". */
export function sumsLine(directory, name) {
  const digest = createHash('sha256')
    .update(readFileSync(join(directory, name)))
    .digest('hex');
  return `${digest}  ${name}`;
}

/** The updater manifest name differs for RC tags; final releases keep the bare name. */
export function pickManifestName(present, edition) {
  const candidates = [`latest-${edition}-rc.json`, `latest-${edition}.json`];
  const found = candidates.find((name) => present.has(name));
  if (!found) throw new Error(`缺少 ${candidates.join(' 或 ')}`);
  return found;
}

export function buildSums(directory, names) {
  // 必须与 `sha256sum` 的默认排序（C 字节序）一致：`localeCompare` 会把
  // `lan-chat-backup` 排在 `LANChat-...` 前面，导致逐字节比对永远失败。
  return [...names]
    .sort((left, right) => (left < right ? -1 : left > right ? 1 : 0))
    .map((name) => sumsLine(directory, name))
    .join('\n')
    .concat('\n');
}

/** Parses SHA256SUMS into a name -> digest map, rejecting malformed lines. */
export function parseSums(text) {
  const entries = new Map();
  for (const line of text.split('\n')) {
    if (!line.trim()) continue;
    const match = /^([0-9a-f]{64}) {2}(.+)$/.exec(line);
    if (!match) throw new Error(`SHA256SUMS 行格式无效: ${line}`);
    const [, digest, name] = match;
    if (entries.has(name)) throw new Error(`SHA256SUMS 重复条目: ${name}`);
    entries.set(name, digest);
  }
  if (entries.size === 0) throw new Error('SHA256SUMS 为空');
  return entries;
}

function verifySignature({ verifier, publicKey, signature, file, version, name }) {
  execFileSync(
    verifier,
    ['verify', '--public-key', publicKey, '--signature', signature, '--file', file,
      '--expected-version', version, '--asset-name', name],
    { stdio: ['ignore', 'pipe', 'pipe'] }
  );
}

/**
 * The in-app Android updater trusts three things: the APK's minisign signature, the manifest
 * that announces it, and the key id inside the manifest. Each must agree with the bytes on disk,
 * otherwise a phone would be offered a download it can never verify (or a stale one).
 */
function verifyAndroidUpdate({ releaseDir, present, verifier, publicKey, version, releaseTag }) {
  if (!present.has(ANDROID_APK) || statSync(join(releaseDir, ANDROID_APK)).size <= 0) {
    throw new Error(`缺少资产: ${ANDROID_APK}`);
  }
  const signatureFile = `${ANDROID_APK}.sig`;
  if (!present.has(signatureFile)) throw new Error(`APK 未签名: ${ANDROID_APK}`);
  verifySignature({
    verifier,
    publicKey,
    signature: join(releaseDir, signatureFile),
    file: join(releaseDir, ANDROID_APK),
    version,
    name: ANDROID_APK
  });

  const manifestFile = androidManifestName(releaseTag);
  if (!present.has(manifestFile)) throw new Error(`缺少 Android 清单: ${manifestFile}`);
  const manifest = JSON.parse(readFileSync(join(releaseDir, manifestFile), 'utf8'));
  if (manifest.version !== version) {
    throw new Error(`Android 清单版本 ${manifest.version} 与期望 ${version} 不一致`);
  }
  const platform = manifest.platforms?.[ANDROID_TARGET];
  if (!platform) throw new Error(`Android 清单缺少 ${ANDROID_TARGET} 平台`);
  if (typeof platform.url !== 'string' || !platform.url.endsWith(`/${ANDROID_APK}`)) {
    throw new Error(`Android 清单 url 指向 ${platform.url}，期望资产 ${ANDROID_APK}`);
  }
  const size = statSync(join(releaseDir, ANDROID_APK)).size;
  if (platform.size !== size) {
    throw new Error(`Android 清单 size ${platform.size} 与 APK 实际大小 ${size} 不一致`);
  }
  if (typeof platform.mirror_url !== 'string' || !/^https:\/\/[^/]+\/.*https:\/\//.test(platform.mirror_url)
    || !platform.mirror_url.endsWith(platform.url)) {
    throw new Error(`Android 清单缺少镜像链接，或镜像链接没有指向 ${platform.url}`);
  }
  const signature = readFileSync(join(releaseDir, signatureFile), 'utf8').trim();
  if (platform.signature !== signature) {
    throw new Error('Android 清单中的签名与 APK 签名文件不一致');
  }
  if (manifest.signature_key_id !== keyIdFromPublicKey(publicKey)) {
    throw new Error('Android 清单的 signature_key_id 与 Online 更新公钥不一致');
  }
}

/**
 * Every file a release directory may hold for `tag`: the checksummed set, the checksum manifest
 * and its per-edition signatures, and the portable zips' signatures (signed, but not hashed).
 */
export function expectedReleaseFiles(tag) {
  return new Set([
    ...checksumNames(tag),
    'SHA256SUMS',
    ...EDITIONS.map((edition) => `SHA256SUMS.${edition}.sig`),
    `${DESKTOP_ZIP}.sig`
  ]);
}

/**
 * `create-release.mjs` uploads the whole directory, so a file outside the list above (for example
 * one a compromised build job added to its artifact) would reach the draft unsigned and unhashed.
 */
export function assertNoUnexpectedAssets(present, tag) {
  const expected = expectedReleaseFiles(tag);
  const extra = [...present].filter((name) => !expected.has(name)).sort();
  if (extra.length > 0) throw new Error(`发布目录里有名单之外的文件: ${extra.join(', ')}`);
}

export function verifyReleaseAssets({ releaseDir, edition, verifier, publicKey, version, tag }) {
  if (!existsSync(releaseDir)) throw new Error(`发布目录不存在: ${releaseDir}`);
  const present = new Set(readdirSync(releaseDir));
  // Derive the tag when a caller (older tests) does not pass one; the manifest suffix depends on it.
  const releaseTag = tag ?? `v${version}`;

  const required = [DESKTOP[edition].installer, DESKTOP[edition].zip];
  // Linux server, backup tool and Android APK also ship in every release.
  const hashed = ['lan-chat-server-linux-x86_64', 'lan-chat-backup-linux-x86_64', ANDROID_APK]
    .filter((name) => present.has(name));

  for (const name of required) {
    if (!present.has(name)) throw new Error(`缺少资产: ${name}`);
    if (statSync(join(releaseDir, name)).size <= 0) throw new Error(`资产为空: ${name}`);
    // The unified desktop installer and portable zip carry canonical `.sig` files signed by the
    // Online key. The LAN key signs the same unified installer into `latest-lan[-rc].json` (verified
    // below against the LAN public key) so both keys never overwrite a single `.sig` filename.
    if (edition === 'online') {
      const signature = join(releaseDir, `${name}.sig`);
      if (!present.has(`${name}.sig`)) throw new Error(`资产未签名: ${name}`);
      verifySignature({
        verifier,
        publicKey,
        signature,
        file: join(releaseDir, name),
        version,
        name
      });
    }
  }

  // Only the Online key signs the Android update path, so only its verification pass checks it.
  if (edition === 'online') verifyAndroidUpdate({ releaseDir, present, verifier, publicKey, version, releaseTag });

  assertNoUnexpectedAssets(present, releaseTag);

  // The sums file must describe exactly the checksummed assets, and nothing else. Both sides use
  // `checksumNames`, so the workflow can never checksum a different set than the verifier expects.
  // The hashed-but-not-minisign'd assets must appear in it too, or they ship unverified.
  const sumsName = 'SHA256SUMS';
  if (!present.has(sumsName)) throw new Error('缺少 SHA256SUMS');
  const checksummed = checksumNames(releaseTag);
  const expected = buildSums(releaseDir, checksummed);
  const actual = readFileSync(join(releaseDir, sumsName), 'utf8');
  if (actual !== expected) {
    throw new Error('SHA256SUMS 与资产不一致（文件被改动或清单是旧的）');
  }
  for (const name of hashed) {
    if (!checksummed.includes(name)) throw new Error(`资产未进清单: ${name}`);
  }
  const sumsSignature = join(releaseDir, `${sumsName}.${edition}.sig`);
  if (!present.has(basename(sumsSignature))) {
    throw new Error(`SHA256SUMS 未按 ${edition} 版别签名`);
  }
  verifySignature({
    verifier,
    publicKey,
    signature: sumsSignature,
    file: join(releaseDir, sumsName),
    version,
    name: sumsName
  });

  // The updater manifest is what clients read; its version, URL and size must match the assets.
  // RC tags publish `latest-<edition>-rc.json` (see make-updater-manifest.mjs), so accept both
  // names here instead of assuming the final-release name.
  const manifestName = pickManifestName(present, edition);
  const manifest = JSON.parse(readFileSync(join(releaseDir, manifestName), 'utf8'));
  if (manifest.version !== version) {
    throw new Error(`manifest 版本 ${manifest.version} 与期望 ${version} 不一致`);
  }
  const platform = manifest.platforms?.[`windows-x86_64-${edition}`];
  if (!platform) throw new Error(`manifest 缺少 windows-x86_64-${edition} 平台`);
  const installer = DESKTOP[edition].installer;
  if (!platform.url.endsWith(`/${installer}`)) {
    throw new Error(`manifest url 指向 ${platform.url}，期望资产 ${installer}`);
  }
  const size = statSync(join(releaseDir, installer)).size;
  if (platform.size !== size) {
    throw new Error(`manifest size ${platform.size} 与安装器实际大小 ${size} 不一致`);
  }
  // The mirror link is `<https prefix><official url>`; clients download the same bytes from it
  // and still check them against the signature, so it only has to point at the same installer.
  if (typeof platform.mirror_url !== 'string' || !/^https:\/\/[^/]+\/.*https:\/\//.test(platform.mirror_url)
    || !platform.mirror_url.endsWith(platform.url)) {
    throw new Error(`manifest 缺少镜像链接，或镜像链接没有指向 ${platform.url}`);
  }
  if (edition === 'online') {
    const signature = readFileSync(join(releaseDir, `${installer}.sig`), 'utf8').trim();
    if (platform.signature !== signature) {
      throw new Error('manifest 中的签名与安装器签名文件不一致');
    }
  } else {
    if (typeof platform.signature !== 'string' || !platform.signature.trim()) {
      throw new Error('manifest 缺少安装器签名');
    }
    const tempDir = mkdtempSync(join(tmpdir(), 'letschat-lan-sig-'));
    try {
      const tempSig = join(tempDir, `${installer}.sig`);
      writeFileSync(tempSig, `${platform.signature.trim()}\n`, 'utf8');
      verifySignature({
        verifier,
        publicKey,
        signature: tempSig,
        file: join(releaseDir, installer),
        version,
        name: installer
      });
    } finally {
      rmSync(tempDir, { recursive: true, force: true });
    }
  }

  // The release statement is the document clients trust for `version`, `floor` and integrity.
  // It must be present, signed by this edition's key, and agree with the manifest and the bytes
  // on disk. Checking it here is what makes "manifest says 9.9.9, points at an old installer"
  // fail the publish instead of reaching users.
  const statementFile = statementName(edition, releaseTag);
  if (!present.has(statementFile)) throw new Error(`缺少发布声明: ${statementFile}`);
  const statementSignatureFile = `${statementFile}.sig`;
  if (!present.has(statementSignatureFile)) throw new Error(`发布声明未签名: ${statementFile}`);
  verifySignature({
    verifier,
    publicKey,
    signature: join(releaseDir, statementSignatureFile),
    file: join(releaseDir, statementFile),
    version,
    name: statementFile
  });
  const statement = readStatement(readFileSync(join(releaseDir, statementFile), 'utf8'), {
    edition,
    version,
    size,
    sha256: createHash('sha256').update(readFileSync(join(releaseDir, installer))).digest('hex'),
    installerName: installer
  });
  if (!checksummed.includes(statementFile)) throw new Error(`发布声明未进清单: ${statementFile}`);
  if (!checksummed.includes(statementSignatureFile)) {
    throw new Error(`发布声明签名未进清单: ${statementSignatureFile}`);
  }
  return { assets: [...required, ...hashed, statementFile], sums: parseSums(actual), statement };
}

export function main(argv = process.argv.slice(2), env = process.env) {
  const options = parseArgs(argv);
  const publicKey = env.LANCHAT_UPDATE_PUBLIC_KEY;
  if (!publicKey) throw new Error('LANCHAT_UPDATE_PUBLIC_KEY is not set');
  const version = env.RELEASE_VERSION;
  if (!version) throw new Error('RELEASE_VERSION is not set');
  const result = verifyReleaseAssets({ ...options, publicKey, version, tag: env.RELEASE_TAG });
  process.stdout.write(`验签通过：${result.assets.length} 个资产（${options.edition}）\n`);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    main();
  } catch (error) {
    process.stderr.write(`资产验签失败: ${error.message}\n`);
    process.exit(1);
  }
}
