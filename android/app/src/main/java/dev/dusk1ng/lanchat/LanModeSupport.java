package dev.dusk1ng.lanchat;

import android.content.Context;
import android.content.SharedPreferences;

import org.json.JSONException;
import org.json.JSONObject;

import java.io.IOException;
import java.net.InetSocketAddress;
import java.net.Socket;
import java.security.GeneralSecurityException;
import java.security.MessageDigest;
import java.security.cert.Certificate;
import java.security.cert.CertificateException;
import java.security.cert.X509Certificate;
import java.util.Locale;
import java.util.concurrent.atomic.AtomicReference;

import javax.net.ssl.SSLContext;
import javax.net.ssl.SSLSocket;
import javax.net.ssl.TrustManager;
import javax.net.ssl.X509TrustManager;

/**
 * Android LAN mode invitation parser ({@code lanchat://join?...}), SHA-256 host certificate
 * pinning, and strict pinned-certificate TLS socket setup (reusing Rust {@code client-core}
 * URI & fingerprint code logic via {@link MlsCryptoBridge}).
 */
final class LanModeSupport {
    private static final String PINS_PREFS = "lan-host-pins";

    record JoinLink(String host, int port, String code, String fingerprint, String name) {
        ChatConnection.Endpoint endpoint() {
            return new ChatConnection.Endpoint(host, port);
        }
    }

    record CertInfo(String sha256, String code) {}

    private LanModeSupport() {}

    static JoinLink parseJoinLink(String uri) throws IOException {
        return parseJoinLink(uri, MlsCryptoBridge.defaultBackend());
    }

    static JoinLink parseJoinLink(String uri, MlsCryptoBridge.Backend backend) throws IOException {
        if (uri == null || uri.trim().isEmpty()) {
            throw new IOException("请粘贴或扫描 lanchat://join 邀请链接");
        }
        try {
            JSONObject obj = new JSONObject(backend.parseJoinUri(uri.trim()));
            return new JoinLink(
                    obj.getString("host"),
                    obj.getInt("port"),
                    obj.getString("code"),
                    obj.getString("fingerprint"),
                    obj.isNull("name") ? "" : obj.optString("name", "")
            );
        } catch (JSONException error) {
            throw new IOException("邀请链接解析结果无效", error);
        }
    }

    static CertInfo certInfo(byte[] der) throws IOException {
        return certInfo(der, MlsCryptoBridge.defaultBackend());
    }

    static CertInfo certInfo(byte[] der, MlsCryptoBridge.Backend backend) throws IOException {
        try {
            JSONObject obj = new JSONObject(backend.certInfo(der));
            return new CertInfo(obj.getString("sha256"), obj.getString("code"));
        } catch (JSONException error) {
            throw new IOException("证书指纹信息无效", error);
        }
    }

    static String hostPinKey(ChatConnection.Endpoint endpoint) {
        return endpoint.host().toLowerCase(Locale.ROOT) + ":" + endpoint.port();
    }

    static String getPinnedSha256(Context context, ChatConnection.Endpoint endpoint) {
        return pinPrefs(context).getString(hostPinKey(endpoint), null);
    }

    static void rememberPin(Context context, ChatConnection.Endpoint endpoint, String sha256) {
        pinPrefs(context).edit().putString(hostPinKey(endpoint), sha256.toLowerCase(Locale.ROOT)).apply();
    }

    static void forgetPin(Context context, ChatConnection.Endpoint endpoint) {
        pinPrefs(context).edit().remove(hostPinKey(endpoint)).apply();
    }

    /**
     * Checks a freshly probed host certificate against any remembered SHA-256 pin and optional
     * 4-digit expected code (from a scanned {@code lanchat://join} QR code).
     *
     * @return {@code true} if the host is already pinned and matches; {@code false} if this is
     *         first contact and requires explicit user confirmation before pinning.
     */
    static boolean verifyPinStatus(Context context, ChatConnection.Endpoint endpoint,
                                   CertInfo actual, String expectedCode) throws IOException {
        if (expectedCode != null && !expectedCode.trim().isEmpty()
                && !expectedCode.trim().equals(actual.code())) {
            throw new IOException("房主证书校验码不匹配（预期 " + expectedCode.trim()
                    + "，实际 " + actual.code() + "），已拦截连接");
        }
        String pinned = getPinnedSha256(context, endpoint);
        if (pinned != null && !pinned.isEmpty()) {
            if (!pinned.equalsIgnoreCase(actual.sha256())) {
                throw new IOException("房主证书与首次记住的不一致，已拦截连接。确认房主重装证书后再重新信任");
            }
            return true;
        }
        return false;
    }

    /**
     * Captures the LAN host's leaf X.509 certificate without sending any application data or
     * credentials, then closes the probe socket immediately.
     */
    static CertInfo probeHostCertificate(ChatConnection.Endpoint endpoint, MlsCryptoBridge.Backend backend)
            throws IOException {
        AtomicReference<byte[]> captured = new AtomicReference<>();
        X509TrustManager captureOnly = new X509TrustManager() {
            @Override
            public void checkClientTrusted(X509Certificate[] chain, String authType) throws CertificateException {
                throw new CertificateException("Not a server socket");
            }

            @Override
            public void checkServerTrusted(X509Certificate[] chain, String authType) throws CertificateException {
                if (chain == null || chain.length == 0) {
                    throw new CertificateException("房主未提供 TLS 证书");
                }
                chain[0].checkValidity();
                captured.set(chain[0].getEncoded());
                // Deliberately abort the probe handshake right after capturing the leaf cert so no app traffic can ever flow on it.
                throw new CertificateException("probe-captured");
            }

            @Override
            public X509Certificate[] getAcceptedIssuers() {
                return new X509Certificate[0];
            }
        };
        try {
            SSLContext ssl = SSLContext.getInstance("TLS");
            ssl.init(null, new TrustManager[]{captureOnly}, null);
            try (Socket tcp = new Socket()) {
                tcp.connect(new InetSocketAddress(endpoint.host(), endpoint.port()), 8000);
                try (SSLSocket tls = (SSLSocket) ssl.getSocketFactory().createSocket(
                        tcp, endpoint.host(), endpoint.port(), true)) {
                    tls.setSoTimeout(8000);
                    try {
                        tls.startHandshake();
                    } catch (IOException handshakeAbort) {
                        if (captured.get() == null) throw handshakeAbort;
                    }
                }
            }
            byte[] der = captured.get();
            if (der == null) throw new IOException("未能获取局域网房主证书");
            return certInfo(der, backend);
        } catch (GeneralSecurityException error) {
            throw new IOException("无法初始化 TLS 证书探测", error);
        }
    }

    /** Opens a TLS socket that accepts ONLY the exact pinned SHA-256 leaf certificate. */
    static SSLSocket openPinnedTlsSocket(ChatConnection.Endpoint endpoint, String pinnedSha256)
            throws IOException {
        if (pinnedSha256 == null || pinnedSha256.length() != 64) {
            throw new IOException("缺少有效的房主证书 SHA-256 指纹");
        }
        String expected = pinnedSha256.toLowerCase(Locale.ROOT);
        X509TrustManager pinnedManager = new X509TrustManager() {
            @Override
            public void checkClientTrusted(X509Certificate[] chain, String authType) throws CertificateException {
                throw new CertificateException("Not a server socket");
            }

            @Override
            public void checkServerTrusted(X509Certificate[] chain, String authType) throws CertificateException {
                if (chain == null || chain.length == 0) {
                    throw new CertificateException("房主未提供 TLS 证书");
                }
                chain[0].checkValidity();
                String actual = sha256Hex(chain[0].getEncoded());
                if (!expected.equals(actual)) {
                    throw new CertificateException("房主证书 SHA-256 指纹不匹配");
                }
            }

            @Override
            public X509Certificate[] getAcceptedIssuers() {
                return new X509Certificate[0];
            }
        };
        Socket tcp = new Socket();
        try {
            SSLContext ssl = SSLContext.getInstance("TLS");
            ssl.init(null, new TrustManager[]{pinnedManager}, null);
            tcp.connect(new InetSocketAddress(endpoint.host(), endpoint.port()), 10000);
            SSLSocket tls = (SSLSocket) ssl.getSocketFactory().createSocket(
                    tcp, endpoint.host(), endpoint.port(), true);
            tls.setSoTimeout(15000);
            tls.startHandshake();
            Certificate[] peer = tls.getSession().getPeerCertificates();
            if (peer == null || peer.length == 0 || !expected.equals(sha256Hex(peer[0].getEncoded()))) {
                tls.close();
                throw new IOException("房主证书 SHA-256 校验失败");
            }
            return tls;
        } catch (GeneralSecurityException error) {
            closeQuietly(tcp);
            throw new IOException("无法建立固定证书 TLS 连接", error);
        } catch (IOException error) {
            closeQuietly(tcp);
            throw error;
        }
    }

    private static SharedPreferences pinPrefs(Context context) {
        return context.getSharedPreferences(PINS_PREFS, Context.MODE_PRIVATE);
    }

    private static void closeQuietly(Socket socket) {
        try {
            socket.close();
        } catch (IOException ignored) {
            // Best-effort cleanup.
        }
    }

    private static String sha256Hex(byte[] data) throws CertificateException {
        try {
            byte[] digest = MessageDigest.getInstance("SHA-256").digest(data);
            StringBuilder out = new StringBuilder(digest.length * 2);
            for (byte b : digest) out.append(String.format(Locale.ROOT, "%02x", b & 0xff));
            return out.toString();
        } catch (GeneralSecurityException error) {
            throw new CertificateException("SHA-256 不可用", error);
        }
    }
}
