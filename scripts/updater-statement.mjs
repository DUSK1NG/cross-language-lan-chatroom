#!/usr/bin/env node
// Signed release statement: the authoritative description of one release.
//
// The updater manifest (`latest-<edition>.json`) is never signed as a document — only the
// installer's *bytes* are. That leaves the manifest's `version` field unprotected: whoever can
// write the manifest can announce an arbitrary version while pointing at a legitimately signed
// older installer. The statement closes that hole by binding version, installer name, size and
// SHA-256 together under one minisign signature produced with the edition's updater key.
//
// `key_id` is not a human label: it is the 8-byte minisign key id of the signing key, in hex.
// That makes key selection a pure function of the public keys a client already embeds, so a
// rotation needs no extra configuration file and no lookup table that could drift.
//
// The statement is a flat object with a fixed field set. Clients reject unknown or missing
// fields, so a future field addition is a schema bump, not a silent extension.

/** Field order is part of the format: clients serialise nothing, but humans diff this file. */
export const STATEMENT_FIELDS = [
  'schema',
  'edition',
  'target',
  'version',
  'installer',
  'sha256',
  'size',
  'min_supported',
  'floor',
  'key_id',
  'issued_at',
  'expires_at'
];

export const STATEMENT_SCHEMA = 1;

export const TARGETS = {
  lan: 'windows-x86_64-lan',
  online: 'windows-x86_64-online'
};

export const INSTALLERS = {
  lan: 'LANChat-Setup-x64.exe',
  online: 'LANChat-Online-Setup-x64.exe'
};

const VERSION = /^(0|[1-9]\d{0,8})\.(0|[1-9]\d{0,8})\.(0|[1-9]\d{0,8})$/;
const TIMESTAMP = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2}):(\d{2})Z$/;
const KEY_ID = /^[0-9a-f]{16}$/;

/** `X.Y.Z` -> [X, Y, Z]; throws on anything else, including `v` prefixes and build metadata. */
export function parseVersion(value) {
  if (typeof value !== 'string') throw new Error(`版本号必须是字符串，实际为 ${typeof value}`);
  const match = VERSION.exec(value);
  if (!match) throw new Error(`版本号必须是 X.Y.Z，实际为 ${value}`);
  return [Number(match[1]), Number(match[2]), Number(match[3])];
}

/** Numeric semver comparison limited to X.Y.Z, which is the only shape the pipeline emits. */
export function compareVersions(left, right) {
  const a = parseVersion(left);
  const b = parseVersion(right);
  for (let index = 0; index < 3; index += 1) {
    if (a[index] !== b[index]) return a[index] < b[index] ? -1 : 1;
  }
  return 0;
}

/** RFC 3339 with a literal `Z`; the pipeline never emits offsets. */
export function isValidTimestamp(value) {
  if (typeof value !== 'string') return false;
  const match = TIMESTAMP.exec(value);
  if (!match) return false;
  const [, year, month, day, hour, minute, second] = match.map(Number);
  if (month < 1 || month > 12 || day < 1 || day > 31) return false;
  if (hour > 23 || minute > 59 || second > 59) return false;
  const date = new Date(Date.UTC(year, month - 1, day, hour, minute, second));
  return date.getUTCFullYear() === year
    && date.getUTCMonth() === month - 1
    && date.getUTCDate() === day;
}

export function isValidKeyId(value) {
  return typeof value === 'string' && KEY_ID.test(value);
}

/**
 * Derives the minisign key id from an updater public key.
 *
 * Accepts any of the forms an updater public key travels in: the raw `.pub` text
 * (`untrusted comment: ...` plus one base64 line), that text base64-encoded, or the bare base64
 * payload. The key id is bytes 2..10 of the decoded 42-byte public key: 2 algorithm bytes, then
 * the 8-byte id. `minisign-verify` uses the same slice, and compares ids before verifying.
 */
export function keyIdFromPublicKey(value) {
  if (typeof value !== 'string' || !value.trim()) throw new Error('公钥为空');
  const payload = publicKeyPayload(value.trim());
  const bytes = Buffer.from(payload, 'base64');
  if (bytes.length !== 42) throw new Error(`minisign 公钥应为 42 字节，实际 ${bytes.length}`);
  return bytes.subarray(2, 10).toString('hex');
}

/** Resolves any supported public-key encoding to the bare 42-byte base64 payload. */
function publicKeyPayload(value, depth = 0) {
  if (depth > 2) throw new Error('公钥编码层数过深');
  if (value.includes('\n')) {
    const lines = value.split('\n').map((line) => line.trim()).filter(Boolean);
    return publicKeyPayload(lines.at(-1), depth + 1);
  }
  if (!/^[A-Za-z0-9+/]+={0,2}$/.test(value)) throw new Error('公钥不是合法的 base64');
  const decoded = Buffer.from(value, 'base64');
  if (decoded.length === 42) return value;
  // A base64-wrapped `.pub` file: the decoded text has the comment line, so unwrap once more.
  const text = decoded.toString('utf8');
  if (text.includes('\n')) return publicKeyPayload(text, depth + 1);
  throw new Error(`公钥解码后为 ${decoded.length} 字节，既不是 42 字节公钥，也不是 .pub 文本`);
}

/** `release-lan.json`, or `release-lan-rc.json` for a rehearsal tag. */
export function statementName(edition, tag) {
  if (!['lan', 'online'].includes(edition)) throw new Error(`未知版别 ${edition}`);
  return `release-${edition}${/-rc\.[1-9]\d*$/.test(tag ?? '') ? '-rc' : ''}.json`;
}

/** Manifest name for the same tag; kept next to `statementName` so they cannot drift. */
export function manifestName(edition, tag) {
  if (!['lan', 'online'].includes(edition)) throw new Error(`未知版别 ${edition}`);
  return `latest-${edition}${/-rc\.[1-9]\d*$/.test(tag ?? '') ? '-rc' : ''}.json`;
}

/**
 * Builds a statement, rejecting anything inconsistent before it can reach a release.
 *
 * `floor` is the hard anti-rollback bound: a client refuses a statement whose `version` is
 * below it. `min_supported` is the oldest client still allowed to auto-update. Declaring
 * `min_supported` above `floor` would mean "clients older than X can't update, and everyone
 * else may roll back further than X" — almost always a mistake, so it is rejected.
 */
export function buildStatement({
  edition,
  version,
  installer,
  sha256,
  size,
  minSupported,
  floor,
  keyId,
  issuedAt,
  expiresAt
}) {
  if (!['lan', 'online'].includes(edition)) throw new Error(`未知版别 ${edition}`);
  parseVersion(version);
  if (installer !== INSTALLERS[edition]) {
    throw new Error(`安装器名 ${installer} 与 ${edition} 版期望的 ${INSTALLERS[edition]} 不一致`);
  }
  if (typeof sha256 !== 'string' || !/^[0-9a-f]{64}$/.test(sha256)) {
    throw new Error('sha256 必须是 64 位小写十六进制');
  }
  if (!Number.isSafeInteger(size) || size <= 0) throw new Error('size 必须是正整数');
  parseVersion(minSupported);
  parseVersion(floor);
  if (compareVersions(minSupported, floor) > 0) {
    throw new Error(`min_supported ${minSupported} 不能高于 floor ${floor}`);
  }
  if (compareVersions(floor, version) > 0) {
    throw new Error(`floor ${floor} 不能高于声明版本 ${version}`);
  }
  if (!isValidKeyId(keyId)) throw new Error(`key_id 必须是 16 位小写十六进制，实际为 ${keyId}`);
  if (!isValidTimestamp(issuedAt)) throw new Error(`issued_at 不是合法的 UTC 时间: ${issuedAt}`);
  if (!isValidTimestamp(expiresAt)) throw new Error(`expires_at 不是合法的 UTC 时间: ${expiresAt}`);
  if (Date.parse(expiresAt) <= Date.parse(issuedAt)) {
    throw new Error('expires_at 必须晚于 issued_at');
  }
  const statement = {
    schema: STATEMENT_SCHEMA,
    edition,
    target: TARGETS[edition],
    version,
    installer,
    sha256,
    size,
    min_supported: minSupported,
    floor,
    key_id: keyId,
    issued_at: issuedAt,
    expires_at: expiresAt
  };
  // Re-read the object: this catches a field accidentally added to the literal above.
  assertStatementShape(statement);
  return statement;
}

/** Rejects unknown, missing or mistyped fields in the fixed order. */
export function assertStatementShape(statement) {
  if (statement === null || typeof statement !== 'object' || Array.isArray(statement)) {
    throw new Error('声明必须是 JSON 对象');
  }
  const actual = Object.keys(statement);
  const missing = STATEMENT_FIELDS.filter((field) => !actual.includes(field));
  if (missing.length) throw new Error(`声明缺少字段: ${missing.join(', ')}`);
  const unknown = actual.filter((field) => !STATEMENT_FIELDS.includes(field));
  if (unknown.length) throw new Error(`声明含未知字段: ${unknown.join(', ')}`);
  if (actual.join(',') !== STATEMENT_FIELDS.join(',')) {
    throw new Error(`声明字段顺序必须是 ${STATEMENT_FIELDS.join(', ')}`);
  }
  if (statement.schema !== STATEMENT_SCHEMA) {
    throw new Error(`声明 schema 必须是 ${STATEMENT_SCHEMA}，实际为 ${statement.schema}`);
  }
  if (typeof statement.size !== 'number' || !Number.isSafeInteger(statement.size)) {
    throw new Error('声明 size 必须是整数');
  }
  for (const field of ['edition', 'target', 'version', 'installer', 'sha256', 'min_supported', 'floor', 'key_id', 'issued_at', 'expires_at']) {
    if (typeof statement[field] !== 'string') throw new Error(`声明字段 ${field} 必须是字符串`);
  }
  return statement;
}

/**
 * Cross-checks a statement against what the pipeline actually built.
 *
 * Every value in `expected` is derived from bytes on disk, never from another document, so a
 * mistake in one artifact cannot be laundered through another.
 */
export function validateStatement(statement, expected) {
  assertStatementShape(statement);
  const { edition, version, size, sha256, installerName } = expected;
  if (statement.edition !== edition) {
    throw new Error(`声明 edition ${statement.edition} 与 ${edition} 不一致`);
  }
  if (statement.target !== TARGETS[edition]) {
    throw new Error(`声明 target ${statement.target} 与 ${TARGETS[edition]} 不一致`);
  }
  if (statement.installer !== INSTALLERS[edition]) {
    throw new Error(`声明 installer ${statement.installer} 与 ${INSTALLERS[edition]} 不一致`);
  }
  if (installerName !== undefined && statement.installer !== installerName) {
    throw new Error(`声明 installer ${statement.installer} 与清单指向的 ${installerName} 不一致`);
  }
  if (version !== undefined && statement.version !== version) {
    throw new Error(`声明版本 ${statement.version} 与期望 ${version} 不一致`);
  }
  if (size !== undefined && statement.size !== size) {
    throw new Error(`声明 size ${statement.size} 与安装器实际大小 ${size} 不一致`);
  }
  if (sha256 !== undefined && statement.sha256 !== sha256) {
    throw new Error('声明 sha256 与安装器实际摘要不一致');
  }
  parseVersion(statement.min_supported);
  parseVersion(statement.floor);
  if (compareVersions(statement.min_supported, statement.floor) > 0) {
    throw new Error(`min_supported ${statement.min_supported} 高于 floor ${statement.floor}`);
  }
  if (compareVersions(statement.floor, statement.version) > 0) {
    throw new Error(`floor ${statement.floor} 高于声明版本 ${statement.version}`);
  }
  if (!isValidKeyId(statement.key_id)) {
    throw new Error(`声明 key_id 不是 16 位小写十六进制: ${statement.key_id}`);
  }
  if (!isValidTimestamp(statement.issued_at) || !isValidTimestamp(statement.expires_at)) {
    throw new Error('声明时间戳格式无效');
  }
  if (Date.parse(statement.expires_at) <= Date.parse(statement.issued_at)) {
    throw new Error('声明 expires_at 不晚于 issued_at');
  }
  return statement;
}

/** Parses a statement read from disk, then validates it. */
export function readStatement(text, expected) {
  let parsed;
  try {
    parsed = JSON.parse(text);
  } catch (error) {
    throw new Error(`声明不是合法 JSON: ${error.message}`);
  }
  return validateStatement(parsed, expected);
}

/**
 * Default statement lifetime in days; overridable through LANCHAT_STATEMENT_DAYS. Clients reject an
 * expired statement, so the newest release must be followed by another release (or a re-issued
 * statement) before this many days pass.
 */
export const DEFAULT_STATEMENT_DAYS = 180;

export function statementWindow(now, days) {
  if (!Number.isSafeInteger(days) || days <= 0) throw new Error('有效期必须是正整数天');
  const issued = now instanceof Date ? now : new Date(now);
  if (Number.isNaN(issued.getTime())) throw new Error('statementWindow 需要合法的起始时间');
  const expires = new Date(issued.getTime() + days * 24 * 60 * 60 * 1000);
  return {
    issuedAt: issued.toISOString().replace(/\.\d{3}Z$/, 'Z'),
    expiresAt: expires.toISOString().replace(/\.\d{3}Z$/, 'Z')
  };
}
