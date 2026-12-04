package dev.dusk1ng.lanchat;

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertThrows;
import static org.junit.Assert.assertTrue;

import org.json.JSONObject;
import org.junit.After;
import org.junit.Before;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;

import java.io.File;
import java.io.IOException;
import java.net.URI;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.function.LongConsumer;

/**
 * The signature, key and bytes are the real ones from the Tauri signer ({@link MinisignVectors}):
 * the payload is signed as version 1.4.9, so a release 1.4.9 verifies and every other claim does not.
 */
@RunWith(RobolectricTestRunner.class)
public class UpdateControllerTest {
    private static final String APK_NAME = "LANChat-Android-arm64.apk";
    private static final String OFFICIAL =
            "https://github.com/DUSK1NG/cross-language-lan-chatroom/releases/download/v1.4.9/" + APK_NAME;
    private static final String MIRRORED = "https://dl.dusk1ng.dev/" + OFFICIAL;
    private static final URI CHANNEL = URI.create(UpdateController.CHANNEL);

    private final byte[] payload = MinisignVectors.pattern(5000);
    private final Map<URI, byte[]> served = new HashMap<>();
    private final List<URI> requested = new ArrayList<>();
    private File directory;

    private final UpdateController.Http http = new UpdateController.Http() {
        @Override public byte[] getBytes(URI uri, int maxBytes) throws IOException {
            requested.add(uri);
            byte[] body = served.get(uri);
            if (body == null) throw new IOException("404 " + uri);
            return body;
        }

        @Override public void download(URI uri, File target, long maxBytes, LongConsumer progress) throws IOException {
            requested.add(uri);
            byte[] body = served.get(uri);
            if (body == null) throw new IOException("404 " + uri);
            if (body.length > maxBytes) throw new IOException("too large");
            Files.write(target.toPath(), body);
            progress.accept(body.length);
        }
    };

    @Before
    public void setUp() throws Exception {
        directory = Files.createTempDirectory("update-test").toFile();
    }

    @After
    public void tearDown() {
        File[] files = directory.listFiles();
        if (files != null) for (File file : files) file.delete();
        directory.delete();
    }

    private String manifest(String version, String signature) throws Exception {
        return new JSONObject().put("version", version).put("notes", "新增入房码。")
                .put("platforms", new JSONObject().put("android-arm64", new JSONObject()
                        .put("url", OFFICIAL).put("mirror_url", MIRRORED)
                        .put("signature", signature).put("size", payload.length))).toString();
    }

    private UpdateController controller(String publicKey, String current) {
        return new UpdateController(http, publicKey, current, null);
    }

    private void serve(String version) throws Exception {
        served.put(CHANNEL, manifest(version, MinisignVectors.PAYLOAD_SIGNATURE).getBytes("UTF-8"));
        served.put(URI.create(OFFICIAL), payload);
        served.put(URI.create(MIRRORED), payload);
    }

    @Test
    public void findsANewerReleaseOnGithub() throws Exception {
        serve("1.4.9");

        UpdateController.Available found = controller(MinisignVectors.PUBLIC_KEY, "1.4.8").check(UpdateSource.GITHUB);

        assertNotNull(found);
        assertEquals("1.4.9", found.release().version());
        assertEquals("新增入房码。", found.release().notes());
        assertEquals(UpdateSource.GITHUB, found.source());
        assertEquals(URI.create(OFFICIAL), found.downloadUri());
        assertEquals(List.of(CHANNEL), requested);
    }

    @Test
    public void asksTheMirrorForTheManifestAndUsesItsDownloadLink() throws Exception {
        serve("1.4.9");
        URI mirroredChannel = URI.create("https://dl.dusk1ng.dev/" + CHANNEL);
        served.put(mirroredChannel, served.get(CHANNEL));

        UpdateController.Available found = controller(MinisignVectors.PUBLIC_KEY, "1.4.8").check(UpdateSource.MIRROR);

        assertEquals(List.of(mirroredChannel), requested);
        assertEquals(UpdateSource.MIRROR, found.source());
        assertEquals(URI.create(MIRRORED), found.downloadUri());
    }

    @Test
    public void anExplicitMirrorPrefixIsUsedForBoth() throws Exception {
        serve("1.4.9");
        URI channel = URI.create("https://mine.example/" + CHANNEL);
        served.put(channel, served.get(CHANNEL));

        UpdateController.Available found = new UpdateController(http, MinisignVectors.PUBLIC_KEY, "1.4.8", "https://mine.example/")
                .check(UpdateSource.MIRROR);

        assertEquals(List.of(channel), requested);
        assertEquals(URI.create("https://mine.example/" + OFFICIAL), found.downloadUri());
    }

    @Test
    public void saysNothingIsNewWhenTheAppIsCurrentOrAhead() throws Exception {
        serve("1.4.9");
        assertNull(controller(MinisignVectors.PUBLIC_KEY, "1.4.9").check(UpdateSource.GITHUB));
        assertNull(controller(MinisignVectors.PUBLIC_KEY, "1.5.0").check(UpdateSource.GITHUB));
    }

    @Test
    public void refusesToCheckWithoutAnEmbeddedPublicKey() throws Exception {
        serve("1.4.9");
        IOException error = assertThrows(IOException.class, () -> controller("", "1.4.8").check(UpdateSource.GITHUB));
        assertTrue(error.getMessage(), error.getMessage().contains("公钥"));
        assertTrue("it must not even ask the network", requested.isEmpty());
    }

    @Test
    public void aBrokenManifestOrServerIsAnError() throws Exception {
        assertThrows(IOException.class, () -> controller(MinisignVectors.PUBLIC_KEY, "1.4.8").check(UpdateSource.GITHUB));
        served.put(CHANNEL, "{".getBytes("UTF-8"));
        assertThrows(IOException.class, () -> controller(MinisignVectors.PUBLIC_KEY, "1.4.8").check(UpdateSource.GITHUB));
    }

    @Test
    public void downloadsAndVerifiesAGenuineRelease() throws Exception {
        serve("1.4.9");
        UpdateController controller = controller(MinisignVectors.PUBLIC_KEY, "1.4.8");
        UpdateController.Available found = controller.check(UpdateSource.GITHUB);
        List<Long> progress = new ArrayList<>();

        File apk = controller.download(found, directory, progress::add);

        assertArrayEquals(payload, Files.readAllBytes(apk.toPath()));
        assertEquals(directory, apk.getParentFile());
        assertEquals(List.of(5000L), progress);
        assertEquals("only the verified file is left", List.of(apk.getName()), List.of(directory.list()));
    }

    @Test
    public void deletesBytesThatDoNotMatchTheSignature() throws Exception {
        serve("1.4.9");
        UpdateController controller = controller(MinisignVectors.PUBLIC_KEY, "1.4.8");
        UpdateController.Available found = controller.check(UpdateSource.GITHUB);
        byte[] tampered = payload.clone();
        tampered[100] ^= 1;
        served.put(URI.create(OFFICIAL), tampered);

        IOException error = assertThrows(IOException.class, () -> controller.download(found, directory, bytes -> { }));

        assertTrue(error.getMessage(), error.getMessage().contains("签名"));
        assertEquals("nothing may be left to install", 0, directory.list().length);
    }

    @Test
    public void rejectsAnOldSignedFileAdvertisedAsANewRelease() throws Exception {
        // The signature is genuine, but for 1.4.9; the manifest claims 1.4.10 for the same bytes.
        served.put(CHANNEL, manifest("1.4.10", MinisignVectors.PAYLOAD_SIGNATURE).getBytes("UTF-8"));
        served.put(URI.create(OFFICIAL), payload);
        UpdateController controller = controller(MinisignVectors.PUBLIC_KEY, "1.4.8");
        UpdateController.Available found = controller.check(UpdateSource.GITHUB);

        IOException error = assertThrows(IOException.class, () -> controller.download(found, directory, bytes -> { }));

        assertTrue(error.getMessage(), error.getMessage().contains("版本"));
        assertEquals(0, directory.list().length);
    }

    @Test
    public void rejectsAFileSignedByAnotherKeyOnEitherSource() throws Exception {
        serve("1.4.9");
        UpdateController.Available github = controller(MinisignVectors.OTHER_PUBLIC_KEY, "1.4.8").check(UpdateSource.GITHUB);
        assertThrows(IOException.class,
                () -> controller(MinisignVectors.OTHER_PUBLIC_KEY, "1.4.8").download(github, directory, bytes -> { }));
        served.put(URI.create("https://dl.dusk1ng.dev/" + CHANNEL), served.get(CHANNEL));
        UpdateController.Available mirror = controller(MinisignVectors.OTHER_PUBLIC_KEY, "1.4.8").check(UpdateSource.MIRROR);
        assertThrows(IOException.class,
                () -> controller(MinisignVectors.OTHER_PUBLIC_KEY, "1.4.8").download(mirror, directory, bytes -> { }));
        assertEquals(0, directory.list().length);
    }

    @Test
    public void aMirrorThatServesTamperedBytesIsCaughtToo() throws Exception {
        serve("1.4.9");
        served.put(URI.create("https://dl.dusk1ng.dev/" + CHANNEL), served.get(CHANNEL));
        UpdateController controller = controller(MinisignVectors.PUBLIC_KEY, "1.4.8");
        UpdateController.Available found = controller.check(UpdateSource.MIRROR);
        byte[] tampered = payload.clone();
        tampered[0] ^= 1;
        served.put(URI.create(MIRRORED), tampered);

        assertThrows(IOException.class, () -> controller.download(found, directory, bytes -> { }));
        assertEquals(0, directory.list().length);
    }

    @Test
    public void aShortOrFailedDownloadLeavesNothingBehind() throws Exception {
        serve("1.4.9");
        UpdateController controller = controller(MinisignVectors.PUBLIC_KEY, "1.4.8");
        UpdateController.Available found = controller.check(UpdateSource.GITHUB);

        served.put(URI.create(OFFICIAL), new byte[10]);
        assertThrows(IOException.class, () -> controller.download(found, directory, bytes -> { }));
        served.remove(URI.create(OFFICIAL));
        assertThrows(IOException.class, () -> controller.download(found, directory, bytes -> { }));

        assertFalse(directory.list().length > 0);
    }
}
