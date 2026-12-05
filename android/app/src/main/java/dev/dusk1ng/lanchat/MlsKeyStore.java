package dev.dusk1ng.lanchat;

import android.content.Context;
import android.content.SharedPreferences;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.util.Base64;

import org.json.JSONException;
import org.json.JSONObject;

import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.StandardCopyOption;
import java.security.GeneralSecurityException;
import java.security.Key;
import java.security.KeyStore;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.security.ProviderException;
import java.security.SecureRandom;
import java.util.Locale;

import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

/**
 * Persists encrypted per-identity MLS snapshots in app-private storage, wrapped by a random
 * 32-byte key sealed under AndroidKeyStore (AES-256-GCM).
 *
 * <p>If AndroidKeyStore becomes invalidated or the snapshot file is corrupted, only the affected
 * identity's MLS state file is replaced with a fresh keypair so the client can safely re-join
 * groups without touching any other local data.
 */
final class MlsKeyStore {
    private static final String ALIAS = "lan-chat-mls-wrap";
    private static final String PREFS = "mls-keys";
    private static final String WRAP_KEY_ENTRY = "wrapped_key";
    private static final int WRAP_KEY_BYTES = 32;
    private static final SecureRandom RANDOM = new SecureRandom();

    record LoadResult(long handle, boolean reset) {}

    interface KeyProvider {
        SecretKey getExistingKey() throws GeneralSecurityException, IOException;
        SecretKey generateKey() throws GeneralSecurityException, IOException;
        void deleteKey() throws GeneralSecurityException, IOException;
    }

    private static final KeyProvider ANDROID_KEYS = new KeyProvider() {
        private KeyStore open() throws GeneralSecurityException, IOException {
            KeyStore keys = KeyStore.getInstance("AndroidKeyStore");
            keys.load(null);
            return keys;
        }

        @Override
        public SecretKey getExistingKey() throws GeneralSecurityException, IOException {
            KeyStore keys = open();
            if (!keys.containsAlias(ALIAS)) return null;
            Key key = keys.getKey(ALIAS, null);
            return key instanceof SecretKey secret ? secret : null;
        }

        @Override
        public SecretKey generateKey() throws GeneralSecurityException, IOException {
            KeyGenerator generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore");
            generator.init(new KeyGenParameterSpec.Builder(
                    ALIAS, KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
                    .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                    .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                    .build());
            return generator.generateKey();
        }

        @Override
        public void deleteKey() throws GeneralSecurityException, IOException {
            KeyStore keys = open();
            if (keys.containsAlias(ALIAS)) keys.deleteEntry(ALIAS);
        }
    };

    private record WrapKeyState(byte[] wrapKey, boolean reset) {}

    private MlsKeyStore() {}

    static File snapshotFile(Context context, String identity) {
        return new File(context.getFilesDir(), "mls-state-" + sha256Hex(identity.toLowerCase(Locale.ROOT)) + ".enc");
    }

    static LoadResult loadOrReset(Context context, String identity) throws GeneralSecurityException, IOException {
        return loadOrReset(context, identity, ANDROID_KEYS, MlsCryptoBridge.defaultBackend());
    }

    static LoadResult loadOrReset(Context context, String identity, KeyProvider keys, MlsCryptoBridge.Backend backend)
            throws GeneralSecurityException, IOException {
        WrapKeyState wrap = loadOrCreateWrapKey(context, keys);
        File file = snapshotFile(context, identity);
        byte[] snapshot = null;
        if (wrap.reset()) {
            deleteQuietly(file);
        } else if (file.isFile()) {
            try {
                snapshot = Files.readAllBytes(file.toPath());
            } catch (IOException ignored) {
                deleteQuietly(file);
                snapshot = null;
            }
        }

        long[] pair = backend.recoverOrReset(identity, snapshot, wrap.wrapKey());
        if (pair == null || pair.length < 2) {
            throw new IOException("MLS 密钥恢复返回结果无效");
        }
        long handle = pair[0];
        boolean wasReset = wrap.reset() || pair[1] != 0L;
        if (wasReset || snapshot == null) {
            byte[] fresh = backend.exportSnapshot(handle, wrap.wrapKey());
            writeAtomically(file, fresh);
        }
        return new LoadResult(handle, wasReset);
    }

    static void saveSnapshot(Context context, String identity, long handle)
            throws GeneralSecurityException, IOException {
        saveSnapshot(context, identity, handle, ANDROID_KEYS, MlsCryptoBridge.defaultBackend());
    }

    static void saveSnapshot(Context context, String identity, long handle, KeyProvider keys,
                             MlsCryptoBridge.Backend backend) throws GeneralSecurityException, IOException {
        WrapKeyState wrap = loadOrCreateWrapKey(context, keys);
        byte[] snapshot = backend.exportSnapshot(handle, wrap.wrapKey());
        writeAtomically(snapshotFile(context, identity), snapshot);
    }

    static long resetLocalKeys(Context context, String identity) throws GeneralSecurityException, IOException {
        return resetLocalKeys(context, identity, ANDROID_KEYS, MlsCryptoBridge.defaultBackend());
    }

    static long resetLocalKeys(Context context, String identity, KeyProvider keys, MlsCryptoBridge.Backend backend)
            throws GeneralSecurityException, IOException {
        File file = snapshotFile(context, identity);
        deleteQuietly(file);
        deleteQuietly(new File(file.getParentFile(), file.getName() + ".tmp"));
        WrapKeyState wrap = loadOrCreateWrapKey(context, keys);
        long[] pair = backend.recoverOrReset(identity, null, wrap.wrapKey());
        if (pair == null || pair.length < 2) {
            throw new IOException("重置本地加密钥匙失败");
        }
        long handle = pair[0];
        byte[] fresh = backend.exportSnapshot(handle, wrap.wrapKey());
        writeAtomically(file, fresh);
        return handle;
    }

    static void resetLocalKeysAndRelease(Context context, String identity)
            throws GeneralSecurityException, IOException {
        resetLocalKeysAndRelease(context, identity, ANDROID_KEYS, MlsCryptoBridge.defaultBackend());
    }

    static void resetLocalKeysAndRelease(Context context, String identity, KeyProvider keys,
                                         MlsCryptoBridge.Backend backend) throws GeneralSecurityException, IOException {
        long handle = resetLocalKeys(context, identity, keys, backend);
        backend.free(handle);
    }

    private static WrapKeyState loadOrCreateWrapKey(Context context, KeyProvider keys)
            throws GeneralSecurityException, IOException {
        SharedPreferences prefs = storage(context);
        String encoded = prefs.getString(WRAP_KEY_ENTRY, null);
        if (encoded != null) {
            try {
                JSONObject envelope = new JSONObject(encoded);
                SecretKey key = keys.getExistingKey();
                if (key == null) throw new GeneralSecurityException("MLS 包装密钥不存在");
                byte[] iv = Base64.decode(envelope.getString("iv"), Base64.NO_WRAP);
                if (iv.length != 12) throw new IOException("MLS 包装密钥 IV 长度无效：" + iv.length);
                Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
                cipher.init(Cipher.DECRYPT_MODE, key, new GCMParameterSpec(128, iv));
                byte[] raw = cipher.doFinal(Base64.decode(envelope.getString("data"), Base64.NO_WRAP));
                if (raw.length != WRAP_KEY_BYTES) throw new IOException("MLS 包装密钥长度无效：" + raw.length);
                return new WrapKeyState(raw, false);
            } catch (GeneralSecurityException | ProviderException | IllegalArgumentException | IOException | JSONException ignored) {
                clearPrefsQuietly(context);
                deleteKeyQuietly(keys);
                byte[] fresh = generateAndStoreWrapKey(context, keys);
                return new WrapKeyState(fresh, true);
            }
        }
        byte[] fresh = generateAndStoreWrapKey(context, keys);
        return new WrapKeyState(fresh, false);
    }

    private static byte[] generateAndStoreWrapKey(Context context, KeyProvider keys)
            throws GeneralSecurityException, IOException {
        byte[] raw = new byte[WRAP_KEY_BYTES];
        RANDOM.nextBytes(raw);
        try {
            SecretKey key = keys.getExistingKey();
            if (key == null) key = keys.generateKey();
            encryptAndStoreWrapKey(context, raw, key);
            return raw;
        } catch (GeneralSecurityException | ProviderException firstError) {
            deleteKeyQuietly(keys);
            try {
                SecretKey fresh = keys.generateKey();
                encryptAndStoreWrapKey(context, raw, fresh);
                return raw;
            } catch (ProviderException retryError) {
                throw new GeneralSecurityException("重建 MLS 包装密钥失败", retryError);
            }
        }
    }

    private static void encryptAndStoreWrapKey(Context context, byte[] raw, SecretKey key)
            throws GeneralSecurityException, IOException {
        try {
            Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
            cipher.init(Cipher.ENCRYPT_MODE, key);
            String encoded = new JSONObject()
                    .put("iv", Base64.encodeToString(cipher.getIV(), Base64.NO_WRAP))
                    .put("data", Base64.encodeToString(cipher.doFinal(raw), Base64.NO_WRAP))
                    .toString();
            if (!storage(context).edit().putString(WRAP_KEY_ENTRY, encoded).commit()) {
                throw new IOException("MLS 包装密钥写入失败");
            }
        } catch (JSONException error) {
            throw new IOException("MLS 包装密钥编码失败", error);
        }
    }

    private static void writeAtomically(File target, byte[] data) throws IOException {
        File parent = target.getParentFile();
        if (parent != null && !parent.exists() && !parent.mkdirs() && !parent.isDirectory()) {
            throw new IOException("无法创建 MLS 密钥目录");
        }
        File temp = new File(parent, target.getName() + ".tmp");
        Files.write(temp.toPath(), data);
        Files.move(temp.toPath(), target.toPath(), StandardCopyOption.REPLACE_EXISTING);
    }

    private static SharedPreferences storage(Context context) {
        return context.getSharedPreferences(PREFS, Context.MODE_PRIVATE);
    }

    private static void clearPrefsQuietly(Context context) {
        try {
            storage(context).edit().clear().commit();
        } catch (RuntimeException ignored) {
            // Best-effort cleanup during self-recovery.
        }
    }

    private static void deleteKeyQuietly(KeyProvider keys) {
        try {
            keys.deleteKey();
        } catch (GeneralSecurityException | IOException | RuntimeException ignored) {
            // Best-effort cleanup during self-recovery.
        }
    }

    private static void deleteQuietly(File file) {
        try {
            if (file.exists()) Files.deleteIfExists(file.toPath());
        } catch (IOException | RuntimeException ignored) {
            // Best-effort cleanup during self-recovery.
        }
    }

    private static String sha256Hex(String value) {
        try {
            byte[] digest = MessageDigest.getInstance("SHA-256")
                    .digest(value.getBytes(StandardCharsets.UTF_8));
            StringBuilder out = new StringBuilder(digest.length * 2);
            for (byte b : digest) out.append(String.format(Locale.ROOT, "%02x", b & 0xff));
            return out.toString();
        } catch (NoSuchAlgorithmException error) {
            throw new IllegalStateException("设备不支持 SHA-256", error);
        }
    }
}
