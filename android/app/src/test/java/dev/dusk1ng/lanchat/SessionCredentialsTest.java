package dev.dusk1ng.lanchat;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertThrows;
import static org.junit.Assert.assertTrue;

import android.content.Context;

import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;

import java.security.GeneralSecurityException;
import java.security.ProviderException;

import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.SecretKeySpec;

/** Verifies encrypted credential persistence and automatic recovery from broken Keystore keys or corrupted blobs. */
@RunWith(RobolectricTestRunner.class)
public class SessionCredentialsTest {

    private static final class MemoryKeyProvider implements SessionCredentials.KeyProvider {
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

    @Test
    public void roundTripsSavedCredentials() throws Exception {
        Context context = RuntimeEnvironment.getApplication();
        SessionCredentials.clear(context);
        MemoryKeyProvider keys = new MemoryKeyProvider();

        SessionCredentials.save(context, "alice", "secret-pass-123", keys);
        SessionCredentials.Credentials loaded = SessionCredentials.load(context, keys);
        assertNotNull(loaded);
        assertEquals("alice", loaded.username());
        assertEquals("secret-pass-123", loaded.password());
        assertEquals(1, keys.generateCount);
        assertEquals(0, keys.deleteCount);
    }

    @Test
    public void saveRecoversAutomaticallyFromInvalidatedKeystoreKey() throws Exception {
        Context context = RuntimeEnvironment.getApplication();
        SessionCredentials.clear(context);
        MemoryKeyProvider keys = new MemoryKeyProvider();
        // A malformed non-AES key triggers InvalidKeyException during Cipher.init(ENCRYPT_MODE),
        // exercising the same recovery path as KeyPermanentlyInvalidatedException on device.
        keys.current = new SecretKeySpec(new byte[] {1, 2, 3}, "AES");

        SessionCredentials.save(context, "alice", "new-pass-456", keys);
        assertEquals(1, keys.deleteCount);
        assertEquals(1, keys.generateCount);

        SessionCredentials.Credentials loaded = SessionCredentials.load(context, keys);
        assertNotNull(loaded);
        assertEquals("alice", loaded.username());
        assertEquals("new-pass-456", loaded.password());
    }

    @Test
    public void loadSelfHealsBrokenKeystoreAndCorruptedBlob() throws Exception {
        Context context = RuntimeEnvironment.getApplication();
        SessionCredentials.clear(context);
        MemoryKeyProvider keys = new MemoryKeyProvider();

        SessionCredentials.save(context, "alice", "secret-pass-123", keys);
        // Simulate hardware Keystore failure on next load.
        keys.failNextGet = true;
        assertThrows(GeneralSecurityException.class, () -> SessionCredentials.load(context, keys));
        assertTrue("broken alias must be deleted during self-recovery", keys.deleteCount >= 1);
        // Stored unreadable blob was cleared, so a subsequent load returns null cleanly without throwing.
        assertNull(SessionCredentials.load(context, keys));

        // Saving again after self-recovery succeeds cleanly with a fresh key.
        SessionCredentials.save(context, "alice", "recovered-pass", keys);
        SessionCredentials.Credentials loaded = SessionCredentials.load(context, keys);
        assertNotNull(loaded);
        assertEquals("recovered-pass", loaded.password());
    }
}
