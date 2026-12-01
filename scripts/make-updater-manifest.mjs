import fs from 'node:fs';
import { createHash } from 'node:crypto';
import path from 'node:path';
import { execFileSync } from 'node:child_process';

import { checkVersions } from './check-version.mjs';
import {
  DEFAULT_STATEMENT_DAYS,
  buildStatement,
  keyIdFromPublicKey,
  statementName,
  statementWindow
} from './updater-statement.mjs';

const [tag, directory, notesFile, edition] = process.argv.slice(2);
const release = /^v(\d+\.\d+\.\d+)(-rc\.[1-9]\d*)?$/.exec(tag ?? '');
if (!release || !directory || !notesFile || !['lan', 'online'].includes(edition)) {
  throw new Error('用法: node scripts/make-updater-manifest.mjs vX.Y.Z[-rc.N] <发布目录> <说明文件> lan|online');
}
const [, version, candidate] = release;
if (checkVersions() !== version) throw new Error(`标签 ${tag} 与工作区版本不一致`);

const installer = edition === 'online' ? 'LANChat-Online-Setup-x64.exe' : 'LANChat-Setup-x64.exe';
const zip = edition === 'online' ? 'LANChat-Online-Windows-x64.zip' : 'LANChat-Desktop-Windows-x64.zip';
const product = edition === 'online' ? 'LAN Chat Online' : 'LAN Chat';
const metadata = JSON.parse(execFileSync('powershell.exe', ['-NoProfile', '-Command',
  '$v = (Get-Item -LiteralPath $env:LANCHAT_INSTALLER_PATH).VersionInfo; @{version=$v.ProductVersion.Trim();product=$v.ProductName.Trim()} | ConvertTo-Json -Compress'
], { encoding: 'utf8', env: { ...process.env, LANCHAT_INSTALLER_PATH: path.resolve(directory, installer) } }));
if (metadata.version !== version || metadata.product !== product) {
  throw new Error(`安装器版本或版别不符，期望 ${product} ${version}，实际 ${metadata.product} ${metadata.version}`);
}
const installerBytes = fs.readFileSync(path.join(directory, installer));
const size = installerBytes.length;
if (size <= 0 || size > 96 * 1024 * 1024 || fs.statSync(path.join(directory, zip)).size <= 0) {
  throw new Error('候选产物大小无效');
}
const signature = fs.readFileSync(path.join(directory, `${installer}.sig`), 'utf8').trim();
if (!/^[A-Za-z0-9+/]+={0,2}$/.test(signature)) throw new Error('安装器签名格式无效');
const notes = fs.readFileSync(notesFile, 'utf8').trim();
if (!notes) throw new Error('发布说明为空');

const manifest = {
  version,
  pub_date: new Date().toISOString(),
  notes,
  platforms: {
    [`windows-x86_64-${edition}`]: {
      url: `https://github.com/DUSK1NG/cross-language-lan-chatroom/releases/download/${tag}/${installer}`,
      signature,
      size
    }
  }
};
const file = path.join(directory, `latest-${edition}${candidate ? '-rc' : ''}.json`);
fs.writeFileSync(file, `${JSON.stringify(manifest, null, 2)}\n`);

// The statement is what clients actually trust. It is written unsigned here and signed by the
// desktop job that already holds this edition's key, so key isolation is unchanged.
//
// `key_id` is derived from the public key this build embeds: the statement can therefore only
// ever claim a key the shipped client already knows, and a rotation needs no extra variable.
const env = process.env;
const publicKey = edition === 'online'
  ? env.LANCHAT_ONLINE_UPDATER_PUBLIC_KEY
  : env.LANCHAT_UPDATER_PUBLIC_KEY;
if (!publicKey || !publicKey.trim()) {
  throw new Error(`缺少 ${edition} 版的更新公钥环境变量，无法确定 key_id`);
}
const keyId = env.LANCHAT_STATEMENT_KEY_ID
  ? env.LANCHAT_STATEMENT_KEY_ID.trim().toLowerCase()
  : keyIdFromPublicKey(publicKey);

// Both bounds default to this release: a floor at the shipped version still blocks downgrades,
// and never raises an existing client's floor by accident. Publish-time overrides are opt-in.
// RC builds are rehearsal artifacts, so they are pinned to their own version and never move a
// user's floor.
const floor = candidate ? version : (env.LANCHAT_STATEMENT_FLOOR?.trim() || version);
const minSupported = candidate ? version : (env.LANCHAT_STATEMENT_MIN_SUPPORTED?.trim() || version);
const days = Number(env.LANCHAT_STATEMENT_DAYS || DEFAULT_STATEMENT_DAYS);
const { issuedAt, expiresAt } = statementWindow(new Date(), days);
const statement = buildStatement({
  edition,
  version,
  installer,
  sha256: createHash('sha256').update(installerBytes).digest('hex'),
  size,
  minSupported,
  floor,
  keyId,
  issuedAt,
  expiresAt
});
const statementFile = path.join(directory, statementName(edition, tag));
fs.writeFileSync(statementFile, `${JSON.stringify(statement, null, 2)}\n`);

console.log(file);
console.log(statementFile);
