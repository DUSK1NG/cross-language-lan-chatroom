package dev.dusk1ng.lanchat;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertThrows;

import org.junit.Test;

import java.io.ByteArrayInputStream;
import java.nio.charset.StandardCharsets;
import java.security.SignatureException;
import java.util.Base64;

/** The signature, public key and payload come from the pinned Tauri signer, the same one releases use. */
public class MinisignTest {
    private final byte[] payload = MinisignVectors.pattern(5000);

    private static String decoded(String wrapped) {
        return new String(Base64.getDecoder().decode(wrapped), StandardCharsets.UTF_8);
    }

    private static String wrapped(String text) {
        return Base64.getEncoder().encodeToString(text.getBytes(StandardCharsets.UTF_8));
    }

    @Test
    public void verifiesATauriSignatureAndReturnsTheSignedVersion() throws Exception {
        Minisign.PublicKey key = Minisign.PublicKey.parse(MinisignVectors.PUBLIC_KEY);
        Minisign.Signature signature = Minisign.Signature.parse(MinisignVectors.PAYLOAD_SIGNATURE);

        assertEquals("1.4.9", Minisign.verify(key, signature, new ByteArrayInputStream(payload)));
        assertEquals("1.4.9", signature.version());
    }

    @Test
    public void acceptsThePublicKeyInEitherOfItsOtherSpellings() throws Exception {
        String file = decoded(MinisignVectors.PUBLIC_KEY);
        String keyLine = file.strip().lines().reduce((first, second) -> second).orElseThrow();
        Minisign.Signature signature = Minisign.Signature.parse(MinisignVectors.PAYLOAD_SIGNATURE);

        for (String spelling : new String[]{file, keyLine, wrapped(keyLine)}) {
            assertEquals(spelling, "1.4.9", Minisign.verify(Minisign.PublicKey.parse(spelling), signature, payload));
        }
    }

    @Test
    public void acceptsTheSignatureFileUnwrapped() throws Exception {
        Minisign.PublicKey key = Minisign.PublicKey.parse(MinisignVectors.PUBLIC_KEY);
        Minisign.Signature signature = Minisign.Signature.parse(decoded(MinisignVectors.PAYLOAD_SIGNATURE));
        assertEquals("1.4.9", Minisign.verify(key, signature, payload));
    }

    @Test
    public void rejectsChangedBytes() throws Exception {
        Minisign.PublicKey key = Minisign.PublicKey.parse(MinisignVectors.PUBLIC_KEY);
        Minisign.Signature signature = Minisign.Signature.parse(MinisignVectors.PAYLOAD_SIGNATURE);
        byte[] changed = payload.clone();
        changed[4999] ^= 1;
        assertThrows(SignatureException.class, () -> Minisign.verify(key, signature, changed));
        assertThrows(SignatureException.class, () -> Minisign.verify(key, signature, new byte[0]));
    }

    @Test
    public void rejectsASignatureMadeByAnotherKey() throws Exception {
        Minisign.PublicKey other = Minisign.PublicKey.parse(MinisignVectors.OTHER_PUBLIC_KEY);
        Minisign.Signature signature = Minisign.Signature.parse(MinisignVectors.PAYLOAD_SIGNATURE);
        assertThrows(SignatureException.class, () -> Minisign.verify(other, signature, payload));
    }

    @Test
    public void rejectsAnEditedTrustedComment() throws Exception {
        // The version in the trusted comment is what ties a signature to one release; changing it
        // must break the global signature rather than slip through.
        String edited = decoded(MinisignVectors.PAYLOAD_SIGNATURE).replace("version:1.4.9", "version:9.9.9");
        Minisign.PublicKey key = Minisign.PublicKey.parse(MinisignVectors.PUBLIC_KEY);
        Minisign.Signature signature = Minisign.Signature.parse(edited);
        assertEquals("9.9.9", signature.version());
        assertThrows(SignatureException.class, () -> Minisign.verify(key, signature, payload));
    }

    @Test
    public void rejectsTheLegacyUnhashedAlgorithm() throws Exception {
        // Tauri signatures are prehashed ("ED"). A legacy "Ed" signature is refused outright.
        String[] lines = decoded(MinisignVectors.PAYLOAD_SIGNATURE).split("\n");
        byte[] raw = Base64.getDecoder().decode(lines[1]);
        raw[1] = 'd';
        lines[1] = Base64.getEncoder().encodeToString(raw);
        Minisign.PublicKey key = Minisign.PublicKey.parse(MinisignVectors.PUBLIC_KEY);
        Minisign.Signature signature = Minisign.Signature.parse(String.join("\n", lines));
        assertThrows(SignatureException.class, () -> Minisign.verify(key, signature, payload));
    }

    @Test
    public void rejectsMalformedKeysAndSignatures() {
        for (String bad : new String[]{"", "not base64 at all!", "dW50cnVzdGVk", wrapped("untrusted comment: x\nAAAA\n")}) {
            assertThrows(bad, SignatureException.class, () -> Minisign.PublicKey.parse(bad));
        }
        for (String bad : new String[]{"", "garbage", wrapped("untrusted comment: x\nAAAA\ntrusted comment: y\nBBBB\n"),
                wrapped("untrusted comment: x\n")}) {
            assertThrows(bad, SignatureException.class, () -> Minisign.Signature.parse(bad));
        }
    }

    @Test
    public void aSignatureWithoutAVersionReportsNone() throws Exception {
        String text = decoded(MinisignVectors.PAYLOAD_SIGNATURE).replace("\tversion:1.4.9", "");
        assertEquals(null, Minisign.Signature.parse(text).version());
    }
}
