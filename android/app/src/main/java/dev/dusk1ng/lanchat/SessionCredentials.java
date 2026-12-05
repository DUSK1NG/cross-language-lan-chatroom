package dev.dusk1ng.lanchat;

import android.content.Context;
import android.content.SharedPreferences;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.util.Base64;

import org.json.JSONException;
import org.json.JSONObject;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import java.security.Key;
import java.security.KeyStore;
import java.security.ProviderException;

import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

final class SessionCredentials {
    private static final String ALIAS = "lan-chat-sign-in";
    record Credentials(String username, String password) {}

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
            generator.init(new KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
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

    private static SharedPreferences storage(Context context) {
        return context.getSharedPreferences("sign-in", Context.MODE_PRIVATE);
    }

    private static void clearQuietly(Context context) {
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

    static Credentials load(Context context) throws GeneralSecurityException, IOException, JSONException {
        return load(context, ANDROID_KEYS);
    }

    static Credentials load(Context context, KeyProvider keys)
            throws GeneralSecurityException, IOException, JSONException {
        String encoded = storage(context).getString("encrypted", null);
        if (encoded == null) return null;
        try {
            JSONObject envelope = new JSONObject(encoded);
            SecretKey key = keys.getExistingKey();
            if (key == null) throw new GeneralSecurityException("登录加密密钥不存在");
            byte[] iv = Base64.decode(envelope.getString("iv"), Base64.NO_WRAP);
            if (iv.length != 12) throw new IOException("登录凭据 IV 长度无效：" + iv.length);
            Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
            cipher.init(Cipher.DECRYPT_MODE, key, new GCMParameterSpec(128, iv));
            byte[] plain = cipher.doFinal(Base64.decode(envelope.getString("data"), Base64.NO_WRAP));
            JSONObject value = new JSONObject(new String(plain, StandardCharsets.UTF_8));
            String username = value.getString("username");
            String password = value.getString("password");
            if (username.isEmpty() || password.isEmpty()) throw new IOException("已保存的账号或密码为空");
            return new Credentials(username, password);
        } catch (GeneralSecurityException | ProviderException error) {
            // Self-heal invalidated/corrupted Keystore state and drop unreadable credentials so the next sign-in succeeds.
            clearQuietly(context);
            deleteKeyQuietly(keys);
            if (error instanceof GeneralSecurityException security) throw security;
            throw new GeneralSecurityException("登录加密密钥已失效，已重置", error);
        } catch (IllegalArgumentException error) {
            clearQuietly(context);
            throw new IOException("登录凭据编码无效", error);
        } catch (IOException | JSONException error) {
            clearQuietly(context);
            throw error;
        }
    }

    static void save(Context context, String username, String password)
            throws GeneralSecurityException, IOException, JSONException {
        save(context, username, password, ANDROID_KEYS);
    }

    static void save(Context context, String username, String password, KeyProvider keys)
            throws GeneralSecurityException, IOException, JSONException {
        try {
            SecretKey key = keys.getExistingKey();
            if (key == null) key = keys.generateKey();
            encryptAndStore(context, username, password, key);
        } catch (GeneralSecurityException | ProviderException firstError) {
            // An existing Keystore alias can become permanently invalidated after lock-screen or OS updates;
            // delete and regenerate once before failing.
            deleteKeyQuietly(keys);
            try {
                SecretKey fresh = keys.generateKey();
                encryptAndStore(context, username, password, fresh);
            } catch (ProviderException retryError) {
                throw new GeneralSecurityException("重建登录加密密钥失败", retryError);
            }
        }
    }

    private static void encryptAndStore(Context context, String username, String password, SecretKey key)
            throws GeneralSecurityException, IOException, JSONException {
        Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
        cipher.init(Cipher.ENCRYPT_MODE, key);
        byte[] clear = new JSONObject().put("username", username).put("password", password)
                .toString().getBytes(StandardCharsets.UTF_8);
        String encoded = new JSONObject()
                .put("iv", Base64.encodeToString(cipher.getIV(), Base64.NO_WRAP))
                .put("data", Base64.encodeToString(cipher.doFinal(clear), Base64.NO_WRAP))
                .toString();
        if (!storage(context).edit().putString("encrypted", encoded).commit()) {
            throw new IOException("登录凭据写入失败");
        }
    }

    static void clear(Context context) {
        if (!storage(context).edit().clear().commit()) throw new IllegalStateException("登录凭据删除失败");
    }
}
