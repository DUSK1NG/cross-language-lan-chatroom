package dev.dusk1ng.lanchat;

import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.security.SignatureException;
import java.util.Arrays;
import java.util.Base64;

/**
 * Verifies minisign signatures as the Tauri CLI writes them: the same check the desktop updater
 * runs with the {@code minisign-verify} crate, with the legacy unhashed algorithm refused.
 *
 * A signature has two parts: one over the BLAKE2b-512 hash of the file, and a second over that
 * signature plus the trusted comment. The trusted comment carries {@code version:X.Y.Z}, which is
 * what ties a signed file to one release.
 */
final class Minisign {
    private static final String TRUSTED_PREFIX = "trusted comment: ";

    private Minisign() {}

    static final class PublicKey {
        private final byte[] keyId;
        private final byte[] key;

        private PublicKey(byte[] keyId, byte[] key) {
            this.keyId = keyId;
            this.key = key;
        }

        /**
         * Accepts the key file as the Tauri CLI prints it (base64 of the two-line minisign file), the
         * file itself, the bare {@code RW...} line, or that line wrapped in base64 again.
         */
        static PublicKey parse(String text) throws SignatureException {
            String current = text == null ? "" : text.strip();
            for (int layer = 0; layer < 3; layer++) {
                if (current.indexOf('\n') >= 0) current = lastLine(current);
                byte[] bytes = decode(current, "公钥格式无效");
                if (bytes.length == 42) {
                    if (bytes[0] != 'E' || bytes[1] != 'd') throw new SignatureException("公钥算法不受支持");
                    return new PublicKey(Arrays.copyOfRange(bytes, 2, 10), Arrays.copyOfRange(bytes, 10, 42));
                }
                current = new String(bytes, StandardCharsets.UTF_8).strip();
            }
            throw new SignatureException("公钥格式无效");
        }
    }

    static final class Signature {
        private final boolean prehashed;
        private final byte[] keyId;
        private final byte[] signature;
        private final String trustedComment;
        private final byte[] globalSignature;

        private Signature(boolean prehashed, byte[] keyId, byte[] signature, String trustedComment, byte[] globalSignature) {
            this.prehashed = prehashed;
            this.keyId = keyId;
            this.signature = signature;
            this.trustedComment = trustedComment;
            this.globalSignature = globalSignature;
        }

        /** Accepts the signature file, or that file wrapped in base64 as {@code tauri signer sign} writes it. */
        static Signature parse(String text) throws SignatureException {
            String file = text == null ? "" : text.strip();
            if (!file.startsWith("untrusted comment:")) {
                file = new String(decode(file, "签名格式无效"), StandardCharsets.UTF_8);
            }
            String[] lines = file.strip().split("\r?\n", -1);
            if (lines.length < 4 || !lines[0].startsWith("untrusted comment:") || !lines[2].startsWith(TRUSTED_PREFIX)) {
                throw new SignatureException("签名格式无效");
            }
            byte[] first = decode(lines[1].strip(), "签名格式无效");
            byte[] global = decode(lines[3].strip(), "签名格式无效");
            if (first.length != 74 || global.length != 64 || first[0] != 'E' || (first[1] != 'D' && first[1] != 'd')) {
                throw new SignatureException("签名格式无效");
            }
            return new Signature(first[1] == 'D', Arrays.copyOfRange(first, 2, 10), Arrays.copyOfRange(first, 10, 74),
                    lines[2].substring(TRUSTED_PREFIX.length()), global);
        }

        String trustedComment() {
            return trustedComment;
        }

        /** The {@code version:X.Y.Z} the signer bound into the trusted comment, or null when there is none. */
        String version() {
            for (String field : trustedComment.split("\t")) {
                if (field.startsWith("version:")) return field.substring("version:".length());
            }
            return null;
        }
    }

    static String verify(PublicKey key, Signature signature, byte[] data) throws SignatureException {
        try {
            return verify(key, signature, new ByteArrayInputStream(data));
        } catch (IOException error) {
            throw new IllegalStateException("reading from memory cannot fail", error);
        }
    }

    /**
     * Checks both signatures and returns the version bound in the trusted comment (null if absent).
     * The caller must compare it with the version it expects: a valid signature on an older release
     * is still a valid signature.
     */
    static String verify(PublicKey key, Signature signature, InputStream data) throws IOException, SignatureException {
        if (!signature.prehashed) throw new SignatureException("签名算法不受支持");
        if (!Arrays.equals(key.keyId, signature.keyId)) throw new SignatureException("签名不是用内置公钥签的");
        Blake2b hash = new Blake2b();
        byte[] buffer = new byte[64 * 1024];
        for (int read = data.read(buffer); read >= 0; read = data.read(buffer)) hash.update(buffer, 0, read);
        if (!Ed25519.verify(key.key, hash.digest(), signature.signature)) {
            throw new SignatureException("文件与签名不匹配");
        }
        byte[] comment = signature.trustedComment.getBytes(StandardCharsets.UTF_8);
        byte[] signed = new byte[signature.signature.length + comment.length];
        System.arraycopy(signature.signature, 0, signed, 0, signature.signature.length);
        System.arraycopy(comment, 0, signed, signature.signature.length, comment.length);
        if (!Ed25519.verify(key.key, signed, signature.globalSignature)) {
            throw new SignatureException("签名里的备注被改动过");
        }
        return signature.version();
    }

    private static String lastLine(String text) {
        String[] lines = text.split("\r?\n");
        for (int i = lines.length - 1; i >= 0; i--) {
            if (!lines[i].isBlank()) return lines[i].strip();
        }
        return "";
    }

    private static byte[] decode(String text, String message) throws SignatureException {
        try {
            return Base64.getDecoder().decode(text);
        } catch (IllegalArgumentException error) {
            throw new SignatureException(message);
        }
    }
}
