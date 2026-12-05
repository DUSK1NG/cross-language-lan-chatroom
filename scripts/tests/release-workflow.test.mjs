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
const workflow = readFileSync(workflowPath, 'utf8').replace(/\r\n/g, '\n');

/** Names of all top-level jobs, in file order. */
function jobNames() {
  const lines = workflow.split('\n');
  const start = lines.findIndex((line) => line === 'jobs:');
  assert.notEqual(start, -1, 'jobs: not found');
  return lines
    .slice(start + 1)
    .map((line) => /^ {2}([A-Za-z0-9_-]+):$/.exec(line))
    .filter(Boolean)
    .map((match) => match[1]);
}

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
  it('gives the desktop signing matrix job a per-edition Environment', () => {
    const signing = job('sign-desktop');
    assert.match(
      signing,
      /environment: \$\{\{ matrix\.environment \}\}/,
      'the desktop signing job must resolve its Environment from the matrix entry'
    );
    // LAN keeps the original `release` Environment (its key cannot be copied out of GitHub);
    // Online has its own. They must stay distinct or one job would see both keys.
    assert.match(signing, /edition: lan\s+environment: release\s/);
    assert.match(signing, /edition: online\s+environment: release-online\s/);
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
    const signing = job('sign-desktop');
    assert.match(signing, /secrets\.UPDATER_PRIVATE_KEY\b/);
    assert.match(signing, /secrets\.UPDATER_PRIVATE_KEY_PASSWORD\b/);
  });

  it('writes the signing key to a file because sign.mjs reads a path, not a value', () => {
    assert.ok(
      !workflow.includes('UPDATER_PRIVATE_KEY_PATH'),
      'a secret named *_KEY_PATH cannot exist on the runner; the key must be materialised from its value'
    );
    assert.match(job('sign-desktop'), /updater-signing\.key/);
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
    const signing = job('sign-desktop');
    const installIndex = signing.indexOf('pnpm --dir tools/release-signing install --frozen-lockfile');
    const signIndex = signing.indexOf('node tools/release-signing/sign.mjs');
    assert.notEqual(installIndex, -1, 'the desktop signing job must install tools/release-signing');
    assert.notEqual(signIndex, -1, 'the desktop signing job must sign with tools/release-signing');
    assert.ok(installIndex < signIndex, 'the signer must be installed before it is invoked');
    assert.match(
      signing,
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
    // A tag push has ref refs/tags/vX and a dispatch has refs/heads/master; only the tag name
    // puts both triggers in one queue.
    assert.match(
      workflow,
      /concurrency:\s*\n\s+group: release-\$\{\{ inputs\.tag \|\| github\.ref_name \}\}/
    );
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

  it('makes the draft wait for the verification and both checksum signatures', () => {
    assert.match(
      job('draft'),
      /needs: \[validate, verify, sign-desktop, android, checksums, sign-sums-lan, sign-sums-online\]/
    );
    assert.match(
      job('verify'),
      /needs: \[validate, sign-desktop, android, checksums, sign-sums-lan, sign-sums-online\]/
    );
  });

  it('verifies assets in a job that precedes the one that creates the draft', () => {
    const verify = job('verify');
    const draft = job('draft');
    assert.match(verify, /verify-release-assets\.mjs/, 'the verify job must run the asset verifier');
    assert.match(draft, /create-release\.mjs/, 'the draft job must create the release through the script');
    assert.ok(!draft.includes('verify-release-assets.mjs'), 'the draft job must not build or run the verifier');
    assert.ok(jobNames().indexOf('verify') < jobNames().indexOf('draft'), 'verify must be listed before draft');
  });

  it('passes both public keys to the verify job so it can verify assets', () => {
    const verify = job('verify');
    assert.match(verify, /vars\.LANCHAT_UPDATER_PUBLIC_KEY/);
    assert.match(verify, /vars\.LANCHAT_ONLINE_UPDATER_PUBLIC_KEY/);
    assert.match(verify, /LANCHAT_UPDATE_PUBLIC_KEY = \$env:LANCHAT_UPDATER_PUBLIC_KEY/);
    assert.match(verify, /LANCHAT_UPDATE_PUBLIC_KEY = \$env:LANCHAT_ONLINE_UPDATER_PUBLIC_KEY/);
    assert.match(verify, /RELEASE_VERSION/);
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
    assert.ok(names.includes('LetsChat-Android-arm64.apk'));
    assert.ok(names.includes('LetsChat-Setup-x64.exe'));
    assert.ok(names.includes('LetsChat-Windows-x64.zip'));
  });
});

describe('release workflow privilege separation', () => {
  it('lets only the draft job write, and never in a job that builds or installs code', () => {
    const writers = jobNames().filter((name) => /contents:\s*write/.test(job(name)));
    assert.deepEqual(writers, ['draft'], 'only the draft job may hold a write-capable token');
    assert.match(workflow, /^permissions:\n {2}contents: read\n/m, 'the workflow default must stay read-only');
    for (const name of jobNames()) {
      const body = job(name);
      if (!/github\.token|GH_TOKEN/.test(body)) continue;
      assert.equal(name, 'draft', `${name} must not receive the repository token`);
    }
    const draft = job('draft');
    for (const banned of ['cargo ', 'pnpm ', 'npm ', 'gradle', 'package-', 'verify-release-assets']) {
      assert.ok(!draft.includes(banned), `the write-capable job must not run \`${banned.trim()}\``);
    }
    // The verifier is compiled from third-party crates, so it lives in a read-only job.
    assert.match(job('verify'), /cargo build --locked -p lan-chat-release-verify/);
    assert.ok(!/GH_TOKEN|github\.token/.test(job('verify')), 'the verify job must not receive the token');
  });

  it('keeps signing keys out of every job that compiles or installs the application', () => {
    const keyed = jobNames().filter((name) => /PRIVATE_KEY/.test(job(name)));
    assert.deepEqual(keyed.sort(), ['sign-desktop', 'sign-sums-lan', 'sign-sums-online']);
    for (const name of keyed) {
      const body = job(name);
      for (const banned of ['cargo ', 'package-', 'pnpm --dir frontend', 'gradle']) {
        assert.ok(!body.includes(banned), `${name} holds a key and must not run \`${banned.trim()}\``);
      }
    }
    const build = job('desktop');
    assert.ok(!build.includes('secrets.'), 'the desktop build job must not read any secret');
    assert.ok(!/^\s+environment:/m.test(build), 'the desktop build job must not resolve an Environment');
    const signing = job('sign-desktop');
    assert.match(signing, /name: desktop-build\b/);
    assert.match(signing, /finally \{\s*Remove-Item -LiteralPath \$keyFile/, 'the key file must go in a finally block');
    assert.ok(!/exit \$LASTEXITCODE/.test(signing.slice(signing.indexOf('try {'))), 'exit would skip cleanup; throw instead');
  });

  it('checks out the release tag without persisted credentials and restores no build cache', () => {
    const checkouts = [...workflow.matchAll(/^ {6}- uses: actions\/checkout@\S+.*\n {8}with:\n((?: {10}.*\n)+)/gm)];
    assert.equal(
      checkouts.length,
      (workflow.match(/actions\/checkout@/g) ?? []).length,
      'every checkout needs a with: block'
    );
    for (const [, withBlock] of checkouts) {
      assert.match(withBlock, /ref: refs\/tags\/\$\{\{ env\.RELEASE_TAG \}\}/, 'a job would run code that is not the tag');
      assert.match(withBlock, /persist-credentials: false/);
    }
    assert.ok(!workflow.includes('rust-cache'), 'release builds must not restore a cache written by CI runs');
  });
});
