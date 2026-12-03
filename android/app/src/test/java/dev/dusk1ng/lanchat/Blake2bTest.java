package dev.dusk1ng.lanchat;

import static org.junit.Assert.assertEquals;

import org.junit.Test;

import java.util.HexFormat;

public class Blake2bTest {

    @Test
    public void matchesTheReferenceDigestsAtBlockBoundaries() {
        for (MinisignVectors.Blake vector : MinisignVectors.BLAKE) {
            byte[] digest = Blake2b.hash(MinisignVectors.pattern(vector.length()));
            assertEquals("length " + vector.length(), vector.hash(), HexFormat.of().formatHex(digest));
        }
    }

    @Test
    public void feedingTheDataInPiecesGivesTheSameDigest() {
        byte[] data = MinisignVectors.pattern(5000);
        Blake2b hash = new Blake2b();
        int[] cuts = {1, 127, 128, 129, 700, 4999};
        int from = 0;
        for (int cut : cuts) {
            hash.update(data, from, cut - from);
            from = cut;
        }
        hash.update(data, from, data.length - from);
        assertEquals(HexFormat.of().formatHex(Blake2b.hash(data)), HexFormat.of().formatHex(hash.digest()));
    }

    @Test
    public void emptyInputHasTheKnownDigest() {
        assertEquals("786a02f742015903c6c6fd852552d272912f4740e15847618a86e217f71f5419"
                        + "d25e1031afee585313896444934eb04b903a685b1448b755d56f701afe9be2ce",
                HexFormat.of().formatHex(Blake2b.hash(new byte[0])));
    }
}
