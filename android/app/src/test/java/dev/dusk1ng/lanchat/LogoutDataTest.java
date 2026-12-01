package dev.dusk1ng.lanchat;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import android.content.Context;
import android.content.SharedPreferences;

import androidx.test.core.app.ApplicationProvider;

import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;

import java.io.File;
import java.io.IOException;
import java.nio.file.Files;

/** Signing out must leave no unsent text, draft, unread marker or chat image of that account on the device. */
@RunWith(RobolectricTestRunner.class)
public class LogoutDataTest {

    @Test
    public void logoutRemovesThatAccountsDataAndCachedFiles() throws IOException {
        Context context = ApplicationProvider.getApplicationContext();
        SharedPreferences preferences = context.getSharedPreferences(MessagePushService.PREFERENCES, Context.MODE_PRIVATE);
        preferences.edit()
                .putString("outbox:alice:m1", "{\"text\":\"unsent\"}")
                .putString("draft:alice:bob", "draft text")
                .putString("outbox:carol:m2", "{\"text\":\"other account\"}")
                .putString("draft:carol:bob", "other draft")
                .putString("peer-name:alice:bob", "Bobby")
                .putString("peer-name:carol:bob", "Bobby")
                .commit();
        MessagePushService.markUnread(context, "alice", "bob", "m1");
        MessagePushService.markUnread(context, "carol", "bob", "m2");
        File cache = context.getCacheDir();
        File image = new File(cache, "YWxpY2U.image");
        File upload = new File(cache, "upload-1.part");
        File shared = new File(cache, "shared-images");
        Files.write(image.toPath(), new byte[]{1});
        Files.write(upload.toPath(), new byte[]{1});
        Files.createDirectories(shared.toPath());
        Files.write(new File(shared, "YWxpY2U.image.png").toPath(), new byte[]{1});

        assertEquals(0, MainActivity.clearLocalData(context, "Alice"));

        for (String key : preferences.getAll().keySet()) {
            assertFalse(key, key.startsWith("outbox:alice:") || key.startsWith("draft:alice:") || key.startsWith("unread:alice:")
                    || key.startsWith("peer-name:alice:"));
        }
        assertFalse(image.exists());
        assertFalse(upload.exists());
        assertFalse(shared.exists());
        assertTrue(preferences.contains("outbox:carol:m2"));
        assertTrue(preferences.contains("draft:carol:bob"));
        assertTrue(preferences.contains("peer-name:carol:bob"));
        assertEquals(1, MessagePushService.unreadCount(context, "carol", "bob"));
    }
}
