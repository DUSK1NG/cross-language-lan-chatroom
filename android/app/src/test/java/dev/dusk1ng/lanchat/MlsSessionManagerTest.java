package dev.dusk1ng.lanchat;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertThrows;
import static org.junit.Assert.assertTrue;

import android.content.Context;
import android.util.Base64;

import org.json.JSONArray;
import org.json.JSONObject;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import java.security.MessageDigest;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.atomic.AtomicBoolean;

import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;

/** Verifies Android group & DM MLS text E2EE, multi-device sibling welcome handling, and stale-epoch recovery. */
@RunWith(RobolectricTestRunner.class)
public class MlsSessionManagerTest {

    private static final class MemoryKeyProvider implements MlsKeyStore.KeyProvider {
        SecretKey key;

        @Override
        public SecretKey getExistingKey() {
            return key;
        }

        @Override
        public SecretKey generateKey() throws GeneralSecurityException {
            KeyGenerator gen = KeyGenerator.getInstance("AES");
            gen.init(256);
            key = gen.generateKey();
            return key;
        }

        @Override
        public void deleteKey() {
            key = null;
        }
    }

    private static final class InMemoryMlsBackend implements MlsCryptoBridge.Backend {
        private long nextHandle = 1L;
        private final Map<Long, String> identities = new HashMap<>();
        private final Map<Long, Map<String, Long>> epochs = new HashMap<>();
        private final Map<Long, Map<String, Set<String>>> rosters = new HashMap<>();
        private final Map<Long, Map<String, String>> pendingAdd = new HashMap<>();
        int discardCalls = 0;

        @Override
        public long init(String identity) {
            long id = nextHandle++;
            identities.put(id, identity.toLowerCase(Locale.ROOT));
            epochs.put(id, new HashMap<>());
            rosters.put(id, new HashMap<>());
            pendingAdd.put(id, new HashMap<>());
            return id;
        }

        @Override
        public long[] recoverOrReset(String identity, byte[] snapshot, byte[] wrapKey) {
            return new long[]{init(identity), 0L};
        }

        @Override
        public byte[] exportSnapshot(long handle, byte[] wrapKey) {
            return ("snap:" + identities.get(handle)).getBytes(StandardCharsets.UTF_8);
        }

        @Override
        public byte[] keyPackage(long handle) {
            return ("kp:" + identities.get(handle)).getBytes(StandardCharsets.UTF_8);
        }

        @Override
        public void create(long handle, String groupId) {
            epochs.get(handle).put(groupId, 0L);
            Set<String> set = new HashSet<>();
            set.add(identities.get(handle));
            rosters.get(handle).put(groupId, set);
        }

        @Override
        public void join(long handle, String groupId, byte[] welcome) {
            epochs.get(handle).put(groupId, 1L);
            Set<String> set = new HashSet<>();
            set.add(identities.get(handle));
            rosters.get(handle).put(groupId, set);
        }

        @Override public void handleProposal(long handle, String groupId, byte[] proposal) {}

        @Override
        public void handleCommit(long handle, String groupId, byte[] commit) {
            long ep = epochs.get(handle).getOrDefault(groupId, 0L);
            epochs.get(handle).put(groupId, ep + 1L);
        }

        @Override
        public byte[] protectText(long handle, String groupId, byte[] plaintext) throws IOException {
            if (!epochs.get(handle).containsKey(groupId)) throw new IOException("missing group");
            String sender = identities.get(handle);
            String payload = sender + "|" + groupId + "|" + Base64.encodeToString(plaintext, Base64.NO_WRAP);
            return payload.getBytes(StandardCharsets.UTF_8);
        }

        @Override
        public byte[] unprotectText(long handle, String groupId, byte[] ciphertext, String expectedSender)
                throws IOException {
            if (!epochs.get(handle).containsKey(groupId)) throw new IOException("missing group");
            String decoded = new String(ciphertext, StandardCharsets.UTF_8);
            String[] parts = decoded.split("\\|", 3);
            if (parts.length != 3 || !parts[1].equals(groupId)) throw new IOException("bad envelope");
            String actualAccount = MlsSessionManager.accountOf(parts[0]);
            if (!actualAccount.equalsIgnoreCase(MlsSessionManager.accountOf(expectedSender))) {
                throw new IOException("sender mismatch");
            }
            return Base64.decode(parts[2], Base64.NO_WRAP);
        }

        @Override public byte[] exportFileKey(long handle, String groupId, String attachmentId) { return new byte[32]; }

        @Override
        public long epoch(long handle, String groupId) {
            return epochs.get(handle).getOrDefault(groupId, -1L);
        }

        @Override public void free(long handle) { identities.remove(handle); }
        @Override public String generateRecoveryCode() { return "ABCD-EFGH-JKMN-PQRS-TVWX-YZ23"; }
        @Override public String sealBackup(String u, String r, byte[] p) { return "{}"; }
        @Override public byte[] openBackup(String u, String r, String b) { return new byte[0]; }

        @Override
        public String addStaged(long handle, String groupId, byte[] keyPackage, String expectedMember)
                throws IOException {
            long next = epochs.get(handle).getOrDefault(groupId, 0L) + 1L;
            pendingAdd.get(handle).put(groupId, expectedMember.toLowerCase(Locale.ROOT));
            return "{\"epoch\":" + next + ",\"proposal\":\"UFJPUA==\",\"commit\":\"Q09NTUlU\",\"welcome\":\"V0VMQ09NRQ==\"}";
        }

        @Override public String removeStaged(long handle, String groupId, String member) { return "{}"; }

        @Override
        public long applyPendingCommit(long handle, String groupId) {
            long next = epochs.get(handle).getOrDefault(groupId, 0L) + 1L;
            epochs.get(handle).put(groupId, next);
            String added = pendingAdd.get(handle).remove(groupId);
            if (added != null) rosters.get(handle).computeIfAbsent(groupId, k -> new HashSet<>()).add(added);
            return next;
        }

        @Override
        public void discardPending(long handle, String groupId) {
            discardCalls++;
            pendingAdd.get(handle).remove(groupId);
        }

        @Override
        public String members(long handle, String groupId) {
            JSONArray arr = new JSONArray();
            for (String m : rosters.get(handle).getOrDefault(groupId, Set.of())) arr.put(m);
            return arr.toString();
        }

        @Override
        public void dropGroup(long handle, String groupId) {
            epochs.get(handle).remove(groupId);
            rosters.get(handle).remove(groupId);
        }

        @Override public String parseJoinUri(String uri) { return "{}"; }
        @Override public String certInfo(byte[] der) { return "{}"; }
    }

    private static String sha256Hex(String text) throws Exception {
        byte[] digest = MessageDigest.getInstance("SHA-256").digest(text.getBytes(StandardCharsets.UTF_8));
        StringBuilder out = new StringBuilder();
        for (byte b : digest) out.append(String.format(Locale.ROOT, "%02x", b & 0xff));
        return out.toString();
    }

    @Test
    public void encryptsAndDecryptsGroupAndDmTextAndRecoversFromStaleEpoch() throws Exception {
        Context context = RuntimeEnvironment.getApplication();
        InMemoryMlsBackend backend = new InMemoryMlsBackend();
        MemoryKeyProvider keys = new MemoryKeyProvider();
        try (MlsSessionManager alice = MlsSessionManager.open(context, "a001#and-dev1", keys, backend)) {
            AtomicBoolean failFirstCommitAsStale = new AtomicBoolean(true);
            List<String> sentTypes = new ArrayList<>();
            RecoveryBackupClient.Transport transport = packet -> {
                String type = packet.getString("type");
                sentTypes.add(type);
                return switch (type) {
                    case "mls.group.sync" -> ChatConnection.packet(type)
                            .put("content", sentTypes.stream().filter("mls.group.create"::equals).count() == 0 ? "not_found" : "synced")
                            .put("epoch", 0)
                            .put("users", new JSONArray().put("a001#and-dev1"));
                    case "mls.group.create" -> ChatConnection.packet(type).put("content", "created").put("epoch", 0);
                    case "mls.key_package.fetch" -> ChatConnection.packet(type)
                            .put("key_package", Base64.encodeToString("kp:b002#pc1".getBytes(StandardCharsets.UTF_8), Base64.NO_WRAP))
                            .put("users", new JSONArray().put("b002#pc1 " + Base64.encodeToString("kp:b002#pc1".getBytes(StandardCharsets.UTF_8), Base64.NO_WRAP)));
                    case "mls.group.proposal" -> ChatConnection.packet(type).put("content", "stored");
                    case "mls.group.commit" -> {
                        if (failFirstCommitAsStale.compareAndSet(true, false)) {
                            throw new ChatConnection.StaleEpochException("stale epoch", 1L);
                        }
                        yield ChatConnection.packet(type).put("content", "stored");
                    }
                    case "mls.group.welcome", "mls.group.welcome.accept", "mls.key_package.publish" ->
                            ChatConnection.packet(type).put("content", "stored");
                    default -> ChatConnection.packet(type);
                };
            };

            String dmGid = MlsSessionManager.dmGroupId("A001", "B002");
            assertEquals("lan-chat-dm/a001:b002", dmGid);
            alice.ensureEncryptedGroup(dmGid, "", List.of("a001", "b002"), transport);
            assertEquals("stale commit must trigger discardPending rollback", 1, backend.discardCalls);

            JSONObject env = alice.protectTextEnvelope(dmGid, "dm-1", "端到端私聊内容");
            assertEquals("mls-text-v1", env.getString("alg"));
            assertEquals(dmGid, env.getString("group_id"));
            assertFalse(env.getString("ciphertext").contains("端到端私聊内容"));

            // Decrypt packet via cached/unprotected path for both DM and group.
            JSONObject incomingDm = new JSONObject()
                    .put("type", "private_chat")
                    .put("message_id", "dm-1")
                    .put("user_code", "A001")
                    .put("content", "")
                    .put("crypto", env);
            assertEquals("端到端私聊内容", alice.decryptPacketContent(incomingDm));

            // Multi-device sibling welcome for a001#pc-9999 is silently ignored, while c003 is rejected!
            String welcomeB64 = Base64.encodeToString("welcome".getBytes(StandardCharsets.UTF_8), Base64.NO_WRAP);
            String digest = sha256Hex(welcomeB64);
            alice.handleMlsEvent(new JSONObject()
                    .put("type", "mls.group.welcome")
                    .put("group_id", "lan-chat-group/g99")
                    .put("epoch", 1)
                    .put("target_user_code", "a001#pc-9999")
                    .put("welcome", welcomeB64)
                    .put("welcome_digest", digest), transport);

            assertThrows(IOException.class, () -> alice.handleMlsEvent(new JSONObject()
                    .put("type", "mls.group.welcome")
                    .put("group_id", "lan-chat-group/g99")
                    .put("epoch", 1)
                    .put("target_user_code", "c003#and-1")
                    .put("welcome", welcomeB64)
                    .put("welcome_digest", digest), transport));

            // Welcome addressed to our own leaf joins the online group cleanly and enables group E2EE!
            alice.handleMlsEvent(new JSONObject()
                    .put("type", "mls.group.welcome")
                    .put("group_id", "lan-chat-group/g99")
                    .put("epoch", 1)
                    .put("target_user_code", "a001#and-dev1")
                    .put("welcome", welcomeB64)
                    .put("welcome_digest", digest), transport);
            JSONObject groupEnv = alice.protectTextEnvelope("lan-chat-group/g99", "g-msg-1", "Android 群聊加密消息");
            assertNotNull(groupEnv);
            assertEquals("Android 群聊加密消息", alice.decryptPacketContent(new JSONObject()
                    .put("type", "group_message")
                    .put("message_id", "g-msg-1")
                    .put("user_code", "A001")
                    .put("crypto", groupEnv)));
        }
    }

    @Test
    public void distinguishesBotPeersFromHumanDmsAndFileHelper() {
        // Formal protocol `is_bot` flag overrides name/code heuristics on bot-platform servers.
        assertTrue(MlsSessionManager.isBotPeer(Boolean.TRUE, true, "u999", "小助手"));
        assertFalse(MlsSessionManager.isBotPeer(Boolean.FALSE, true, "bot01", "AI 设计师"));
        assertFalse(MlsSessionManager.isBotPeer(null, true, "bot01", "AI 设计师"));
        // Legacy fallback when server does not advertise `bot-platform-v1`.
        assertTrue(MlsSessionManager.isBotPeer(null, false, "bot01", "小鲸鱼"));
        assertTrue(MlsSessionManager.isBotPeer("bot01", "小鲸鱼"));
        assertTrue(MlsSessionManager.isBotPeer("A009", "AstrBot 机器人"));
        assertFalse(MlsSessionManager.isBotPeer("B002", "Bob"));
        assertFalse(MlsSessionManager.isBotPeer("A001", MlsSessionManager.FILE_HELPER_TITLE));
        assertEquals("lan-chat-dm/a001:a001", MlsSessionManager.dmGroupId("A001", "a001"));
    }
}
