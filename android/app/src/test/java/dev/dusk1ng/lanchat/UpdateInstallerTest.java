package dev.dusk1ng.lanchat;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

import android.content.Context;
import android.content.Intent;

import androidx.test.core.app.ApplicationProvider;

import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;

import java.io.File;
import java.nio.file.Files;

@RunWith(RobolectricTestRunner.class)
public class UpdateInstallerTest {
    private final Context context = ApplicationProvider.getApplicationContext();

    @Test
    public void updatesLiveInTheirOwnCacheFolder() {
        assertEquals(new File(context.getCacheDir(), "updates"), UpdateInstaller.directory(context));
    }

    @Test
    public void handsTheVerifiedPackageToTheSystemInstallerThroughTheFileProvider() throws Exception {
        File directory = UpdateInstaller.directory(context);
        assertTrue(directory.mkdirs() || directory.isDirectory());
        File apk = new File(directory, "LANChat-update.apk");
        Files.write(apk.toPath(), new byte[]{1, 2, 3});

        Intent intent = UpdateInstaller.installIntent(context, apk);

        assertEquals(Intent.ACTION_VIEW, intent.getAction());
        assertEquals("application/vnd.android.package-archive", intent.getType());
        assertEquals(context.getPackageName() + ".files", intent.getData().getAuthority());
        assertEquals("content", intent.getData().getScheme());
        assertTrue(intent.getData().getPath().endsWith("/LANChat-update.apk"));
        assertTrue((intent.getFlags() & Intent.FLAG_GRANT_READ_URI_PERMISSION) != 0);
    }

    @Test
    public void sendsTheUserToTheInstallPermissionScreenOfThisApp() {
        Intent intent = UpdateInstaller.permissionIntent(context);

        assertEquals(android.provider.Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, intent.getAction());
        assertEquals("package:" + context.getPackageName(), intent.getDataString());
    }

    @Test
    public void clearsOldDownloads() throws Exception {
        File directory = UpdateInstaller.directory(context);
        directory.mkdirs();
        Files.write(new File(directory, "LANChat-update.apk").toPath(), new byte[]{1});
        Files.write(new File(directory, "stale.part").toPath(), new byte[]{1});

        UpdateInstaller.clear(context);

        String[] left = directory.list();
        assertEquals(0, left == null ? 0 : left.length);
    }
}
