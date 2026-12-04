package dev.dusk1ng.lanchat;

import java.math.BigInteger;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.Arrays;

/**
 * Ed25519 signature verification (RFC 8032, section 5.1.7) with the strict checks: the public key
 * and R must be canonical curve points and S must be below the group order, so a signature cannot
 * be re-encoded into a second valid one. Only verification exists here, so nothing handles secrets
 * and the arithmetic does not need to run in constant time.
 *
 * Android's own Ed25519 provider starts at API 33; the app supports API 28.
 */
final class Ed25519 {
    private static final BigInteger P = BigInteger.ONE.shiftLeft(255).subtract(BigInteger.valueOf(19));
    private static final BigInteger L = BigInteger.ONE.shiftLeft(252)
            .add(new BigInteger("27742317777372353535851937790883648493"));
    private static final BigInteger D = BigInteger.valueOf(-121665)
            .multiply(BigInteger.valueOf(121666).modInverse(P)).mod(P);
    private static final BigInteger D2 = D.shiftLeft(1).mod(P);
    private static final BigInteger SQRT_M1 = BigInteger.TWO.modPow(P.subtract(BigInteger.ONE).shiftRight(2), P);
    private static final Point BASE = basePoint();

    private Ed25519() {}

    /** Extended homogeneous coordinates; x = X/Z, y = Y/Z, T = XY/Z. */
    private record Point(BigInteger x, BigInteger y, BigInteger z, BigInteger t) {
        static final Point IDENTITY = new Point(BigInteger.ZERO, BigInteger.ONE, BigInteger.ONE, BigInteger.ZERO);

        Point add(Point other) {
            BigInteger a = y.subtract(x).multiply(other.y.subtract(other.x)).mod(P);
            BigInteger b = y.add(x).multiply(other.y.add(other.x)).mod(P);
            BigInteger c = t.multiply(D2).multiply(other.t).mod(P);
            BigInteger d = z.shiftLeft(1).multiply(other.z).mod(P);
            BigInteger e = b.subtract(a);
            BigInteger f = d.subtract(c);
            BigInteger g = d.add(c);
            BigInteger h = b.add(a);
            return new Point(e.multiply(f).mod(P), g.multiply(h).mod(P), f.multiply(g).mod(P), e.multiply(h).mod(P));
        }

        Point multiply(BigInteger scalar) {
            Point result = IDENTITY;
            Point addend = this;
            for (int bit = 0; bit < scalar.bitLength(); bit++) {
                if (scalar.testBit(bit)) result = result.add(addend);
                addend = addend.add(addend);
            }
            return result;
        }

        boolean sameAs(Point other) {
            return x.multiply(other.z).subtract(other.x.multiply(z)).mod(P).signum() == 0
                    && y.multiply(other.z).subtract(other.y.multiply(z)).mod(P).signum() == 0;
        }
    }

    private static Point basePoint() {
        BigInteger y = BigInteger.valueOf(4).multiply(BigInteger.valueOf(5).modInverse(P)).mod(P);
        return decode(littleEndian(y.toByteArray(), 32));
    }

    private static byte[] littleEndian(byte[] bigEndian, int length) {
        byte[] out = new byte[length];
        for (int i = 0; i < bigEndian.length && i < length + 1; i++) {
            int value = bigEndian[bigEndian.length - 1 - i] & 0xff;
            if (i < length) out[i] = (byte) value;
        }
        return out;
    }

    private static BigInteger fromLittleEndian(byte[] bytes, int offset, int length) {
        byte[] reversed = new byte[length];
        for (int i = 0; i < length; i++) reversed[length - 1 - i] = bytes[offset + i];
        return new BigInteger(1, reversed);
    }

    /** Returns null when the 32 bytes are not the canonical encoding of a point on the curve. */
    private static Point decode(byte[] encoded) {
        boolean odd = (encoded[31] & 0x80) != 0;
        byte[] masked = encoded.clone();
        masked[31] &= 0x7f;
        BigInteger y = fromLittleEndian(masked, 0, 32);
        if (y.compareTo(P) >= 0) return null;
        BigInteger y2 = y.multiply(y).mod(P);
        BigInteger numerator = y2.subtract(BigInteger.ONE).mod(P);
        BigInteger denominator = D.multiply(y2).add(BigInteger.ONE).mod(P);
        BigInteger x2 = numerator.multiply(denominator.modInverse(P)).mod(P);
        BigInteger x = x2.modPow(P.add(BigInteger.valueOf(3)).shiftRight(3), P);
        if (x.multiply(x).subtract(x2).mod(P).signum() != 0) x = x.multiply(SQRT_M1).mod(P);
        if (x.multiply(x).subtract(x2).mod(P).signum() != 0) return null;
        if (x.signum() == 0 && odd) return null;
        if (x.testBit(0) != odd) x = P.subtract(x);
        return new Point(x, y, BigInteger.ONE, x.multiply(y).mod(P));
    }

    static boolean verify(byte[] publicKey, byte[] message, byte[] signature) {
        if (publicKey == null || message == null || signature == null
                || publicKey.length != 32 || signature.length != 64) {
            return false;
        }
        Point a = decode(publicKey);
        Point r = decode(Arrays.copyOfRange(signature, 0, 32));
        if (a == null || r == null) return false;
        BigInteger s = fromLittleEndian(signature, 32, 32);
        if (s.compareTo(L) >= 0) return false;
        try {
            MessageDigest sha512 = MessageDigest.getInstance("SHA-512");
            sha512.update(signature, 0, 32);
            sha512.update(publicKey);
            sha512.update(message);
            BigInteger k = fromLittleEndian(sha512.digest(), 0, 64).mod(L);
            return BASE.multiply(s).sameAs(r.add(a.multiply(k)));
        } catch (NoSuchAlgorithmException error) {
            throw new IllegalStateException("SHA-512 is part of every Java runtime", error);
        }
    }
}
