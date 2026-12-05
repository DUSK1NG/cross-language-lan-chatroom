package dev.dusk1ng.lanchat;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertThrows;
import static org.junit.Assert.assertTrue;

import android.util.Base64;

import org.json.JSONException;
import org.json.JSONObject;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import java.security.SecureRandom;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;

import javax.crypto.Cipher;
import javax.crypto.SecretKeyFactory;
import javax.crypto.spec.GCMParameterSpec;
import javax.crypto.spec.PBEKeySpec;
import javax.crypto.spec.SecretKeySpec;

/** Verifies local encryption before upload, 40 KiB chunking, payload schema, and wrong-code rejection. */
@RunWith(RobolectricTestRunner.class)
public class RecoveryBackupTest {

    private static final class FakeRecoveryBackend implements MlsCryptoBridge.Backend {
        private final SecureRandom random = new SecureRandom();

        private static SecretKeySpec deriveKey(String recoveryCode, byte[] salt) throws GeneralSecurityException {
            PBEKeySpec spec = new PBEKeySpec(recoveryCode.toCharArray(), salt, 2000, 256);
            byte[] raw = SecretKeyFactory.getInstance("PBKDF2WithHmacSHA256").generateSecret(spec).getEncoded();
            return new SecretKeySpec(raw, "AES");
        }

        @Override
        public String sealBackup(String userCode, String recoveryCode, byte[] plaintext) throws IOException {
            try {
                byte[] salt = new byte[16];
                byte[] iv = new byte[12];
                random.nextBytes(salt);
                random.nextBytes(iv);
                Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
                cipher.init(Cipher.ENCRYPT_MODE, deriveKey(recoveryCode, salt), new GCMParameterSpec(128, iv));
                cipher.updateAAD(("recovery-backup-v1:" + userCode.toLowerCase(Locale.ROOT)).getBytes(StandardCharsets.UTF_8));
                byte[] ct = cipher.doFinal(plaintext);
                return new JSONObject()
                        .put("v", 1)
                        .put("kdf", "pbkdf2-hmac-sha256")
                        .put("iterations", 100000)
                        .put("aead", "chacha20-poly1305")
                        .put("salt", Base64.encodeToString(salt, Base64.NO_WRAP))
                        .put("nonce", Base64.encodeToString(iv, Base64.NO_WRAP))
                        .put("ciphertext", Base64.encodeToString(ct, Base64.NO_WRAP))
                        .toString();
            } catch (GeneralSecurityException | JSONException error) {
                throw new IOException("加密备份失败", error);
            }
        }

        @Override
        public byte[] openBackup(String userCode, String recoveryCode, String blobJson) throws IOException {
            try {
                JSONObject blob = new JSONObject(blobJson);
                byte[] salt = Base64.decode(blob.getString("salt"), Base64.NO_WRAP);
                byte[] iv = Base64.decode(blob.getString("nonce"), Base64.NO_WRAP);
                byte[] ct = Base64.decode(blob.getString("ciphertext"), Base64.NO_WRAP);
                Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
                cipher.init(Cipher.DECRYPT_MODE, deriveKey(recoveryCode, salt), new GCMParameterSpec(128, iv));
                cipher.updateAAD(("recovery-backup-v1:" + userCode.toLowerCase(Locale.ROOT)).getBytes(StandardCharsets.UTF_8));
                return cipher.doFinal(ct);
            } catch (GeneralSecurityException | IllegalArgumentException | JSONException error) {
                throw new IOException("聊天记录恢复码错误或备份已损坏", error);
            }
        }

        @Override public long init(String identity) { return 0; }
        @Override public long[] recoverOrReset(String identity, byte[] snapshot, byte[] wrapKey) { return new long[]{0, 0}; }
        @Override public byte[] exportSnapshot(long handle, byte[] wrapKey) { return new byte[0]; }
        @Override public byte[] keyPackage(long handle) { return new byte[0]; }
        @Override public void create(long handle, String groupId) {}
        @Override public void join(long handle, String groupId, byte[] welcome) {}
        @Override public void handleProposal(long handle, String groupId, byte[] proposal) {}
        @Override public void handleCommit(long handle, String groupId, byte[] commit) {}
        @Override public byte[] protectText(long handle, String groupId, byte[] plaintext) { return new byte[0]; }
        @Override public byte[] unprotectText(long handle, String groupId, byte[] ciphertext, String expectedSender) { return new byte[0]; }
        @Override public byte[] exportFileKey(long handle, String groupId, String attachmentId) { return new byte[0]; }
        @Override public long epoch(long handle, String groupId) { return -1; }
        @Override public void free(long handle) {}
        @Override public String generateRecoveryCode() { return "ABCD-EFGH-JKMN-PQRS-TVWX-YZ23"; }
        @Override public String addStaged(long handle, String groupId, byte[] keyPackage, String expectedMember) { return "{}"; }
        @Override public String removeStaged(long handle, String groupId, String member) { return "{}"; }
        @Override public long applyPendingCommit(long handle, String groupId) { return 0L; }
        @Override public void discardPending(long handle, String groupId) {}
        @Override public String members(long handle, String groupId) { return "[]"; }
        @Override public void dropGroup(long handle, String groupId) {}
        @Override public String parseJoinUri(String uri) { return "{}"; }
        @Override public String certInfo(byte[] der) { return "{}"; }
    }

    /** In-memory transport mimicking server single-frame & chunked recovery_backup_{put,get,delete}. */
    private static final class MemoryServerTransport implements RecoveryBackupClient.Transport {
        final List<JSONObject> seenPackets = new ArrayList<>();
        private final StringBuilder pendingChunks = new StringBuilder();
        private String storedBlob = "";
        private long revision = 0L;

        @Override
        public JSONObject request(JSONObject packet) throws JSONException {
            seenPackets.add(new JSONObject(packet.toString()));
            String type = packet.getString("type");
            if ("recovery_backup_put".equals(type)) {
                String content = packet.optString("content", "");
                if (!packet.has("chunk_index")) {
                    storedBlob = content;
                    revision++;
                    return ChatConnection.packet("recovery_backup_put")
                            .put("revision", revision)
                            .put("logical_size", storedBlob.getBytes(StandardCharsets.UTF_8).length)
                            .put("created_at", "2026-12-05T08:00:00Z");
                }
                int idx = packet.getInt("chunk_index");
                long total = packet.getLong("logical_size");
                if (idx == 0) pendingChunks.setLength(0);
                pendingChunks.append(content);
                if (pendingChunks.toString().getBytes(StandardCharsets.UTF_8).length >= total) {
                    storedBlob = pendingChunks.toString();
                    pendingChunks.setLength(0);
                    revision++;
                }
                return ChatConnection.packet("recovery_backup_put")
                        .put("revision", revision)
                        .put("logical_size", total)
                        .put("created_at", "2026-12-05T08:00:00Z");
            }
            if ("recovery_backup_get".equals(type)) {
                if (storedBlob.isEmpty()) {
                    return ChatConnection.packet("recovery_backup_get")
                            .put("revision", 0)
                            .put("content", "")
                            .put("has_more", false);
                }
                int idx = packet.optInt("chunk_index", 0);
                byte[] all = storedBlob.getBytes(StandardCharsets.UTF_8);
                int start = idx * RecoveryBackupClient.CHUNK_BYTES;
                int end = Math.min(all.length, start + RecoveryBackupClient.CHUNK_BYTES);
                String slice = start < all.length
                        ? new String(all, start, end - start, StandardCharsets.UTF_8) : "";
                return ChatConnection.packet("recovery_backup_get")
                        .put("revision", revision)
                        .put("chunk_index", idx)
                        .put("logical_size", all.length)
                        .put("content", slice)
                        .put("has_more", end < all.length);
            }
            if ("recovery_backup_delete".equals(type)) {
                storedBlob = "";
                revision = 0L;
                return ChatConnection.packet("recovery_backup_delete");
            }
            throw new IllegalArgumentException("Unexpected packet: " + type);
        }
    }

    @Test
    public void uploadEncryptsLocallyBeforeWireTransmissionAndRoundTrips() throws Exception {
        FakeRecoveryBackend backend = new FakeRecoveryBackend();
        MemoryServerTransport transport = new MemoryServerTransport();
        String recoveryCode = backend.generateRecoveryCode();

        Map<String, List<RecoveryBackupClient.BackupRow>> histories = new LinkedHashMap<>();
        histories.put("group:g-secret", List.of(new RecoveryBackupClient.BackupRow(
                "msg-1", "Alice", "A001", "10:15", "2026-12-05T10:15:00Z",
                "绝密群聊消息内容-SECRET-PAYLOAD", true, false)));
        byte[] plaintext = RecoveryBackupClient.encodePayloadV1(histories);

        // Verify exact RecoveryPayloadV1 wire schema compatibility with Desktop.
        JSONObject schemaCheck = new JSONObject(new String(plaintext, StandardCharsets.UTF_8));
        assertEquals(1, schemaCheck.getInt("v"));
        assertTrue(schemaCheck.isNull("mls_snapshot_b64"));
        JSONObject rowJson = schemaCheck.getJSONObject("histories").getJSONArray("group:g-secret").getJSONObject(0);
        assertEquals("msg-1", rowJson.getString("message_id"));
        assertEquals("Alice", rowJson.getString("display_name"));
        assertEquals("A001", rowJson.getString("user_code"));
        assertTrue(rowJson.getBoolean("self_message"));
        assertFalse(rowJson.getBoolean("system_message"));

        RecoveryBackupClient.BackupResult put = RecoveryBackupClient.uploadEncryptedBackup(
                transport, "A001", recoveryCode, plaintext, backend);
        assertEquals(1L, put.revision());
        assertEquals(1, transport.seenPackets.size());
        String wire = transport.seenPackets.get(0).toString();
        assertFalse("plaintext must never cross the wire", wire.contains("绝密群聊消息内容"));
        assertFalse("plaintext marker must never cross the wire", wire.contains("SECRET-PAYLOAD"));
        assertFalse("recovery code must never cross the wire", wire.contains(recoveryCode));

        RecoveryBackupClient.RestoreResult restored = RecoveryBackupClient.downloadAndDecryptBackup(
                transport, "a001", recoveryCode, backend);
        assertEquals(1L, restored.revision());
        Map<String, List<RecoveryBackupClient.BackupRow>> decoded = RecoveryBackupClient.decodePayloadV1(restored.plaintext());
        assertEquals(1, decoded.size());
        assertEquals("绝密群聊消息内容-SECRET-PAYLOAD", decoded.get("group:g-secret").get(0).content());
    }

    @Test
    public void splitsOversizedBackupInto40KiBChunksAndReassembles() throws Exception {
        FakeRecoveryBackend backend = new FakeRecoveryBackend();
        MemoryServerTransport transport = new MemoryServerTransport();
        String recoveryCode = backend.generateRecoveryCode();

        StringBuilder big = new StringBuilder();
        for (int i = 0; i < 4000; i++) {
            big.append("chunked-history-line-").append(i).append('\n');
        }
        byte[] plaintext = big.toString().getBytes(StandardCharsets.UTF_8);
        assertTrue("test fixture must exceed 40 KiB", plaintext.length > RecoveryBackupClient.CHUNK_BYTES * 2);

        RecoveryBackupClient.BackupResult put = RecoveryBackupClient.uploadEncryptedBackup(
                transport, "A001", recoveryCode, plaintext, backend);
        assertEquals(1L, put.revision());
        assertTrue("oversized backup must split into multiple chunks", transport.seenPackets.size() >= 3);
        for (int i = 0; i < transport.seenPackets.size(); i++) {
            JSONObject pkt = transport.seenPackets.get(i);
            assertEquals("recovery_backup_put", pkt.getString("type"));
            assertEquals(i, pkt.getInt("chunk_index"));
            assertTrue("each chunk must stay <= 40 KiB",
                    pkt.getString("content").getBytes(StandardCharsets.UTF_8).length <= RecoveryBackupClient.CHUNK_BYTES);
            assertFalse("chunks must contain only ciphertext", pkt.toString().contains("chunked-history-line-"));
        }

        RecoveryBackupClient.RestoreResult restored = RecoveryBackupClient.downloadAndDecryptBackup(
                transport, "A001", recoveryCode, backend);
        assertEquals(big.toString(), new String(restored.plaintext(), StandardCharsets.UTF_8));
    }

    @Test
    public void rejectsWrongRecoveryCodeAndWrongUserCode() throws Exception {
        FakeRecoveryBackend backend = new FakeRecoveryBackend();
        MemoryServerTransport transport = new MemoryServerTransport();
        String recoveryCode = backend.generateRecoveryCode();

        RecoveryBackupClient.uploadEncryptedBackup(
                transport, "A001", recoveryCode, "payload".getBytes(StandardCharsets.UTF_8), backend);

        assertThrows(IOException.class, () -> RecoveryBackupClient.downloadAndDecryptBackup(
                transport, "A001", "ZZZZ-ZZZZ-ZZZZ-ZZZZ-ZZZZ-ZZZZ", backend));
        assertThrows(IOException.class, () -> RecoveryBackupClient.downloadAndDecryptBackup(
                transport, "B002", recoveryCode, backend));
    }

    @Test
    public void reportsMissingCloudBackupCleanly() {
        FakeRecoveryBackend backend = new FakeRecoveryBackend();
        MemoryServerTransport transport = new MemoryServerTransport();

        IOException error = assertThrows(IOException.class, () -> RecoveryBackupClient.downloadAndDecryptBackup(
                transport, "A001", backend.generateRecoveryCode(), backend));
        assertTrue(error.getMessage().contains("云端尚无聊天记录备份"));
    }
}
