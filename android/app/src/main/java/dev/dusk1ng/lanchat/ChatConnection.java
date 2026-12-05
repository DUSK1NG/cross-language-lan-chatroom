package dev.dusk1ng.lanchat;

import android.util.Base64;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.io.BufferedInputStream;
import java.io.BufferedOutputStream;
import java.io.Closeable;
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.net.InetSocketAddress;
import java.net.Socket;
import java.nio.charset.StandardCharsets;
import java.util.Map;
import java.util.UUID;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.TimeoutException;
import java.util.function.BooleanSupplier;
import java.util.function.LongConsumer;

import javax.net.ssl.SSLParameters;
import javax.net.ssl.SSLSocket;
import javax.net.ssl.SSLSocketFactory;

final class ChatConnection implements Closeable {
    // 服务器地址在运行时由用户填写；不把生产地址编译进 APK。
    static final int DEFAULT_PORT = 8888;
    private static final int MAX_FRAME_BYTES = 65536;
    static final int MAX_TEXT_BYTES = MAX_FRAME_BYTES - 2048;
    static final int MAX_FILE_BYTES = 32 * 1024 * 1024;
    static final int CHUNK_BYTES = 40 * 1024;

    private final SSLSocket socket;
    private final DataInputStream input;
    private final DataOutputStream output;
    private final byte[] readHeader = new byte[Integer.BYTES];
    private final byte[] writeHeader = new byte[Integer.BYTES];
    private final Map<String, CompletableFuture<JSONObject>> requests = new ConcurrentHashMap<>();

    /** Parses "host", "host:port" or "[v6]:port"; a scheme prefix or trailing path is ignored. */
    record Endpoint(String host, int port) {
        static Endpoint parse(String text) throws IOException {
            String value = text == null ? "" : text.trim().replaceFirst("^[a-zA-Z][a-zA-Z0-9+.-]*://", "");
            int slash = value.indexOf('/');
            if (slash >= 0) value = value.substring(0, slash);
            String host = value;
            int port = DEFAULT_PORT;
            if (value.startsWith("[")) {
                int close = value.indexOf(']');
                if (close < 0) throw new IOException("服务器地址格式不正确");
                host = value.substring(1, close);
                if (value.length() > close + 1) port = parsePort(value.substring(close + 1));
            } else if (value.indexOf(':') >= 0 && value.indexOf(':') == value.lastIndexOf(':')) {
                int colon = value.indexOf(':');
                host = value.substring(0, colon);
                port = parsePort(value.substring(colon));
            }
            if (host.isEmpty() || host.chars().anyMatch(Character::isWhitespace)) throw new IOException("请填写服务器地址");
            return new Endpoint(host, port);
        }

        private static int parsePort(String suffix) throws IOException {
            try {
                int port = Integer.parseInt(suffix.substring(1));
                if (suffix.charAt(0) == ':' && port >= 1 && port <= 65535) return port;
            } catch (NumberFormatException ignored) {
                // falls through to the shared error
            }
            throw new IOException("服务器端口不正确");
        }

        String display() {
            String shown = host.indexOf(':') >= 0 ? "[" + host + "]" : host;
            return port == DEFAULT_PORT ? shown : shown + ":" + port;
        }
    }

    static ChatConnection open(Endpoint endpoint) throws IOException {
        Socket tcp = new Socket();
        try {
            tcp.connect(new InetSocketAddress(endpoint.host(), endpoint.port()), 10000);
            SSLSocketFactory factory = (SSLSocketFactory) SSLSocketFactory.getDefault();
            SSLSocket tls = (SSLSocket) factory.createSocket(tcp, endpoint.host(), endpoint.port(), true);
            SSLParameters parameters = tls.getSSLParameters();
            parameters.setEndpointIdentificationAlgorithm("HTTPS");
            tls.setSSLParameters(parameters);
            tls.setSoTimeout(15000);
            tls.startHandshake();
            return new ChatConnection(tls);
        } catch (IOException error) {
            try {
                tcp.close();
            } catch (IOException closeError) {
                error.addSuppressed(closeError);
            }
            throw error;
        }
    }

    static ChatConnection openPinned(Endpoint endpoint, String pinnedSha256) throws IOException {
        SSLSocket tls = LanModeSupport.openPinnedTlsSocket(endpoint, pinnedSha256);
        return new ChatConnection(tls);
    }

    private ChatConnection(SSLSocket socket) throws IOException {
        this.socket = socket;
        input = new DataInputStream(new BufferedInputStream(socket.getInputStream()));
        output = new DataOutputStream(new BufferedOutputStream(socket.getOutputStream()));
    }

    static final class AuthenticationException extends IOException {
        AuthenticationException(String message) { super(message); }
    }

    static final class StaleEpochException extends IOException {
        final long currentEpoch;

        StaleEpochException(String message, long currentEpoch) {
            super(message);
            this.currentEpoch = currentEpoch;
        }
    }

    /** Classifies a non-{@code login_ok} reply using structured {@code error_code} first, falling back to legacy Chinese text. */
    static IOException loginFailure(JSONObject response) {
        String code = response.optString("error_code", "");
        String reason = response.optString("content", "");
        if ("invalid_credentials".equals(code) || (code.isEmpty() && "用户名或密码不正确".equals(reason))) {
            return new AuthenticationException(reason.isEmpty() ? "用户名或密码不正确" : reason);
        }
        String mapped = switch (code) {
            case "rate_limited" -> "操作过于频繁，请稍后再试";
            case "auth_busy" -> "认证服务繁忙，请稍后再试";
            case "server_full" -> "服务器当前在线人数已满，请稍后再试";
            case "session_limit" -> "该账号同时在线设备数已达上限";
            case "account_conflict" -> "用户名或用户代码已被使用";
            case "invalid_request" -> "登录请求无效，请检查后重试";
            case "service_unavailable" -> "账号服务暂不可用，请稍后再试";
            default -> "";
        };
        boolean reasonHasChinese = reason.codePoints()
                .anyMatch(c -> Character.UnicodeScript.of(c) == Character.UnicodeScript.HAN);
        if (reasonHasChinese) return new IOException(reason);
        if (!mapped.isEmpty()) return new IOException(mapped);
        return new IOException("登录失败，请稍后再试");
    }

    /**
     * The user cancelled a transfer. {@code serverUploadPending} is true when an upload had been
     * started on the server and the server could not be told to drop it: it then expires there on
     * its own after 24 hours.
     */
    static final class Cancelled extends IOException {
        final boolean serverUploadPending;

        Cancelled(boolean serverUploadPending) {
            super("已取消");
            this.serverUploadPending = serverUploadPending;
        }
    }

    record Attachment(String id, String name, long size) {
        static Attachment read(JSONObject packet) throws JSONException {
            String id = packet.getString("attachment_id");
            String name = packet.getString("file_name");
            long size = packet.optLong("logical_size", 0);
            if (!id.matches("[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}") || !validName(name)
                    || size < 0 || size > MAX_FILE_BYTES) {
                throw new JSONException("服务器返回了无效的附件编号、文件名或大小");
            }
            return new Attachment(id, name, size);
        }

        static boolean validName(String name) {
            return name != null && !name.isEmpty() && !name.endsWith(".") && !name.endsWith(" ")
                    && name.getBytes(StandardCharsets.UTF_8).length <= 255
                    && name.codePoints().noneMatch(c -> Character.isISOControl(c) || "<>:\"/\\|?*".indexOf(c) >= 0);
        }
    }

    JSONObject login(String username, String password, String code) throws JSONException, IOException {
        JSONObject request = packet(code == null ? "account_login" : "account_register");
        request.put("username", username);
        request.put("account_password", password);
        if (code != null) request.put("user_code", code);
        request.put("capabilities", new JSONArray().put("online-group-management-v1")
                .put("online-group-attachments-v1").put("online-bot-settings-v1").put("online-bot-key-sync-v1")
                .put("online-bot-persona-sync-v1").put("recovery-backup-v1")
                .put("e2ee-group-text-v1").put("e2ee-dm-text-v1").put("bot-platform-v1"));
        send(request);
        JSONObject response = receive();
        if (!response.getString("type").equals("login_ok")) {
            throw loginFailure(response);
        }
        // The foreground client requests its contact list every two minutes.
        socket.setSoTimeout(150000);
        return response;
    }

    JSONObject loginLan(String username, String userCode, String joinCode, String deviceSecret,
                        Runnable onPendingApproval) throws JSONException, IOException {
        JSONObject request = packet("login");
        request.put("username", username);
        request.put("user_code", userCode);
        if (joinCode != null && !joinCode.trim().isEmpty()) {
            request.put("join_code", joinCode.trim().toUpperCase(java.util.Locale.ROOT));
        }
        if (deviceSecret != null && !deviceSecret.isEmpty()) {
            request.put("device_secret", deviceSecret);
        }
        request.put("capabilities", new JSONArray()
                .put("room-password-v1")
                .put("lan-history-pages-v1")
                .put("lan-room-roles-v1")
                .put("lan-directory-page-v1")
                .put("lan-join-code-v1")
                .put("e2ee-group-text-v1")
                .put("e2ee-dm-text-v1"));
        send(request);
        JSONObject response = receive();
        if ("login_pending".equals(response.optString("type"))) {
            if (onPendingApproval != null) onPendingApproval.run();
            socket.setSoTimeout(65000);
            response = receive();
        }
        if (!"login_ok".equals(response.optString("type"))) {
            throw loginFailure(response);
        }
        socket.setSoTimeout(150000);
        return response;
    }

    JSONObject receive() throws IOException, JSONException {
        input.readFully(readHeader);
        int length = TransportCodec.readFrameLength(readHeader);
        byte[] payload = new byte[length];
        input.readFully(payload);
        return parse(TransportCodec.decodePayload(payload));
    }

    static JSONObject parse(String text) throws IOException, JSONException {
        try {
            return new JSONObject(text);
        } catch (StackOverflowError error) {
            // org.json parses recursively: a deeply nested frame must end the connection, not the process.
            throw new IOException("服务器消息无效", error);
        }
    }

    boolean completeRequest(JSONObject response) throws JSONException {
        CompletableFuture<JSONObject> result = requests.get(response.optString("command_id"));
        if (result == null) return false;
        if ("error".equals(response.getString("type"))) {
            String errCode = response.optString("error_code", "");
            if ("mls_epoch_stale".equals(errCode)) {
                result.completeExceptionally(new StaleEpochException(
                        response.optString("content", "MLS group epoch is stale"),
                        response.optLong("epoch", 0L)));
            } else {
                result.completeExceptionally(new IOException(response.getString("content")));
            }
        } else {
            result.complete(response);
        }
        return true;
    }

    JSONObject request(JSONObject packet) throws IOException, JSONException {
        String id = UUID.randomUUID().toString();
        packet.put("command_id", id);
        CompletableFuture<JSONObject> pending = new CompletableFuture<>();
        requests.put(id, pending);
        try {
            send(packet);
            JSONObject response = pending.get(15, TimeUnit.SECONDS);
            if (!packet.getString("type").equals(response.getString("type"))) {
                throw new IOException("服务器响应类型与请求不符");
            }
            return response;
        } catch (InterruptedException error) {
            Thread.currentThread().interrupt();
            throw new IOException("请求已中断", error);
        } catch (ExecutionException error) {
            if (error.getCause() instanceof StaleEpochException stale) throw stale;
            throw new IOException(error.getCause().getMessage(), error.getCause());
        } catch (TimeoutException error) {
            throw new IOException("服务器没有确认这次请求", error);
        } finally {
            requests.remove(id);
        }
    }

    /** Asks the server to drop an unpublished upload ({@code dm_file_cancel}); throws {@link Cancelled} either way. */
    private Cancelled cancelUpload(String id) {
        try {
            request(packet("dm_file_cancel").put("attachment_id", id));
            return new Cancelled(false);
        } catch (IOException | JSONException error) {
            return new Cancelled(true);
        }
    }

    void uploadAttachment(File source, String name, String peer, boolean group, LongConsumer progress,
                          BooleanSupplier cancelled) throws IOException, JSONException {
        long size = source.length();
        JSONObject init = request(packet("dm_file_init").put("file_name", name)
                .put(group ? "group_id" : "target_user_code", peer).put("logical_size", size));
        String id = init.getString("attachment_id");
        if (!id.matches("[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}")
                || init.getInt("chunk_size") != CHUNK_BYTES) {
            throw new IOException("服务器返回了无效的上传编号或分块大小");
        }
        try (DataInputStream file = new DataInputStream(new FileInputStream(source))) {
            byte[] buffer = new byte[CHUNK_BYTES];
            for (int index = 0; (long) index * CHUNK_BYTES < size; index++) {
                // Checked between chunks, when the previous chunk is acknowledged and the server is idle.
                if (cancelled.getAsBoolean()) throw cancelUpload(id);
                int length = TransportCodec.chunkLength(size, index);
                file.readFully(buffer, 0, length);
                JSONObject ack = request(packet("dm_file_chunk").put("attachment_id", id).put("chunk_index", index)
                        .put("file_data", Base64.encodeToString(buffer, 0, length, Base64.NO_WRAP)));
                if (!id.equals(ack.getString("attachment_id")) || ack.optInt("chunk_index", 0) != index) {
                    throw new IOException("服务器确认的附件分块与请求不符");
                }
                progress.accept((long) index * CHUNK_BYTES + length);
            }
        }
        if (cancelled.getAsBoolean()) throw cancelUpload(id);
        JSONObject ack = request(packet("dm_file_commit").put("attachment_id", id));
        if (!id.equals(ack.getString("attachment_id"))) throw new IOException("服务器确认的附件与请求不符");
    }

    void downloadAttachment(Attachment attachment, File target, LongConsumer progress, BooleanSupplier cancelled)
            throws IOException, JSONException {
        try (FileOutputStream file = new FileOutputStream(target)) {
            long received = 0;
            int index = 0;
            do {
                if (cancelled.getAsBoolean()) throw new Cancelled(false);
                JSONObject chunk = request(packet("dm_file_get").put("attachment_id", attachment.id()).put("chunk_index", index));
                byte[] bytes = Base64.decode(chunk.optString("file_data"), Base64.NO_WRAP);
                if (!attachment.equals(Attachment.read(chunk)) || chunk.optInt("chunk_index", 0) != index
                        || chunk.getInt("chunk_size") != CHUNK_BYTES
                        || bytes.length != TransportCodec.chunkLength(attachment.size(), index)) {
                    throw new IOException("下载的附件分块与请求不符");
                }
                file.write(bytes);
                received += bytes.length;
                progress.accept(received);
                index++;
            } while (received < attachment.size());
        } catch (IllegalArgumentException error) {
            throw new IOException("服务器返回了无效的附件编码", error);
        }
    }

    /** org.json can encode a frame larger than the server measures (it escapes {@code /} and control characters). */
    static byte[] encode(JSONObject packet) throws IOException {
        byte[] payload = packet.toString().getBytes(StandardCharsets.UTF_8);
        if (payload.length > MAX_FRAME_BYTES) {
            throw new IOException("消息编码后为 " + payload.length + " 字节，超过 64 KiB 单帧上限，请缩短内容");
        }
        return payload;
    }

    synchronized void send(JSONObject packet) throws IOException {
        byte[] payload = encode(packet);
        TransportCodec.writeFrameLength(payload.length, writeHeader);
        output.write(writeHeader);
        output.write(payload);
        output.flush();
    }

    static JSONObject packet(String type) throws JSONException {
        return new JSONObject().put("type", type);
    }

    @Override
    public void close() throws IOException {
        for (CompletableFuture<JSONObject> pending : requests.values()) {
            pending.completeExceptionally(new IOException("连接已断开"));
        }
        socket.close();
    }
}
