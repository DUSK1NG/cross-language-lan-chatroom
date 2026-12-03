import fs from 'node:fs';
import path from 'node:path';

import { checkVersions } from './check-version.mjs';
import { keyIdFromPublicKey } from './updater-statement.mjs';
import {
  ANDROID_APK,
  DEFAULT_MIRROR_PREFIX,
  buildAndroidManifest,
  plainNotes,
  releaseNotesPath
} from './updater-manifest.mjs';

// Writes `latest-android[-rc].json` for the signed APK. The APK is signed with the Online
// edition's updater key by the signing job that already holds it; this script only reads the
// signature that job produced.
const [tag, directory, notesArgument] = process.argv.slice(2);
const release = /^v(\d+\.\d+\.\d+)(-rc\.[1-9]\d*)?$/.exec(tag ?? '');
if (!release || !directory) {
  throw new Error('用法: node scripts/make-android-manifest.mjs vX.Y.Z[-rc.N] <发布目录> [说明文件]');
}
const [, version, candidate] = release;
if (checkVersions() !== version) throw new Error(`标签 ${tag} 与工作区版本不一致`);

const apk = path.join(directory, ANDROID_APK);
const size = fs.statSync(apk).size;
if (size <= 0) throw new Error('APK 为空');
const signature = fs.readFileSync(`${apk}.sig`, 'utf8').trim();

const env = process.env;
const publicKey = env.LANCHAT_ONLINE_UPDATER_PUBLIC_KEY;
if (!publicKey || !publicKey.trim()) {
  throw new Error('缺少 Online 版的更新公钥，无法确定 key_id');
}

const manifest = buildAndroidManifest({
  tag,
  version,
  signature,
  size,
  notes: plainNotes(fs.readFileSync(notesArgument || releaseNotesPath(version), 'utf8')),
  keyId: keyIdFromPublicKey(publicKey),
  mirrorPrefix: env.LETSCHAT_MIRROR_PREFIX?.trim() || DEFAULT_MIRROR_PREFIX
});
const file = path.join(directory, `latest-android${candidate ? '-rc' : ''}.json`);
fs.writeFileSync(file, `${JSON.stringify(manifest, null, 2)}\n`);
console.log(file);
