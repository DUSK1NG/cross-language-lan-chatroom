package dev.dusk1ng.lanchat;

import static org.junit.Assert.assertEquals;
import static org.robolectric.Shadows.shadowOf;

import android.Manifest;
import android.app.Application;
import android.app.Notification;
import android.app.NotificationManager;
import android.content.Context;

import androidx.test.core.app.ApplicationProvider;

import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;

import java.util.Map;

/** A push notification names the conversation once unlocked; the lock screen only says a message arrived. */
@RunWith(RobolectricTestRunner.class)
public class NotificationContentTest {

    @Test
    public void unlockedTitleIsThePeerNameAndTheLockScreenVersionIsGeneric() {
        Application context = ApplicationProvider.getApplicationContext();
        shadowOf(context).grantPermissions(Manifest.permission.POST_NOTIFICATIONS);
        context.getSharedPreferences(MessagePushService.PREFERENCES, Context.MODE_PRIVATE)
                .edit().putBoolean(MessagePushService.ENABLED, true).commit();
        MessagePushService.rememberNames(context, "alice", Map.of("bob", "Bobby"));

        MessagePushService.show(context, "Alice", "Bob", false);

        Notification posted = shadowOf(context.getSystemService(NotificationManager.class)).getAllNotifications().get(0);
        assertEquals("Bobby", posted.extras.getCharSequence(Notification.EXTRA_TITLE).toString());
        assertEquals("收到新消息", posted.extras.getCharSequence(Notification.EXTRA_TEXT).toString());
        assertEquals(Notification.VISIBILITY_PRIVATE, posted.visibility);
        assertEquals("LAN Chat", posted.publicVersion.extras.getCharSequence(Notification.EXTRA_TITLE).toString());
        assertEquals("收到新消息", posted.publicVersion.extras.getCharSequence(Notification.EXTRA_TEXT).toString());
    }
}
