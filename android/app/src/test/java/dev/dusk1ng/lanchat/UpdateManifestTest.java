package dev.dusk1ng.lanchat;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertThrows;

import org.json.JSONObject;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;

import java.io.IOException;

@RunWith(RobolectricTestRunner.class)
public class UpdateManifestTest {
    private static final String URL =
            "https://github.com/DUSK1NG/cross-language-lan-chatroom/releases/download/v1.5.0/LANChat-Android-arm64.apk";

    private static JSONObject valid() throws Exception {
        return new JSONObject()
                .put("version", "1.5.0")
                .put("pub_date", "2026-12-03T00:00:00.000Z")
                .put("notes", "新增入房码。")
                .put("platforms", new JSONObject().put("android-arm64", new JSONObject()
                        .put("url", URL)
                        .put("mirror_url", "https://dl.dusk1ng.dev/" + URL)
                        .put("signature", "c2lnbmF0dXJl")
                        .put("size", 12345)));
    }

    private static JSONObject platform(JSONObject manifest) throws Exception {
        return manifest.getJSONObject("platforms").getJSONObject("android-arm64");
    }

    @Test
    public void readsTheReleaseAGoodManifestDescribes() throws Exception {
        UpdateManifest.Release release = UpdateManifest.parse(valid().toString());

        assertEquals("1.5.0", release.version());
        assertEquals("新增入房码。", release.notes());
        assertEquals(URL, release.url().toString());
        assertEquals("https://dl.dusk1ng.dev/" + URL, release.mirrorUrl());
        assertEquals("c2lnbmF0dXJl", release.signature());
        assertEquals(12345, release.size());
    }

    @Test
    public void theMirrorLinkAndTheNotesAreOptional() throws Exception {
        JSONObject manifest = valid();
        platform(manifest).remove("mirror_url");
        manifest.remove("notes");

        UpdateManifest.Release release = UpdateManifest.parse(manifest.toString());

        assertNull(release.mirrorUrl());
        assertEquals("", release.notes());
    }

    @Test
    public void refusesAnythingThatIsNotAnUpdateForThisApp() throws Exception {
        String[][] edits = {
                {"version", "1.5"}, {"version", "01.5.0"}, {"version", "1.5.0-rc.1"}, {"version", ""},
        };
        for (String[] edit : edits) {
            JSONObject manifest = valid().put(edit[0], edit[1]);
            assertThrows(edit[1], IOException.class, () -> UpdateManifest.parse(manifest.toString()));
        }
        for (String url : new String[]{"http://github.com/x/LANChat-Android-arm64.apk",
                "https://github.com/x/Other.apk", "https://user@github.com/x/LANChat-Android-arm64.apk", "nonsense"}) {
            JSONObject manifest = valid();
            platform(manifest).put("url", url);
            assertThrows(url, IOException.class, () -> UpdateManifest.parse(manifest.toString()));
        }
        for (long size : new long[]{0, -1, UpdateManifest.MAX_APK_BYTES + 1}) {
            JSONObject manifest = valid();
            platform(manifest).put("size", size);
            assertThrows("size " + size, IOException.class, () -> UpdateManifest.parse(manifest.toString()));
        }
        JSONObject badSignature = valid();
        platform(badSignature).put("signature", "not base64!");
        assertThrows(IOException.class, () -> UpdateManifest.parse(badSignature.toString()));
        JSONObject missingPlatform = valid();
        missingPlatform.getJSONObject("platforms").remove("android-arm64");
        assertThrows(IOException.class, () -> UpdateManifest.parse(missingPlatform.toString()));
        assertThrows(IOException.class, () -> UpdateManifest.parse("not json"));
        assertThrows(IOException.class, () -> UpdateManifest.parse("[]"));
    }

    @Test
    public void acceptsBothLegacyAndRebrandedLetsChatApkNames() throws Exception {
        String letsChatUrl =
                "https://github.com/DUSK1NG/cross-language-lan-chatroom/releases/download/v2.0.0/LetsChat-Android-arm64.apk";
        JSONObject manifest = valid().put("version", "2.0.0");
        platform(manifest).put("url", letsChatUrl).put("mirror_url", "https://dl.dusk1ng.dev/" + letsChatUrl);
        UpdateManifest.Release release = UpdateManifest.parse(manifest.toString());
        assertEquals("2.0.0", release.version());
        assertEquals(letsChatUrl, release.url().toString());
    }

    @Test
    public void releaseVersionsAreStrictAndOrdered() throws IOException {
        assertEquals("1.4.7", UpdateManifest.releaseVersion("0.4.7"));
        assertEquals("1.4.20", UpdateManifest.releaseVersion("0.4.20"));
        assertEquals("2.0.0", UpdateManifest.releaseVersion("2.0.0"));
        assertEquals("2.1.3", UpdateManifest.releaseVersion("2.1.3"));
        for (String bad : new String[]{"0.5.7", "1.4.7", "0.4", "0.4.07", "dev", ""}) {
            assertThrows(bad, IOException.class, () -> UpdateManifest.releaseVersion(bad));
        }
        assertEquals(true, UpdateManifest.isNewer("1.4.10", "1.4.9"));
        assertEquals(true, UpdateManifest.isNewer("1.5.0", "1.4.99"));
        assertEquals(true, UpdateManifest.isNewer("2.0.0", "1.4.3"));
        assertEquals(false, UpdateManifest.isNewer("1.4.9", "1.4.9"));
        assertEquals(false, UpdateManifest.isNewer("1.4.8", "1.4.9"));
    }
}
