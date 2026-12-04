package dev.dusk1ng.lanchat;

import java.io.File;
import java.io.FileInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.net.URI;
import java.nio.charset.StandardCharsets;
import java.security.SignatureException;
import java.util.function.LongConsumer;

/**
 * Looks for a newer release and downloads it, from GitHub or the mirror. The downloaded APK is only
 * handed back after the minisign signature has verified under the key built into the app and the
 * version in that signature is the version the manifest announced.
 */
final class UpdateController {
    static final String CHANNEL =
            "https://github.com/DUSK1NG/cross-language-lan-chatroom/releases/latest/download/latest-android.json";
    static final String APK_FILE = "LANChat-update.apk";
    private static final int MAX_MANIFEST_BYTES = 64 * 1024;

    /** The network, kept apart so the flow can be tested without one. */
    interface Http {
        byte[] getBytes(URI uri, int maxBytes) throws IOException;

        void download(URI uri, File target, long maxBytes, LongConsumer progress) throws IOException;
    }

    /** A newer release and where to fetch it from. */
    record Available(UpdateManifest.Release release, UpdateSource source, URI downloadUri) {}

    private final Http http;
    private final String publicKey;
    private final String currentVersion;
    private final String mirrorPrefix;

    /**
     * @param publicKey      the updater public key built into this app; empty when the build has none
     * @param currentVersion this build's release version, e.g. {@code 1.4.7}
     * @param mirrorPrefix   an explicit mirror prefix, or null for the default
     */
    UpdateController(Http http, String publicKey, String currentVersion, String mirrorPrefix) {
        this.http = http;
        this.publicKey = publicKey == null ? "" : publicKey.strip();
        this.currentVersion = currentVersion;
        this.mirrorPrefix = mirrorPrefix;
    }

    /** Returns the newer release, or null when this build is current. */
    Available check(UpdateSource source) throws IOException {
        if (publicKey.isEmpty()) throw new IOException("当前构建未配置签名更新公钥");
        UpdateMirror.Prefix prefix = UpdateMirror.Prefix.of(mirrorPrefix);
        URI endpoint = UpdateMirror.manifestEndpoint(source, URI.create(CHANNEL), prefix);
        byte[] body = http.getBytes(endpoint, MAX_MANIFEST_BYTES);
        UpdateManifest.Release release = UpdateManifest.parse(new String(body, StandardCharsets.UTF_8));
        if (!UpdateManifest.isNewer(release.version(), currentVersion)) return null;
        URI download = UpdateMirror.downloadUri(source, release.url(), release.mirrorUrl(), prefix);
        return new Available(release, source, download);
    }

    /**
     * Downloads the APK into {@code directory} and verifies it. On any failure nothing is left in
     * the directory, so there is never an unverified package to install.
     */
    File download(Available update, File directory, LongConsumer progress) throws IOException {
        Minisign.PublicKey key;
        Minisign.Signature signature;
        try {
            key = Minisign.PublicKey.parse(publicKey);
            signature = Minisign.Signature.parse(update.release().signature());
        } catch (SignatureException error) {
            throw new IOException("签名验证失败：" + error.getMessage(), error);
        }
        if (!directory.isDirectory() && !directory.mkdirs()) throw new IOException("无法创建更新下载目录");
        File part = new File(directory, APK_FILE + ".part");
        File apk = new File(directory, APK_FILE);
        discard(part, apk);
        try {
            long size = update.release().size();
            http.download(update.downloadUri(), part, size, progress);
            if (part.length() != size) throw new IOException("安装包大小与清单不一致");
            String signedVersion;
            try (InputStream input = new FileInputStream(part)) {
                signedVersion = Minisign.verify(key, signature, input);
            } catch (SignatureException error) {
                throw new IOException("签名验证失败：" + error.getMessage(), error);
            }
            if (!update.release().version().equals(signedVersion)) {
                throw new IOException("签名里的版本与清单不一致，已拒绝这个安装包");
            }
            if (!part.renameTo(apk)) throw new IOException("无法保存已验证的安装包");
            return apk;
        } catch (IOException | RuntimeException error) {
            discard(part, apk);
            throw error;
        }
    }

    private static void discard(File... files) {
        for (File file : files) {
            if (file.exists() && !file.delete()) file.deleteOnExit();
        }
    }
}
