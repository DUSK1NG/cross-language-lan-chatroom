package dev.dusk1ng.lanchat;

import java.io.IOException;

/**
 * JNI bridge to the shared Rust {@code lan-chat-client-core} MLS & recovery backup engine
 * compiled into {@code liblanchat_transport.so}.
 *
 * <p>Native loading is deferred inside {@link NativeHolder} so JVM/Robolectric unit tests can
 * supply a fake {@link Backend} without loading the Android ARM64 shared library.
 */
final class MlsCryptoBridge {
    interface Backend {
        long init(String identity) throws IOException;
        long[] recoverOrReset(String identity, byte[] snapshot, byte[] wrapKey) throws IOException;
        byte[] exportSnapshot(long handle, byte[] wrapKey) throws IOException;
        byte[] keyPackage(long handle) throws IOException;
        void create(long handle, String groupId) throws IOException;
        void join(long handle, String groupId, byte[] welcome) throws IOException;
        void handleProposal(long handle, String groupId, byte[] proposal) throws IOException;
        void handleCommit(long handle, String groupId, byte[] commit) throws IOException;
        byte[] protectText(long handle, String groupId, byte[] plaintext) throws IOException;
        byte[] unprotectText(long handle, String groupId, byte[] ciphertext, String expectedSender) throws IOException;
        byte[] exportFileKey(long handle, String groupId, String attachmentId) throws IOException;
        long epoch(long handle, String groupId) throws IOException;
        void free(long handle);
        String generateRecoveryCode() throws IOException;
        String sealBackup(String userCode, String recoveryCode, byte[] plaintext) throws IOException;
        byte[] openBackup(String userCode, String recoveryCode, String blobJson) throws IOException;
    }

    private static final class NativeHolder {
        static {
            System.loadLibrary("lanchat_transport");
        }

        static final Backend INSTANCE = new Backend() {
            @Override
            public long init(String identity) throws IOException {
                return nativeInit(identity);
            }

            @Override
            public long[] recoverOrReset(String identity, byte[] snapshot, byte[] wrapKey) throws IOException {
                return nativeRecoverOrReset(identity, snapshot, wrapKey);
            }

            @Override
            public byte[] exportSnapshot(long handle, byte[] wrapKey) throws IOException {
                return nativeExportSnapshot(handle, wrapKey);
            }

            @Override
            public byte[] keyPackage(long handle) throws IOException {
                return nativeKeyPackage(handle);
            }

            @Override
            public void create(long handle, String groupId) throws IOException {
                nativeCreate(handle, groupId);
            }

            @Override
            public void join(long handle, String groupId, byte[] welcome) throws IOException {
                nativeJoin(handle, groupId, welcome);
            }

            @Override
            public void handleProposal(long handle, String groupId, byte[] proposal) throws IOException {
                nativeHandleProposal(handle, groupId, proposal);
            }

            @Override
            public void handleCommit(long handle, String groupId, byte[] commit) throws IOException {
                nativeHandleCommit(handle, groupId, commit);
            }

            @Override
            public byte[] protectText(long handle, String groupId, byte[] plaintext) throws IOException {
                return nativeProtectText(handle, groupId, plaintext);
            }

            @Override
            public byte[] unprotectText(long handle, String groupId, byte[] ciphertext, String expectedSender) throws IOException {
                return nativeUnprotectText(handle, groupId, ciphertext, expectedSender);
            }

            @Override
            public byte[] exportFileKey(long handle, String groupId, String attachmentId) throws IOException {
                return nativeExportFileKey(handle, groupId, attachmentId);
            }

            @Override
            public long epoch(long handle, String groupId) throws IOException {
                return nativeEpoch(handle, groupId);
            }

            @Override
            public void free(long handle) {
                nativeFree(handle);
            }

            @Override
            public String generateRecoveryCode() throws IOException {
                return nativeGenerateRecoveryCode();
            }

            @Override
            public String sealBackup(String userCode, String recoveryCode, byte[] plaintext) throws IOException {
                return nativeSealBackup(userCode, recoveryCode, plaintext);
            }

            @Override
            public byte[] openBackup(String userCode, String recoveryCode, String blobJson) throws IOException {
                return nativeOpenBackup(userCode, recoveryCode, blobJson);
            }
        };
    }

    private MlsCryptoBridge() {}

    static Backend defaultBackend() {
        return NativeHolder.INSTANCE;
    }

    private static native long nativeInit(String identity) throws IOException;
    private static native long[] nativeRecoverOrReset(String identity, byte[] snapshot, byte[] wrapKey) throws IOException;
    private static native byte[] nativeExportSnapshot(long handle, byte[] wrapKey) throws IOException;
    private static native byte[] nativeKeyPackage(long handle) throws IOException;
    private static native void nativeCreate(long handle, String groupId) throws IOException;
    private static native void nativeJoin(long handle, String groupId, byte[] welcome) throws IOException;
    private static native void nativeHandleProposal(long handle, String groupId, byte[] proposal) throws IOException;
    private static native void nativeHandleCommit(long handle, String groupId, byte[] commit) throws IOException;
    private static native byte[] nativeProtectText(long handle, String groupId, byte[] plaintext) throws IOException;
    private static native byte[] nativeUnprotectText(long handle, String groupId, byte[] ciphertext, String expectedSender) throws IOException;
    private static native byte[] nativeExportFileKey(long handle, String groupId, String attachmentId) throws IOException;
    private static native long nativeEpoch(long handle, String groupId) throws IOException;
    private static native void nativeFree(long handle);
    private static native String nativeGenerateRecoveryCode() throws IOException;
    private static native String nativeSealBackup(String userCode, String recoveryCode, byte[] plaintext) throws IOException;
    private static native byte[] nativeOpenBackup(String userCode, String recoveryCode, String blobJson) throws IOException;
}
