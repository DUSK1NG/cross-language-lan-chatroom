package dev.dusk1ng.lanchat;

import org.json.JSONException;
import org.json.JSONObject;

import java.io.IOException;
import java.net.URI;
import java.net.URISyntaxException;
import java.util.regex.Pattern;

/** The release manifest {@code latest-android.json}: what the newest release is and where its APK lives. */
final class UpdateManifest {
    static final String PLATFORM = "android-arm64";
    static final String APK_NAME = "LANChat-Android-arm64.apk";
    static final String REBRANDED_APK_NAME = "LetsChat-Android-arm64.apk";
    static final long MAX_APK_BYTES = 128L * 1024 * 1024;

    private static final Pattern VERSION = Pattern.compile("(0|[1-9][0-9]{0,8})\\.(0|[1-9][0-9]{0,8})\\.(0|[1-9][0-9]{0,8})");
    private static final Pattern ANDROID_LEGACY_VERSION = Pattern.compile("0\\.4\\.(0|[1-9][0-9]{0,8})");
    private static final Pattern ANDROID_MODERN_VERSION = Pattern.compile("([2-9]|[1-9][0-9]{1,8})\\.(0|[1-9][0-9]{0,8})\\.(0|[1-9][0-9]{0,8})");
    private static final Pattern BASE64 = Pattern.compile("[A-Za-z0-9+/]{1,4096}={0,2}");

    private UpdateManifest() {}

    /**
     * One release. {@code url} is the official download; {@code mirrorUrl} is the mirror's link for
     * the same file, or null. {@code signature} is the minisign signature of the APK, as the Tauri
     * CLI writes it.
     */
    record Release(String version, String notes, URI url, String mirrorUrl, String signature, long size) {}

    static Release parse(String text) throws IOException {
        try {
            JSONObject manifest = new JSONObject(text);
            String version = manifest.getString("version");
            if (!VERSION.matcher(version).matches()) throw new IOException("清单版本号格式无效");
            JSONObject platform = manifest.getJSONObject("platforms").getJSONObject(PLATFORM);
            URI url = new URI(platform.getString("url"));
            String path = url.getRawPath() == null ? "" : url.getRawPath();
            if (!"https".equals(url.getScheme()) || url.getHost() == null || url.getRawUserInfo() != null
                    || (!path.endsWith("/" + APK_NAME) && !path.endsWith("/" + REBRANDED_APK_NAME))) {
                throw new IOException("清单里的安装包地址不属于本应用");
            }
            long size = platform.getLong("size");
            if (size < 1 || size > MAX_APK_BYTES) throw new IOException("安装包大小超出范围");
            String signature = platform.getString("signature");
            if (!BASE64.matcher(signature).matches()) throw new IOException("清单里的签名格式无效");
            String mirror = platform.has("mirror_url") ? platform.getString("mirror_url") : null;
            return new Release(version, manifest.optString("notes", "").strip(), url, mirror, signature, size);
        } catch (JSONException | URISyntaxException error) {
            throw new IOException("更新清单无效", error);
        }
    }

    /**
     * The release version this build corresponds to:
     * legacy Android 0.4.N ships with release 1.4.N; LetsChat 2.x.y+ uses the unified release version directly.
     */
    static String releaseVersion(String androidVersionName) throws IOException {
        if (androidVersionName == null) {
            throw new IOException("无法识别当前版本 null");
        }
        if (ANDROID_LEGACY_VERSION.matcher(androidVersionName).matches()) {
            return "1.4." + androidVersionName.substring("0.4.".length());
        }
        if (ANDROID_MODERN_VERSION.matcher(androidVersionName).matches()) {
            return androidVersionName;
        }
        throw new IOException("无法识别当前版本 " + androidVersionName);
    }

    static boolean isNewer(String candidate, String current) {
        long[] left = numbers(candidate);
        long[] right = numbers(current);
        for (int i = 0; i < 3; i++) {
            if (left[i] != right[i]) return left[i] > right[i];
        }
        return false;
    }

    private static long[] numbers(String version) {
        String[] parts = version.split("\\.");
        long[] out = new long[3];
        for (int i = 0; i < 3; i++) out[i] = Long.parseLong(parts[i]);
        return out;
    }
}
