// Pure pieces of the updater manifest: the notes shown to users and the official and mirror
// download links. `make-updater-manifest.mjs` reads files and runs PowerShell; this module only
// turns values into values, so it can be tested without a release directory.

export const REPOSITORY = 'DUSK1NG/cross-language-lan-chatroom';

/** Prefix mirror: `<prefix><official https URL>`. Override with `LETSCHAT_MIRROR_PREFIX`. */
export const DEFAULT_MIRROR_PREFIX = 'https://dl.dusk1ng.dev/';

const PLAIN_SECTION = '更新说明';

export function releaseNotesPath(version) {
  return `docs/release-notes/v${version}.md`;
}

/**
 * The text clients show. A release note may have a section headed `## 更新说明` written for
 * people who do not read code; when it does, only that section ships in the manifest. Older notes
 * without the section ship whole.
 */
export function plainNotes(markdown) {
  const text = markdown.replace(/\r\n/g, '\n').trim();
  if (!text) throw new Error('更新说明为空');
  const lines = text.split('\n');
  const start = lines.findIndex((line) => line.trim() === `## ${PLAIN_SECTION}`);
  if (start === -1) return text;
  const end = lines.findIndex((line, index) => index > start && /^#{1,2}\s/.test(line));
  const section = lines.slice(start + 1, end === -1 ? undefined : end).join('\n').trim();
  if (!section) throw new Error('更新说明为空');
  return section;
}

export function officialDownloadUrl(tag, installer) {
  return `https://github.com/${REPOSITORY}/releases/download/${tag}/${installer}`;
}

export function mirrorUrl(prefix, officialUrl) {
  let parsed;
  try {
    parsed = new URL(prefix);
  } catch {
    throw new Error(`镜像前缀无效: ${prefix}`);
  }
  if (parsed.protocol !== 'https:' || parsed.username || parsed.password || parsed.search || parsed.hash
    || !parsed.pathname.endsWith('/') || !prefix.endsWith('/')) {
    throw new Error(`镜像前缀须为以 / 结尾的 HTTPS 地址: ${prefix}`);
  }
  return `${prefix}${officialUrl}`;
}

export function buildManifest({
  tag, version, edition, installer, signature, size, notes, keyId,
  mirrorPrefix = DEFAULT_MIRROR_PREFIX, now = new Date()
}) {
  if (!/^[A-Za-z0-9+/]+={0,2}$/.test(signature)) throw new Error('安装包签名格式无效');
  if (!/^[0-9a-f]{16}$/.test(keyId)) throw new Error(`key_id 须为 16 位小写十六进制: ${keyId}`);
  const url = officialDownloadUrl(tag, installer);
  return {
    version,
    pub_date: now.toISOString(),
    notes,
    // Which minisign key signed the installer and the statement; clients check it against the key
    // they ship with, so this is information for people and for the release verifier.
    signature_key_id: keyId,
    platforms: {
      [`windows-x86_64-${edition}`]: {
        url,
        mirror_url: mirrorUrl(mirrorPrefix, url),
        signature,
        size
      }
    }
  };
}
