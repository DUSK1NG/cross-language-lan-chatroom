#!/usr/bin/env node
// Signs a release asset with the pinned Tauri CLI.
//
// The version is bound into the signature's trusted comment (`version:1.4.1`), so a signature
// produced for one release cannot be replayed for another. The verifier checks that binding.
import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync, statSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));

export function parseArgs(argv) {
  const known = new Set(['file', 'version', 'edition']);
  const options = {};
  for (let index = 0; index < argv.length; index += 1) {
    const flag = argv[index];
    const value = argv[index + 1];
    if (!flag.startsWith('--')) throw new Error(`unexpected argument: ${flag}`);
    const name = flag.slice(2);
    if (!known.has(name)) throw new Error(`unexpected argument: ${flag}`);
    if (value === undefined) throw new Error(`${flag} needs a value`);
    options[name] = value;
    index += 1;
  }
  const { file, version, edition } = options;
  if (!file) throw new Error('--file is required');
  if (!version) throw new Error('--version is required');
  if (!edition) throw new Error('--edition is required');
  if (edition !== 'lan' && edition !== 'online') {
    throw new Error(`--edition must be lan or online, got ${edition}`);
  }
  if (!/^\d+\.\d+\.\d+$/.test(version)) {
    throw new Error(`--version must be X.Y.Z, got ${version}`);
  }
  return { file: resolve(file), version, edition };
}

/** Both editions share one signer binary; only the key in the environment differs. */
export function privateKeyEnv(edition) {
  return edition === 'lan' ? 'RELEASE_LAN_PRIVATE_KEY_PATH' : 'RELEASE_ONLINE_PRIVATE_KEY_PATH';
}

export function signerPath() {
  return resolve(here, 'node_modules', '@tauri-apps', 'cli', 'tauri.js');
}

/** Build the child environment: drop the value-form key so only the path form reaches the CLI. */
export function signerEnv(env, keyPath) {
  const child = { ...env };
  // tauri's CLI rejects `--private-key` together with `--private-key-path`. Workflows export the
  // key value as TAURI_SIGNING_PRIVATE_KEY for the wrapper; the CLI must only see the path.
  delete child.TAURI_SIGNING_PRIVATE_KEY;
  child.TAURI_SIGNING_PRIVATE_KEY_PATH = keyPath;
  child.TAURI_SIGNING_PRIVATE_KEY_PASSWORD = env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD ?? '';
  return child;
}

export function sign({ file, version, edition }, env = process.env) {
  if (!existsSync(file)) throw new Error(`asset not found: ${file}`);
  if (statSync(file).isDirectory()) throw new Error(`asset is a directory: ${file}`);
  const keyVariable = privateKeyEnv(edition);
  const keyPath = env[keyVariable];
  if (!keyPath) throw new Error(`${keyVariable} is not set`);
  if (!existsSync(keyPath)) throw new Error(`private key not found: ${keyPath}`);

  const signature = `${file}.sig`;
  execFileSync(process.execPath, [signerPath(), 'signer', 'sign', file, '--app-version', version], {
    env: signerEnv(env, keyPath),
    stdio: ['ignore', 'pipe', 'pipe']
  });
  if (!existsSync(signature)) throw new Error(`signer did not produce ${signature}`);
  return { signature, signatureBase64: readFileSync(signature, 'utf8').trim() };
}

export function main(argv = process.argv.slice(2), env = process.env) {
  const options = parseArgs(argv);
  const { signature } = sign(options, env);
  process.stdout.write(`${signature}\n`);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    main();
  } catch (error) {
    process.stderr.write(`sign failed: ${error.message}\n`);
    process.exit(1);
  }
}
