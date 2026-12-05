package dev.dusk1ng.lanchat;

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotEquals;
import static org.junit.Assert.assertTrue;

import android.content.Context;

import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;

import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.security.GeneralSecurityException;
import java.security.ProviderException;
import java.security.SecureRandom;
import java.util.Arrays;
import java.util.HashMap;
import java.util.Map;

import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;
import javax.crypto.spec.SecretKeySpec;

/** Verifies Android MLS snapshot persistence, Keystore self-recovery, and safe local key reset. */
@RunWith(RobolectricTestRunner.class)
public class MlsKeyStoreTest {

    private static final class MemoryKeyProvider implements MlsKeyStore.KeyProvider {
        SecretKey current;
        boolean failNextGet;
        int deleteCount;
        int generateCount;

        static SecretKey aesKey() throws GeneralSecurityException {
            KeyGenerator gen = KeyGenerator.getInstance("AES");
            gen.init(256);
            return gen.generateKey();
        }

        @Override
        public SecretKey getExistingKey() throws GeneralSecurityException {
            if (failNextGet) {
                failNextGet = false;
                throw new ProviderException("Simulated invalidated AndroidKeyStore key");
            }
            return current;
        }

        @Override
        public SecretKey generateKey() throws GeneralSecurityException {
            generateCount++;
            current = aesKey();
            return current;
        }

        @Override
        public void deleteKey() {
            deleteCount++;
            current = null;
        }
    }

    /** Pure-Java AES-GCM fake backend exercising exact snapshot wrap/unwrap & corruption semantics. */
    private static final class FakeMlsBackend implements MlsCryptoBridge.Backend {
        private final SecureRandom random = new SecureRandom();
        private final Map<Long, String> handles = new HashMap<>();
        private long nextHandle = 1L;
        private int generationCounter = 1;

        @Override
        public long init(String identity) {
            long id = nextHandle++;
            handles.put(id, identity + "#gen" + (generationCounter++));
            return id;
        }

        @Override
        public long[] recoverOrReset(String identity, byte[] snapshot, byte[] wrapKey) throws IOException {
            if (wrapKey == null || wrapKey.length != 32) {
                throw new IOException("MLS 包装密钥须为 32 字节");
            }
            if (snapshot != null && snapshot.length > 12) {
                try {
                    byte[] iv = Arrays.copyOfRange(snapshot, 0, 12);
                    byte[] ct = Arrays.copyOfRange(snapshot, 12, snapshot.length);
                    Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
                    cipher.init(Cipher.DECRYPT_MODE, new SecretKeySpec(wrapKey, "AES"), new GCMParameterSpec(128, iv));
                    String state = new String(cipher.doFinal(ct), StandardCharsets.UTF_8);
                    if (state.startsWith(identity + "#")) {
                        long id = nextHandle++;
                        handles.put(id, state);
                        return new long[]{id, 0L};
                    }
                } catch (GeneralSecurityException ignored) {
                    // Corrupted or wrong wrap key -> fall through to safe reset.
                }
            }
            long fresh = init(identity);
            return new long[]{fresh, snapshot != null ? 1L : 0L};
        }

        @Override
        public byte[] exportSnapshot(long handle, byte[] wrapKey) throws IOException {
            String state = handles.get(handle);
            if (state == null) throw new IOException("MLS 句柄无效");
            try {
                byte[] iv = new byte[12];
                random.nextBytes(iv);
                Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
                cipher.init(Cipher.ENCRYPT_MODE, new SecretKeySpec(wrapKey, "AES"), new GCMParameterSpec(128, iv));
                byte[] ct = cipher.doFinal(state.getBytes(StandardCharsets.UTF_8));
                byte[] out = new byte[iv.length + ct.length];
                System.arraycopy(iv, 0, out, 0, iv.length);
                System.arraycopy(ct, 0, out, iv.length, ct.length);
                return out;
            } catch (GeneralSecurityException error) {
                throw new IOException("导出快照失败", error);
            }
        }

        String stateOf(long handle) {
            return handles.get(handle);
        }

        @Override public byte[] keyPackage(long handle) { return new byte[0]; }
        @Override public void create(long handle, String groupId) {}
        @Override public void join(long handle, String groupId, byte[] welcome) {}
        @Override public void handleProposal(long handle, String groupId, byte[] proposal) {}
        @Override public void handleCommit(long handle, String groupId, byte[] commit) {}
        @Override public byte[] protectText(long handle, String groupId, byte[] plaintext) { return new byte[0]; }
        @Override public byte[] unprotectText(long handle, String groupId, byte[] ciphertext, String expectedSender) { return new byte[0]; }
        @Override public byte[] exportFileKey(long handle, String groupId, String attachmentId) { return new byte[0]; }
        @Override public long epoch(long handle, String groupId) { return -1L; }
        @Override public void free(long handle) { handles.remove(handle); }
        @Override public String generateRecoveryCode() { return ""; }
        @Override public String sealBackup(String userCode, String recoveryCode, byte[] plaintext) { return ""; }
        @Override public byte[] openBackup(String userCode, String recoveryCode, String blobJson) { return new byte[0]; }
        @Override public String addStaged(long handle, String groupId, byte[] keyPackage, String expectedMember) { return "{}"; }
        @Override public String removeStaged(long handle, String groupId, String member) { return "{}"; }
        @Override public long applyPendingCommit(long handle, String groupId) { return 0L; }
        @Override public void discardPending(long handle, String groupId) {}
        @Override public String members(long handle, String groupId) { return "[]"; }
        @Override public void dropGroup(long handle, String groupId) {}
        @Override public String parseJoinUri(String uri) { return "{}"; }
        @Override public String certInfo(byte[] der) { return "{}"; }
    }

    @Test
    public void roundTripsSnapshotWithoutReset() throws Exception {
        Context context = RuntimeEnvironment.getApplication();
        MemoryKeyProvider keys = new MemoryKeyProvider();
        FakeMlsBackend backend = new FakeMlsBackend();

        MlsKeyStore.LoadResult first = MlsKeyStore.loadOrReset(context, "A001", keys, backend);
        assertFalse(first.reset());
        String initialState = backend.stateOf(first.handle());
        assertTrue(MlsKeyStore.snapshotFile(context, "A001").isFile());

        MlsKeyStore.LoadResult reloaded = MlsKeyStore.loadOrReset(context, "A001", keys, backend);
        assertFalse("valid snapshot must reload without reset", reloaded.reset());
        assertEquals(initialState, backend.stateOf(reloaded.handle()));
        assertEquals(1, keys.generateCount);
        assertEquals(0, keys.deleteCount);
    }

    @Test
    public void selfRecoversFromInvalidatedKeystoreWithoutTouchingOtherFiles() throws Exception {
        Context context = RuntimeEnvironment.getApplication();
        MemoryKeyProvider keys = new MemoryKeyProvider();
        FakeMlsBackend backend = new FakeMlsBackend();

        File unrelated = new File(context.getFilesDir(), "keep-other-user-data.txt");
        Files.write(unrelated.toPath(), "must-stay-intact".getBytes(StandardCharsets.UTF_8));

        MlsKeyStore.LoadResult first = MlsKeyStore.loadOrReset(context, "A001", keys, backend);
        String oldState = backend.stateOf(first.handle());

        // Simulate hardware Keystore invalidation on next launch.
        keys.failNextGet = true;
        MlsKeyStore.LoadResult recovered = MlsKeyStore.loadOrReset(context, "A001", keys, backend);
        assertTrue("invalidated Keystore must trigger safe MLS reset", recovered.reset());
        assertNotEquals(oldState, backend.stateOf(recovered.handle()));
        assertTrue("broken alias must be deleted during self-recovery", keys.deleteCount >= 1);
        assertEquals("must-stay-intact", new String(Files.readAllBytes(unrelated.toPath()), StandardCharsets.UTF_8));

        // Subsequent launch reloads the freshly persisted snapshot cleanly without resetting again.
        MlsKeyStore.LoadResult steady = MlsKeyStore.loadOrReset(context, "A001", keys, backend);
        assertFalse(steady.reset());
        assertEquals(backend.stateOf(recovered.handle()), backend.stateOf(steady.handle()));
    }

    @Test
    public void selfRecoversFromCorruptedSnapshotFile() throws Exception {
        Context context = RuntimeEnvironment.getApplication();
        MemoryKeyProvider keys = new MemoryKeyProvider();
        FakeMlsBackend backend = new FakeMlsBackend();

        MlsKeyStore.LoadResult first = MlsKeyStore.loadOrReset(context, "A001", keys, backend);
        String oldState = backend.stateOf(first.handle());

        Files.write(MlsKeyStore.snapshotFile(context, "A001").toPath(), "corrupted-mls-bytes".getBytes(StandardCharsets.UTF_8));

        MlsKeyStore.LoadResult recovered = MlsKeyStore.loadOrReset(context, "A001", keys, backend);
        assertTrue("corrupted snapshot must trigger safe reset", recovered.reset());
        assertNotEquals(oldState, backend.stateOf(recovered.handle()));

        MlsKeyStore.LoadResult next = MlsKeyStore.loadOrReset(context, "A001", keys, backend);
        assertFalse("re-persisted fresh snapshot must load cleanly", next.reset());
        assertEquals(backend.stateOf(recovered.handle()), backend.stateOf(next.handle()));
    }

    @Test
    public void resetLocalKeysReplacesOnlyTargetIdentitySnapshot() throws Exception {
        Context context = RuntimeEnvironment.getApplication();
        MemoryKeyProvider keys = new MemoryKeyProvider();
        FakeMlsBackend backend = new FakeMlsBackend();

        MlsKeyStore.LoadResult alice = MlsKeyStore.loadOrReset(context, "A001", keys, backend);
        MlsKeyStore.LoadResult bob = MlsKeyStore.loadOrReset(context, "B002", keys, backend);
        byte[] bobBefore = Files.readAllBytes(MlsKeyStore.snapshotFile(context, "B002").toPath());

        long freshAlice = MlsKeyStore.resetLocalKeys(context, "A001", keys, backend);
        assertNotEquals(backend.stateOf(alice.handle()), backend.stateOf(freshAlice));

        byte[] bobAfter = Files.readAllBytes(MlsKeyStore.snapshotFile(context, "B002").toPath());
        assertArrayEquals("resetting A001 must not alter B002 snapshot", bobBefore, bobAfter);
        MlsKeyStore.LoadResult bobReloaded = MlsKeyStore.loadOrReset(context, "B002", keys, backend);
        assertFalse(bobReloaded.reset());
        assertEquals(backend.stateOf(bob.handle()), backend.stateOf(bobReloaded.handle()));
    }
}
