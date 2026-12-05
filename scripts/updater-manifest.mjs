// Pure pieces of the updater manifest: the notes shown to users and the official and mirror
// download links. `make-updater-manifest.mjs` reads files and runs PowerShell; this module only
// turns values into values, so it can be tested without a release directory.

export const REPOSITORY = 'DUSK1NG/LetsChat';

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
  mirrorPrefix = DEFAULT_MIRROR_PREFIX, now = new Date(),
  target = `windows-x86_64-${edition}`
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
      [target]: {
        url,
        mirror_url: mirrorUrl(mirrorPrefix, url),
        signature,
        size
      }
    }
  };
}

export const DESKTOP_INSTALLER = 'LetsChat-Setup-x64.exe';
export const DESKTOP_ZIP = 'LetsChat-Windows-x64.zip';
export const ANDROID_APK = 'LetsChat-Android-arm64.apk';
export const ANDROID_TARGET = 'android-arm64';

/** RC tags publish `latest-android-rc.json`; final releases keep the bare name. */
export function androidManifestName(tag) {
  return /-rc\.[1-9]\d*$/.test(tag ?? '') ? 'latest-android-rc.json' : 'latest-android.json';
}

/**
 * The `version:X.Y.Z` the signer bound into a signature's trusted comment. The signature is the
 * base64-wrapped minisign file the Tauri CLI writes; the trusted comment is covered by the
 * signature, so this value cannot be edited without breaking verification.
 */
export function signedVersion(signature) {
  const text = Buffer.from(String(signature).trim(), 'base64').toString('utf8');
  const comment = text.split('\n').find((line) => line.startsWith('trusted comment: '));
  const version = comment?.split('\t').find((field) => field.startsWith('version:'))?.slice('version:'.length);
  if (!version) throw new Error('签名里没有 version 字段');
  return version;
}

/**
 * `latest-android.json`: the same shape as the desktop manifests, for the APK. The APK is signed
 * with the Online edition's updater key; a signature made for another release is refused here, so
 * a manifest can never announce one version over another version's signed bytes.
 */
export function buildAndroidManifest(inputs) {
  const signed = signedVersion(inputs.signature);
  if (signed !== inputs.version) {
    throw new Error(`APK 签名里的版本 ${signed} 与发布版本 ${inputs.version} 不一致`);
  }
  return buildManifest({ ...inputs, installer: ANDROID_APK, target: ANDROID_TARGET });
}
