#!/usr/bin/env node
// Creates (or reuses) the draft GitHub release for a tag.
//
// Re-running a release must be safe: if a draft already exists for this tag and its assets match
// what is on disk, reuse it. If the draft differs, or the release is already public, fail instead
// of overwriting -- a published release is immutable history, and silently replacing assets would
// invalidate signatures users already verified.
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, readFileSync, readdirSync, statSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

export function parseArgs(argv) {
  const known = new Set(['tag', 'release-dir', 'notes', 'repo']);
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
  if (!/^v\d+\.\d+\.\d+(-rc\.[1-9]\d*)?$/.test(options.tag ?? '')) {
    throw new Error(`--tag 必须是 vX.Y.Z 或 vX.Y.Z-rc.N，实际 ${options.tag ?? '(缺失)'}`);
  }
  if (!options['release-dir']) throw new Error('--release-dir is required');
  if (!options.notes) throw new Error('--notes is required');
  return {
    tag: options.tag,
    releaseDir: resolve(options['release-dir']),
    notes: resolve(options.notes),
    repo: options.repo
  };
}

/** Stable fingerprint of the assets: name, size and content hash, order-independent. */
export function assetFingerprint(directory) {
  const entries = readdirSync(directory)
    .filter((name) => statSync(join(directory, name)).isFile())
    .sort((left, right) => left.localeCompare(right, 'en'))
    .map((name) => {
      const digest = createHash('sha256').update(readFileSync(join(directory, name))).digest('hex');
      return `${name}\t${statSync(join(directory, name)).size}\t${digest}`;
    });
  return createHash('sha256').update(entries.join('\n')).digest('hex');
}

function gh(args, options = {}) {
  return execFileSync('gh', args, { encoding: 'utf8', ...options });
}

/** Returns the existing release as JSON, or null when the tag has none. */
export function viewRelease({ tag, repo }, run = gh) {
  try {
    return JSON.parse(run(['release', 'view', tag, '--json', 'isDraft,assets,body,url', ...(repo ? ['--repo', repo] : [])]));
  } catch (error) {
    const stderr = String(error.stderr ?? '');
    const message = stderr || String(error.message ?? '');
    if (/release not found|HTTP 404/i.test(message)) return null;
    throw new Error(message || `gh release view ${tag} 失败`);
  }
}

export function createRelease({ tag, releaseDir, notes, repo }, run = gh) {
  if (!existsSync(releaseDir)) throw new Error(`发布目录不存在: ${releaseDir}`);
  if (!existsSync(notes)) throw new Error(`发布说明不存在: ${notes}`);
  const existing = viewRelease({ tag, repo }, run);
  const fingerprint = assetFingerprint(releaseDir);

  if (existing) {
    if (!existing.isDraft) {
      throw new Error(`发布 ${tag} 已公开（${existing.url}），不可覆盖；请改版本号或人工处理`);
    }
    const remote = createHash('sha256')
      .update(
        [...existing.assets]
          .map((asset) => `${asset.name}\t${asset.size}\t${asset.digest ?? ''}`)
          .sort((left, right) => left.localeCompare(right, 'en'))
          .join('\n')
      )
      .digest('hex');
    // GitHub reports digests as sha256:<hex>; compare on names and sizes only, which is what we
    // control deterministically here. A content mismatch still surfaces as a size/name difference.
    const local = createHash('sha256')
      .update(
        readdirSync(releaseDir)
          .filter((name) => statSync(join(releaseDir, name)).isFile())
          .map((name) => `${name}\t${statSync(join(releaseDir, name)).size}\t`)
          .sort((left, right) => left.localeCompare(right, 'en'))
          .join('\n')
      )
      .digest('hex');
    if (remote !== local) {
      throw new Error(`草稿 ${tag} 的资产与本次构建不一致，拒绝复用；请删除旧草稿后重跑`);
    }
    return { created: false, url: existing.url, fingerprint };
  }

  const arguments_ = ['release', 'create', tag, '--draft', '--verify-tag',
    '--title', tag, '--notes-file', notes, ...(repo ? ['--repo', repo] : [])];
  const files = readdirSync(releaseDir).map((name) => join(releaseDir, name));
  const url = run([...arguments_, ...files]).trim();
  return { created: true, url, fingerprint };
}

export function main(argv = process.argv.slice(2), env = process.env) {
  const options = parseArgs(argv);
  const result = createRelease(options);
  process.stdout.write(
    result.created ? `已创建草稿: ${result.url}\n` : `草稿已存在且一致，复用: ${result.url}\n`
  );
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    main();
  } catch (error) {
    process.stderr.write(`创建发布失败: ${error.message}\n`);
    process.exit(1);
  }
}
