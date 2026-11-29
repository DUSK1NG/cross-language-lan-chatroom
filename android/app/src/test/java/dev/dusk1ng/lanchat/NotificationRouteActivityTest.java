package dev.dusk1ng.lanchat;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import android.app.Activity;
import android.content.Context;
import android.content.Intent;

import androidx.test.core.app.ApplicationProvider;

import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.Robolectric;
import org.robolectric.RobolectricTestRunner;

/** A notification route is only honoured for the account registered for push delivery. */
@RunWith(RobolectricTestRunner.class)
public class NotificationRouteActivityTest {

    private static Intent route(String recipient, String conversation, boolean group) {
        return new Intent()
                .putExtra(MainActivity.EXTRA_ROUTE_RECIPIENT, recipient)
                .putExtra(MainActivity.EXTRA_ROUTE_CONVERSATION, conversation)
                .putExtra(MainActivity.EXTRA_ROUTE_GROUP, group);
    }

    private static void registerAccount(Context context, String account) {
        context.getSharedPreferences(MessagePushService.PREFERENCES, Context.MODE_PRIVATE)
                .edit().putString(MessagePushService.ACCOUNT, account).commit();
    }

    @Test
    public void externalExplicitDeepLinkDoesNotClearUnread() {
        Context context = ApplicationProvider.getApplicationContext();
        registerAccount(context, "alice");
        MessagePushService.markUnread(context, "alice", "bob", "m1");

        // An external app can still launch the exported MainActivity, but a lanchat:// URI in the
        // data slot is no longer a route: MainActivity only reads internal extras.
        Intent external = new Intent(context, MainActivity.class)
                .setData(android.net.Uri.parse("lanchat://dm/alice/bob"));
        MainActivity activity = Robolectric.buildActivity(MainActivity.class).setup().get();
        activity.onNewIntent(external);

        assertTrue(MessagePushService.unreadCount(context, "alice", "bob") == 1);
    }

    @Test
    public void internalRouteForRegisteredAccountIsAccepted() {
        Context context = ApplicationProvider.getApplicationContext();
        registerAccount(context, "alice");
        Activity host = Robolectric.buildActivity(NotificationRouteActivity.class).setup().get();

        Intent target = NotificationRouteActivity.route(host, route("alice", "bob", false));
        assertNotNull(target);
        assertEquals(MainActivity.class.getName(), target.getComponent().getClassName());
        assertEquals("alice", target.getStringExtra(MainActivity.EXTRA_ROUTE_RECIPIENT));
        assertEquals("bob", target.getStringExtra(MainActivity.EXTRA_ROUTE_CONVERSATION));
    }

    @Test
    public void internalRouteForAnotherAccountIsDropped() {
        Context context = ApplicationProvider.getApplicationContext();
        registerAccount(context, "alice");
        Activity host = Robolectric.buildActivity(NotificationRouteActivity.class).setup().get();

        assertNull(NotificationRouteActivity.route(host, route("carol", "bob", false)));
        assertNull(NotificationRouteActivity.route(host, route("alice", "not a user code!", false)));
        assertNull(NotificationRouteActivity.route(host, route("alice", "not-a-group-uuid", true)));
        assertNull(NotificationRouteActivity.route(host, null));
    }

    @Test
    public void groupRouteRequiresAValidGroupId() {
        Context context = ApplicationProvider.getApplicationContext();
        registerAccount(context, "alice");
        Activity host = Robolectric.buildActivity(NotificationRouteActivity.class).setup().get();

        String group = "6f1c2a83-9b44-4d61-8f2e-1d3c5b7a9e02";
        Intent target = NotificationRouteActivity.route(host, route("alice", group, true));
        assertNotNull(target);
        assertTrue(target.getBooleanExtra(MainActivity.EXTRA_ROUTE_GROUP, false));
    }
}
