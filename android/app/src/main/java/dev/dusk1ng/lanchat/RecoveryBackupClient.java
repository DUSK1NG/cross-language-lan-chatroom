package dev.dusk1ng.lanchat;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * Client-side encrypted cloud backup and restore using 「聊天记录恢复码」.
 *
 * <p>All encryption and decryption happen locally via {@link MlsCryptoBridge} before anything is
 * sent over the wire; oversized blobs are split into 40 KiB chunks to stay strictly below the
 * 64 KiB frame limit.
 */
final class RecoveryBackupClient {
    static final int MAX_BACKUP_BYTES = 4 * 1024 * 1024;
    static final int CHUNK_BYTES = ChatConnection.CHUNK_BYTES;

    interface Transport {
        JSONObject request(JSONObject packet) throws IOException, JSONException;
    }

    record BackupResult(long revision, long byteSize, String updatedAt) {}
    record RestoreResult(long revision, byte[] plaintext) {}

    /** Matches Desktop {@code RecoveryBackupRow} (exact snake_case fields with deny_unknown_fields). */
    record BackupRow(String messageId, String displayName, String userCode, String time,
                     String createdAt, String content, boolean selfMessage, boolean systemMessage) {}

    private RecoveryBackupClient() {}

    static byte[] encodePayloadV1(Map<String, List<BackupRow>> histories) throws JSONException {
        JSONObject histObj = new JSONObject();
        for (Map.Entry<String, List<BackupRow>> entry : histories.entrySet()) {
            JSONArray rows = new JSONArray();
            for (BackupRow row : entry.getValue()) {
                rows.put(new JSONObject()
                        .put("message_id", row.messageId())
                        .put("display_name", row.displayName())
                        .put("user_code", row.userCode())
                        .put("time", row.time())
                        .put("created_at", row.createdAt())
                        .put("content", row.content())
                        .put("self_message", row.selfMessage())
                        .put("system_message", row.systemMessage()));
            }
            if (rows.length() > 0) {
                histObj.put(entry.getKey(), rows);
            }
        }
        JSONObject root = new JSONObject()
                .put("v", 1)
                .put("mls_snapshot_b64", JSONObject.NULL)
                .put("histories", histObj);
        return root.toString().getBytes(StandardCharsets.UTF_8);
    }

    static Map<String, List<BackupRow>> decodePayloadV1(byte[] plaintext) throws IOException, JSONException {
        JSONObject root = new JSONObject(new String(plaintext, StandardCharsets.UTF_8));
        if (root.optInt("v", 0) != 1) {
            throw new IOException("不支持的聊天记录备份内容版本");
        }
        JSONObject histObj = root.optJSONObject("histories");
        Map<String, List<BackupRow>> result = new LinkedHashMap<>();
        if (histObj == null) {
            return result;
        }
        Iterator<String> keys = histObj.keys();
        while (keys.hasNext()) {
            String convKey = keys.next();
            JSONArray arr = histObj.optJSONArray(convKey);
            if (arr == null) continue;
            List<BackupRow> rows = new ArrayList<>(arr.length());
            for (int i = 0; i < arr.length(); i++) {
                JSONObject item = arr.optJSONObject(i);
                if (item == null) continue;
                String content = item.optString("content", "");
                if (content.isEmpty()) continue;
                rows.add(new BackupRow(
                        item.optString("message_id", ""),
                        item.optString("display_name", ""),
                        item.optString("user_code", ""),
                        item.optString("time", ""),
                        item.optString("created_at", ""),
                        content,
                        item.optBoolean("self_message", false),
                        item.optBoolean("system_message", false)
                ));
            }
            if (!rows.isEmpty()) {
                result.put(convKey, rows);
            }
        }
        return result;
    }

    static BackupResult uploadEncryptedBackup(Transport transport, String userCode, String recoveryCode,
                                              byte[] plaintext) throws IOException, JSONException {
        return uploadEncryptedBackup(transport, userCode, recoveryCode, plaintext, MlsCryptoBridge.defaultBackend());
    }

    static BackupResult uploadEncryptedBackup(Transport transport, String userCode, String recoveryCode,
                                              byte[] plaintext, MlsCryptoBridge.Backend backend)
            throws IOException, JSONException {
        if (recoveryCode == null || recoveryCode.trim().isEmpty()) {
            throw new IOException("请先填写聊天记录恢复码");
        }
        String blobJson = backend.sealBackup(userCode, recoveryCode.trim(), plaintext);
        byte[] blobBytes = blobJson.getBytes(StandardCharsets.UTF_8);
        if (blobBytes.length == 0) {
            throw new IOException("聊天记录备份密文为空");
        }
        if (blobBytes.length > MAX_BACKUP_BYTES) {
            throw new IOException("聊天记录备份超过 4 MiB 上限");
        }

        JSONObject reply;
        if (blobBytes.length <= CHUNK_BYTES) {
            reply = transport.request(ChatConnection.packet("recovery_backup_put")
                    .put("content", blobJson));
        } else {
            long total = blobBytes.length;
            reply = null;
            int chunkIndex = 0;
            for (int offset = 0; offset < blobBytes.length; offset += CHUNK_BYTES) {
                int len = Math.min(CHUNK_BYTES, blobBytes.length - offset);
                String chunkText = new String(blobBytes, offset, len, StandardCharsets.UTF_8);
                reply = transport.request(ChatConnection.packet("recovery_backup_put")
                        .put("chunk_index", chunkIndex)
                        .put("logical_size", total)
                        .put("content", chunkText));
                chunkIndex++;
            }
        }
        if (reply == null) {
            throw new IOException("服务器未确认聊天记录备份");
        }
        return new BackupResult(
                reply.optLong("revision", 0L),
                reply.optLong("logical_size", blobBytes.length),
                reply.optString("created_at", "")
        );
    }

    static RestoreResult downloadAndDecryptBackup(Transport transport, String userCode, String recoveryCode)
            throws IOException, JSONException {
        return downloadAndDecryptBackup(transport, userCode, recoveryCode, MlsCryptoBridge.defaultBackend());
    }

    static RestoreResult downloadAndDecryptBackup(Transport transport, String userCode, String recoveryCode,
                                                  MlsCryptoBridge.Backend backend)
            throws IOException, JSONException {
        if (recoveryCode == null || recoveryCode.trim().isEmpty()) {
            throw new IOException("请先填写聊天记录恢复码");
        }
        StringBuilder blobJson = new StringBuilder();
        int maxChunks = (MAX_BACKUP_BYTES / CHUNK_BYTES) + 4;
        long revision = 0L;
        for (int chunkIndex = 0; chunkIndex < maxChunks; chunkIndex++) {
            JSONObject part = transport.request(ChatConnection.packet("recovery_backup_get")
                    .put("chunk_index", chunkIndex));
            long partRevision = part.optLong("revision", 0L);
            String content = part.optString("content", "");
            if (partRevision == 0L || content.isEmpty()) {
                if (chunkIndex == 0) {
                    throw new IOException("云端尚无聊天记录备份");
                }
                throw new IOException("云端聊天记录备份分块不完整");
            }
            revision = partRevision;
            blobJson.append(content);
            if (blobJson.length() > MAX_BACKUP_BYTES + 1024) {
                throw new IOException("云端聊天记录备份超过允许上限");
            }
            if (!part.optBoolean("has_more", false)) {
                byte[] plaintext = backend.openBackup(userCode, recoveryCode.trim(), blobJson.toString());
                return new RestoreResult(revision, plaintext);
            }
        }
        throw new IOException("云端聊天记录备份分块数超出限制");
    }

    static void deleteBackup(Transport transport) throws IOException, JSONException {
        transport.request(ChatConnection.packet("recovery_backup_delete"));
    }
}
