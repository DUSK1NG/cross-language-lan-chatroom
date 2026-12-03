package dev.dusk1ng.lanchat;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertThrows;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.io.IOException;
import java.net.URI;

/** The same rules as the desktop updater's mirror module: a mirror is only a transport. */
public class UpdateMirrorTest {
    private static final URI OFFICIAL = URI.create(
            "https://github.com/DUSK1NG/cross-language-lan-chatroom/releases/download/v1.5.0/LANChat-Android-arm64.apk");
    private static final URI CHANNEL = URI.create(
            "https://github.com/DUSK1NG/cross-language-lan-chatroom/releases/latest/download/latest-android.json");

    @Test
    public void sourceNamesAreExact() throws IOException {
        assertEquals(UpdateSource.GITHUB, UpdateSource.parse("github"));
        assertEquals(UpdateSource.MIRROR, UpdateSource.parse("mirror"));
        assertThrows(IOException.class, () -> UpdateSource.parse("GitHub"));
        assertThrows(IOException.class, () -> UpdateSource.parse(""));
        assertThrows(IOException.class, () -> UpdateSource.parse(null));
    }

    @Test
    public void theDefaultPrefixIsUsedUnlessOverridden() throws IOException {
        assertEquals("https://dl.dusk1ng.dev/", UpdateMirror.DEFAULT_PREFIX);
        UpdateMirror.Prefix standard = UpdateMirror.Prefix.of(null);
        assertEquals(URI.create(UpdateMirror.DEFAULT_PREFIX), standard.url());
        assertFalse(standard.overridden());
        assertFalse(UpdateMirror.Prefix.of("  ").overridden());
        assertTrue(UpdateMirror.Prefix.of("https://mirror.example/gh/").overridden());
    }

    @Test
    public void thePrefixMustBeAPlainHttpsDirectory() {
        for (String bad : new String[]{"http://dl.example/", "https://dl.example/dir", "https://user@dl.example/",
                "https://dl.example/?x=1", "https://dl.example/#x", "ftp://dl.example/", "not a url", "dl.example/"}) {
            assertThrows(bad, IOException.class, () -> UpdateMirror.Prefix.of(bad));
        }
    }

    @Test
    public void theGithubSourceNeverTouchesTheMirror() throws IOException {
        UpdateMirror.Prefix prefix = UpdateMirror.Prefix.of(null);
        assertEquals(CHANNEL, UpdateMirror.manifestEndpoint(UpdateSource.GITHUB, CHANNEL, prefix));
        assertEquals(OFFICIAL, UpdateMirror.downloadUri(UpdateSource.GITHUB, OFFICIAL,
                "https://evil.example/LANChat-Android-arm64.apk", prefix));
    }

    @Test
    public void theMirrorSourcePrefixesTheOfficialUrl() throws IOException {
        UpdateMirror.Prefix prefix = UpdateMirror.Prefix.of(null);
        assertEquals("https://dl.dusk1ng.dev/" + CHANNEL,
                UpdateMirror.manifestEndpoint(UpdateSource.MIRROR, CHANNEL, prefix).toString());
        assertEquals("https://dl.dusk1ng.dev/" + OFFICIAL,
                UpdateMirror.downloadUri(UpdateSource.MIRROR, OFFICIAL, null, prefix).toString());
    }

    @Test
    public void theManifestsMirrorLinkIsUsedWhenItNamesTheSameInstaller() throws IOException {
        UpdateMirror.Prefix prefix = UpdateMirror.Prefix.of(null);
        String advertised = "https://mirror.example/v1.5.0/LANChat-Android-arm64.apk";
        assertEquals(advertised, UpdateMirror.downloadUri(UpdateSource.MIRROR, OFFICIAL, advertised, prefix).toString());
        for (String bad : new String[]{"http://mirror.example/v1.5.0/LANChat-Android-arm64.apk",
                "https://mirror.example/v1.5.0/Other.apk", "https://user@mirror.example/v1.5.0/LANChat-Android-arm64.apk",
                "garbage"}) {
            assertThrows(bad, IOException.class, () -> UpdateMirror.downloadUri(UpdateSource.MIRROR, OFFICIAL, bad, prefix));
        }
    }

    @Test
    public void anExplicitPrefixBeatsTheManifestLink() throws IOException {
        UpdateMirror.Prefix prefix = UpdateMirror.Prefix.of("https://mine.example/");
        URI uri = UpdateMirror.downloadUri(UpdateSource.MIRROR, OFFICIAL,
                "https://mirror.example/v1.5.0/LANChat-Android-arm64.apk", prefix);
        assertTrue(uri.toString().startsWith("https://mine.example/https://github.com/"));
    }

    @Test
    public void aNonHttpsOfficialUrlIsRefusedForBothSources() throws IOException {
        URI plain = URI.create("http://github.com/x/LANChat-Android-arm64.apk");
        UpdateMirror.Prefix prefix = UpdateMirror.Prefix.of(null);
        assertThrows(IOException.class, () -> UpdateMirror.downloadUri(UpdateSource.GITHUB, plain, null, prefix));
        assertThrows(IOException.class, () -> UpdateMirror.downloadUri(UpdateSource.MIRROR, plain, null, prefix));
        assertThrows(IOException.class, () -> UpdateMirror.manifestEndpoint(UpdateSource.MIRROR, plain, prefix));
    }
}
