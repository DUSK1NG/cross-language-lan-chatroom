package dev.dusk1ng.lanchat;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertThrows;
import static org.junit.Assert.assertTrue;

import android.content.Context;

import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;

import java.io.IOException;

/** Verifies Android LAN join URI parsing, 4-digit certificate check code validation, and SHA-256 pinning. */
@RunWith(RobolectricTestRunner.class)
public class LanModeSupportTest {

    private static final class StubJoinBackend implements MlsCryptoBridge.Backend {
        @Override
        public String parseJoinUri(String uri) throws IOException {
            if (!uri.startsWith("lanchat://join?v=1&")) throw new IOException("不是有效的 lanchat://join 邀请链接");
            return "{\"host\":\"192.168.1.5\",\"port\":8888,\"code\":\"AB3D\",\"fingerprint\":\"0429\",\"name\":\"房主\"}";
        }

        @Override public String certInfo(byte[] der) { return "{\"sha256\":\"" + "a".repeat(64) + "\",\"code\":\"0429\"}"; }
        @Override public long init(String identity) { return 0; }
        @Override public long[] recoverOrReset(String identity, byte[] snapshot, byte[] wrapKey) { return new long[]{0, 0}; }
        @Override public byte[] exportSnapshot(long handle, byte[] wrapKey) { return new byte[0]; }
        @Override public byte[] keyPackage(long handle) { return new byte[0]; }
        @Override public void create(long handle, String groupId) {}
        @Override public void join(long handle, String groupId, byte[] welcome) {}
        @Override public void handleProposal(long handle, String groupId, byte[] proposal) {}
        @Override public void handleCommit(long handle, String groupId, byte[] commit) {}
        @Override public byte[] protectText(long handle, String groupId, byte[] plaintext) { return new byte[0]; }
        @Override public byte[] unprotectText(long handle, String groupId, byte[] ciphertext, String expectedSender) { return new byte[0]; }
        @Override public byte[] exportFileKey(long handle, String groupId, String attachmentId) { return new byte[0]; }
        @Override public long epoch(long handle, String groupId) { return -1; }
        @Override public void free(long handle) {}
        @Override public String generateRecoveryCode() { return ""; }
        @Override public String sealBackup(String userCode, String recoveryCode, byte[] plaintext) { return ""; }
        @Override public byte[] openBackup(String userCode, String recoveryCode, String blobJson) { return new byte[0]; }
        @Override public String addStaged(long handle, String groupId, byte[] keyPackage, String expectedMember) { return "{}"; }
        @Override public String removeStaged(long handle, String groupId, String member) { return "{}"; }
        @Override public long applyPendingCommit(long handle, String groupId) { return 0; }
        @Override public void discardPending(long handle, String groupId) {}
        @Override public String members(long handle, String groupId) { return "[]"; }
        @Override public void dropGroup(long handle, String groupId) {}
    }

    @Test
    public void parsesValidJoinLinkAndRejectsInvalidScheme() throws Exception {
        StubJoinBackend backend = new StubJoinBackend();
        LanModeSupport.JoinLink link = LanModeSupport.parseJoinLink(
                "lanchat://join?v=1&host=192.168.1.5&port=8888&code=ab3d&fp=0429", backend);
        assertEquals("192.168.1.5", link.host());
        assertEquals(8888, link.port());
        assertEquals("AB3D", link.code());
        assertEquals("0429", link.fingerprint());
        assertEquals("房主", link.name());

        assertThrows(IOException.class, () -> LanModeSupport.parseJoinLink("https://evil.example", backend));
    }

    @Test
    public void enforcesFourDigitCheckCodeAndSha256HostPinning() throws Exception {
        Context context = RuntimeEnvironment.getApplication();
        ChatConnection.Endpoint endpoint = new ChatConnection.Endpoint("192.168.1.5", 8888);
        LanModeSupport.forgetPin(context, endpoint);

        LanModeSupport.CertInfo first = new LanModeSupport.CertInfo("a".repeat(64), "0429");
        // Mismatched 4-digit check code from QR code must be blocked immediately.
        assertThrows(IOException.class, () -> LanModeSupport.verifyPinStatus(context, endpoint, first, "9999"));

        // First contact with matching 4-digit code requires explicit user confirmation (returns false).
        assertFalse(LanModeSupport.verifyPinStatus(context, endpoint, first, "0429"));

        // After user confirms and remembers pin, subsequent connections succeed automatically.
        LanModeSupport.rememberPin(context, endpoint, first.sha256());
        assertTrue(LanModeSupport.verifyPinStatus(context, endpoint, first, "0429"));

        // Changed certificate (even with colliding 4-digit code!) is strictly rejected by full SHA-256 pin!
        LanModeSupport.CertInfo mitm = new LanModeSupport.CertInfo("b".repeat(64), "0429");
        IOException mismatch = assertThrows(IOException.class,
                () -> LanModeSupport.verifyPinStatus(context, endpoint, mitm, "0429"));
        assertTrue(mismatch.getMessage().contains("不一致"));
    }
}
