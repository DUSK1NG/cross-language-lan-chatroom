// Static checks over the CI supply-chain gates and Dependabot configuration.
//
// The point is to catch a gate silently disappearing. A vulnerability scan that stops running looks
// exactly like a scan that finds nothing, so these assertions cover the wiring itself.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { describe, it } from 'node:test';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..', '..');
const ci = readFileSync(join(root, '.github', 'workflows', 'ci.yml'), 'utf8');

function job(name) {
  const lines = ci.split(/\r?\n/);
  const start = lines.findIndex((line) => line === `  ${name}:`);
  assert.notEqual(start, -1, `job ${name} not found`);
  const body = [];
  for (const line of lines.slice(start + 1)) {
    if (/^ {2}[A-Za-z0-9_-]+:$/.test(line)) break;
    body.push(line);
  }
  return body.join('\n');
}

describe('supply chain CI job', () => {
  it('exists with the permissions OSV scanning needs', () => {
    const supply = job('supply-chain');
    assert.match(supply, /name:\s*Supply chain/);
    assert.match(supply, /security-events: write/);
    assert.match(supply, /contents: read/);
  });

  it('audits both Cargo lockfiles', () => {
    const supply = job('supply-chain');
    assert.match(supply, /cargo audit --file Cargo\.lock/);
    assert.match(supply, /android\/transport-rust/);
    assert.match(supply, /cargo-audit/);
  });

  it('audits production frontend dependencies', () => {
    assert.match(job('supply-chain'), /pnpm[^\n]*audit --prod/);
  });

  it('runs the Android build under strict dependency verification', () => {
    // Strict verification belongs to the android job, which has the SDK; the assertion is that the
    // flag exists somewhere in CI rather than silently being dropped.
    assert.match(ci, /--dependency-verification strict/);
    assert.match(job('android'), /--dependency-verification strict/);
  });

  it('runs the OSV scanner pinned to a full commit SHA', () => {
    const supply = job('supply-chain');
    const uses = [...supply.matchAll(/uses:\s*(\S+)/g)].map((match) => match[1]);
    const osv = uses.find((action) => action.includes('osv-scanner-action'));
    assert.ok(osv, 'expected an osv-scanner-action step');
    assert.match(osv.split('@')[1], /^[0-9a-f]{40}$/, 'OSV action must pin a commit SHA');
  });

  it('pins every action in CI to a full commit SHA', () => {
    const uses = [...ci.matchAll(/^\s*(?:-\s*)?uses:\s*(\S+)/gm)].map((match) => match[1]);
    assert.ok(uses.length > 0);
    for (const action of uses) {
      assert.match(action.split('@')[1] ?? '', /^[0-9a-f]{40}$/, `${action} is not SHA-pinned`);
    }
  });
});

describe('dependabot', () => {
  const dependabot = readFileSync(join(root, '.github', 'dependabot.yml'), 'utf8');

  it('covers every ecosystem the repository locks', () => {
    for (const ecosystem of ['cargo', 'npm', 'gradle', 'github-actions']) {
      assert.match(dependabot, new RegExp(`package-ecosystem:\\s*${ecosystem}`), `missing ${ecosystem}`);
    }
  });

  it('watches the Android transport crate and the signing tool', () => {
    assert.match(dependabot, /directory:\s*\/android\/transport-rust/);
    assert.match(dependabot, /directory:\s*\/tools\/release-signing/);
    assert.match(dependabot, /directory:\s*\/frontend/);
  });

  it('schedules every update', () => {
    const schedules = [...dependabot.matchAll(/interval:\s*(\w+)/g)].map((match) => match[1]);
    const entries = [...dependabot.matchAll(/package-ecosystem:/g)];
    assert.equal(schedules.length, entries.length, 'every update entry needs a schedule interval');
    for (const interval of schedules) {
      assert.ok(['daily', 'weekly', 'monthly'].includes(interval), `bad interval ${interval}`);
    }
  });
});
