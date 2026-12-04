#!/usr/bin/env node
// Writes SHA256SUMS from the release directory, so the checksum step and the verifier cannot drift.
//
// The manifest file names differ for RC tags (`latest-<edition>-rc.json`), so they are derived
// from the tag instead of being hard-coded in the workflow.
import { createHash } from 'node:crypto';
import { readFileSync, statSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { androidManifestName } from './updater-manifest.mjs';

/** Checksummed in this order, matching `buildSums` in verify-release-assets.mjs. */
export function checksumNames(tag) {
  const suffix = /-rc\.[1-9]\d*$/.test(tag ?? '') ? '-rc' : '';
  return [
    'LANChat-Android-arm64.apk',
    // The Online key signs the APK for the in-app updater; the manifest announces it.
    'LANChat-Android-arm64.apk.sig',
    'LANChat-Desktop-Windows-x64.zip',
    'LANChat-Online-Setup-x64.exe',
    'LANChat-Online-Setup-x64.exe.sig',
    'LANChat-Online-Windows-x64.zip',
    'LANChat-Setup-x64.exe',
    'LANChat-Setup-x64.exe.sig',
    'lan-chat-backup-linux-x86_64',
    'lan-chat-server-linux-x86_64',
    androidManifestName(tag),
    `latest-lan${suffix}.json`,
    `latest-online${suffix}.json`,
    // The signed release statements are what clients trust for version/floor, so they must be
    // covered by the signed checksum manifest like every other published document.
    `release-lan${suffix}.json`,
    `release-lan${suffix}.json.sig`,
    `release-online${suffix}.json`,
    `release-online${suffix}.json.sig`
  ];
}

/** `sha256sum`-compatible listing; byte-identical to the Rust verifier's recomputation. */
export function createSums(directory, tag) {
  return checksumNames(tag)
    .map((name) => {
      const digest = createHash('sha256')
        .update(readFileSync(join(directory, name)))
        .digest('hex');
      return `${digest}  ${name}`;
    })
    .join('\n')
    .concat('\n');
}

export function main(argv = process.argv.slice(2)) {
  const [directory, tag] = argv;
  if (!directory || !tag) throw new Error('用法: node scripts/write-checksums.mjs <发布目录> <tag>');
  const text = createSums(resolve(directory), tag);
  writeFileSync(join(resolve(directory), 'SHA256SUMS'), text);
  process.stdout.write(text);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    main();
  } catch (error) {
    process.stderr.write(`生成 SHA256SUMS 失败: ${error.message}\n`);
    process.exit(1);
  }
}
