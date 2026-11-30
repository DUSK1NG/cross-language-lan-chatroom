// Static checks over the release workflow.
//
// These read the YAML as text on purpose: the point is to catch configuration drift (a job that
// gains access to both editions' keys, a job that inherits secrets) before GitHub ever runs it.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { describe, it } from 'node:test';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..', '..');
const workflowPath = join(root, '.github', 'workflows', 'release.yml');
const workflow = readFileSync(workflowPath, 'utf8');

/** Split the workflow into top-level jobs so a check can be scoped to one job. */
function job(name) {
  const lines = workflow.split(/\r?\n/);
  const start = lines.findIndex((line) => line === `  ${name}:`);
  assert.notEqual(start, -1, `job ${name} not found`);
  const body = [];
  for (const line of lines.slice(start + 1)) {
    if (/^ {2}[A-Za-z0-9_-]+:$/.test(line)) break;
    body.push(line);
  }
  return body.join('\n');
}

describe('release workflow edition isolation', () => {
  it('gives the desktop matrix job a per-edition Environment', () => {
    const desktop = job('desktop');
    assert.match(
      desktop,
      /environment: \$\{\{ matrix\.environment \}\}/,
      'the desktop job must resolve its Environment from the matrix entry'
    );
    // LAN keeps the original `release` Environment (its key cannot be copied out of GitHub);
    // Online has its own. They must stay distinct or one job would see both keys.
    assert.match(desktop, /edition: lan\s+environment: release\s/);
    assert.match(desktop, /edition: online\s+environment: release-online\s/);
  });

  it('never names the online key or legacy combined signing variables outside the online job', () => {
    for (const banned of [
      'LANCHAT_ONLINE_UPDATER_PRIVATE_KEY',
      'LANCHAT_ONLINE_UPDATER_PRIVATE_KEY_PASSWORD',
      'LAN_SIGNING_KEY',
      'ONLINE_SIGNING_KEY'
    ]) {
      assert.ok(
        !workflow.includes(banned),
        `${banned} must not appear: the online edition owns a generic UPDATER_PRIVATE_KEY in release-online`
      );
    }
  });

  it('only lets the LAN legs fall back to the original LAN secret names', () => {
    const online = job('sign-sums-online');
    assert.ok(
      !online.includes('LANCHAT_UPDATER_PRIVATE_KEY'),
      'the online checksum job must not name the LAN key'
    );
    assert.match(job('sign-sums-lan'), /secrets\.LANCHAT_UPDATER_PRIVATE_KEY\b/);
  });

  it('signs through the generic secret names first', () => {
    const desktop = job('desktop');
    assert.match(desktop, /secrets\.UPDATER_PRIVATE_KEY\b/);
    assert.match(desktop, /secrets\.UPDATER_PRIVATE_KEY_PASSWORD\b/);
  });

  it('writes the signing key to a file because sign.mjs reads a path, not a value', () => {
    assert.ok(
      !workflow.includes('UPDATER_PRIVATE_KEY_PATH'),
      'a secret named *_KEY_PATH cannot exist on the runner; the key must be materialised from its value'
    );
    assert.match(job('desktop'), /updater-signing\.key/);
    assert.match(job('sign-sums-lan'), /updater-signing\.key/);
    assert.match(job('sign-sums-online'), /updater-signing\.key/);
  });

  it('never inherits secrets wholesale', () => {
    assert.ok(!workflow.includes('secrets: inherit'), 'secrets: inherit defeats Environment isolation');
  });

  it('keeps the publish job free of signing keys', () => {
    const draft = job('draft');
    assert.match(draft, /environment: release-publish/);
    assert.ok(!draft.includes('UPDATER_PRIVATE_KEY'), 'the publishing job must not hold a signing key');
    assert.ok(!draft.includes('SIGNING_KEY'), 'the publishing job must not hold a signing key');
  });

  it('installs the pinned signer before signing desktop assets', () => {
    const desktop = job('desktop');
    const installIndex = desktop.indexOf('pnpm --dir tools/release-signing install --frozen-lockfile');
    const signIndex = desktop.indexOf('node tools/release-signing/sign.mjs');
    assert.notEqual(installIndex, -1, 'the desktop job must install tools/release-signing');
    assert.notEqual(signIndex, -1, 'the desktop job must sign with tools/release-signing');
    assert.ok(installIndex < signIndex, 'the signer must be installed before it is invoked');
    assert.match(
      desktop,
      /@tauri-apps\/cli\/tauri\.js/,
      'the install step must prove the pinned signer actually landed'
    );
  });

  it('pins the pnpm version the release jobs install with', () => {
    // pnpm/action-setup reads packageManager from the file it is pointed at. Without it every
    // sign-sums job fails before it can sign anything.
    const pkg = JSON.parse(readFileSync(join(root, 'tools', 'release-signing', 'package.json'), 'utf8'));
    assert.match(pkg.packageManager ?? '', /^pnpm@\d+\.\d+\.\d+$/);
  });

  it('gives the android job its own Environment', () => {
    assert.match(job('android'), /environment: release-android/);
  });

  it('pins every action to a full commit SHA', () => {
    const uses = [...workflow.matchAll(/^\s*(?:-\s*)?uses:\s*(\S+)/gm)].map((match) => match[1]);
    assert.ok(uses.length > 0, 'expected at least one uses:');
    for (const action of uses) {
      const digest = action.split('@')[1];
      assert.ok(digest, `${action} has no ref`);
      assert.match(
        digest,
        /^[0-9a-f]{40}$/,
        `${action} must pin a full 40-character commit SHA, not a tag`
      );
    }
  });

  it('serialises release runs for the same tag instead of cancelling them', () => {
    assert.match(workflow, /concurrency:\s*\n\s+group: release-\$\{\{ github\.ref \}\}/);
    assert.match(workflow, /cancel-in-progress: false/);
  });

  it('generates checksums without any signing key', () => {
    const checksums = job('checksums');
    assert.ok(!checksums.includes('UPDATER_PRIVATE_KEY'), 'the checksums job must not hold a key');
    assert.match(checksums, /write-checksums\.mjs/);
    // The checksum script lives in the repo, so the job must checkout before running it.
    const checkoutIndex = checksums.indexOf('actions/checkout');
    const scriptIndex = checksums.indexOf('write-checksums.mjs');
    assert.ok(checkoutIndex !== -1 && checkoutIndex < scriptIndex, 'checkout must precede the checksum script');
  });

  it('generates the checksum manifest from the shared script', () => {
    // The checksum step and the verifier used to keep separate asset lists and disagreed, which
    // only surfaced in the draft job after every build had succeeded.
    const checksums = job('checksums');
    assert.match(checksums, /node scripts\/write-checksums\.mjs/);
    assert.match(checksums, /RELEASE_TAG/);
  });

  it('signs the checksum manifest in one job per edition', () => {
    const lan = job('sign-sums-lan');
    const online = job('sign-sums-online');
    assert.match(lan, /environment: release\r?\n/);
    assert.match(online, /environment: release-online/);
    // Each job may only see its own edition's key path.
    assert.match(lan, /RELEASE_LAN_PRIVATE_KEY_PATH/);
    assert.ok(!lan.includes('RELEASE_ONLINE_PRIVATE_KEY_PATH'), 'lan job must not name the online key');
    assert.match(online, /RELEASE_ONLINE_PRIVATE_KEY_PATH/);
    assert.ok(!online.includes('RELEASE_LAN_PRIVATE_KEY_PATH'), 'online job must not name the lan key');
  });

  it('makes the draft wait for both checksum signatures', () => {
    assert.match(
      job('draft'),
      /needs: \[validate, desktop, android, checksums, sign-sums-lan, sign-sums-online\]/
    );
  });

  it('verifies assets before creating the draft', () => {
    const draft = job('draft');
    const verify = draft.indexOf('verify-release-assets.mjs');
    const create = draft.indexOf('create-release.mjs');
    assert.ok(verify !== -1, 'the draft job must run the asset verifier');
    assert.ok(create !== -1, 'the draft job must create the release through the script');
    assert.ok(verify < create, 'verification must run before the release is created');
  });

  it('passes both public keys to the draft job so it can verify assets', () => {
    const draft = job('draft');
    assert.match(draft, /vars\.LANCHAT_UPDATER_PUBLIC_KEY/);
    assert.match(draft, /vars\.LANCHAT_ONLINE_UPDATER_PUBLIC_KEY/);
    assert.match(draft, /LANCHAT_UPDATE_PUBLIC_KEY = \$env:LANCHAT_UPDATER_PUBLIC_KEY/);
    assert.match(draft, /LANCHAT_UPDATE_PUBLIC_KEY = \$env:LANCHAT_ONLINE_UPDATER_PUBLIC_KEY/);
  });

  it('pins the Android certificate instead of trusting the APK signature alone', () => {
    const android = job('android');
    assert.match(android, /LANCHAT_ANDROID_CERT_SHA256/);
    assert.match(android, /verify-android-certificate\.sh/);
    assert.match(android, /test -n "\$LANCHAT_ANDROID_CERT_SHA256"/);
  });

  it('checksums everything the linux job and signing jobs produce', async () => {
    const linux = job('linux-server');
    assert.match(linux, /cargo build --locked --release -p lan-chat-server/);
    assert.match(linux, /lan-chat-server-linux-x86_64/);
    assert.match(job('checksums'), /linux-server/);
    const { checksumNames } = await import('../write-checksums.mjs');
    const names = checksumNames('v1.4.1');
    assert.ok(names.includes('lan-chat-server-linux-x86_64'));
    assert.ok(names.includes('lan-chat-backup-linux-x86_64'));
    assert.ok(names.includes('LANChat-Android-arm64.apk'));
  });
});
