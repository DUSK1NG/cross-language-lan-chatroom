package dev.dusk1ng.lanchat;

import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.util.HexFormat;

public class Ed25519Test {
    private static byte[] hex(String text) {
        return HexFormat.of().parseHex(text);
    }

    @Test
    public void acceptsEverySignatureTheReferenceProduced() {
        for (MinisignVectors.Ed vector : MinisignVectors.ED) {
            assertTrue("length " + vector.length(),
                    Ed25519.verify(hex(vector.key()), MinisignVectors.message(vector.length()), hex(vector.signature())));
        }
    }

    @Test
    public void rejectsAChangedMessage() {
        MinisignVectors.Ed vector = MinisignVectors.ED[2];
        byte[] message = MinisignVectors.message(vector.length());
        message[10] ^= 1;
        assertFalse(Ed25519.verify(hex(vector.key()), message, hex(vector.signature())));
    }

    @Test
    public void rejectsAFlippedBitInEitherHalfOfTheSignature() {
        MinisignVectors.Ed vector = MinisignVectors.ED[1];
        byte[] message = MinisignVectors.message(vector.length());
        for (int index : new int[]{0, 31, 32, 63}) {
            byte[] signature = hex(vector.signature());
            signature[index] ^= 0x01;
            assertFalse("byte " + index, Ed25519.verify(hex(vector.key()), message, signature));
        }
    }

    @Test
    public void rejectsAnotherKey() {
        MinisignVectors.Ed signer = MinisignVectors.ED[1];
        MinisignVectors.Ed other = MinisignVectors.ED[2];
        assertFalse(Ed25519.verify(hex(other.key()), MinisignVectors.message(signer.length()), hex(signer.signature())));
    }

    @Test
    public void rejectsTheNonCanonicalTwinOfAValidSignature() {
        MinisignVectors.Ed twin = MinisignVectors.MALLEABLE;
        assertFalse(Ed25519.verify(hex(twin.key()), MinisignVectors.message(twin.length()), hex(twin.signature())));
    }

    @Test
    public void rejectsMalformedInputWithoutThrowing() {
        MinisignVectors.Ed vector = MinisignVectors.ED[1];
        byte[] message = MinisignVectors.message(vector.length());
        assertFalse(Ed25519.verify(new byte[31], message, hex(vector.signature())));
        assertFalse(Ed25519.verify(hex(vector.key()), message, new byte[63]));
        // A y coordinate at or above the field prime is not a point.
        byte[] notAPoint = new byte[32];
        java.util.Arrays.fill(notAPoint, (byte) 0xff);
        assertFalse(Ed25519.verify(notAPoint, message, hex(vector.signature())));
        assertFalse(Ed25519.verify(hex(vector.key()), message, new byte[64]));
    }
}
