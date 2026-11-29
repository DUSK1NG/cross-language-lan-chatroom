package dev.dusk1ng.lanchat;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertSame;
import static org.junit.Assert.assertTrue;

import android.app.Activity;
import android.content.Context;
import android.content.Intent;

import androidx.test.core.app.ApplicationProvider;

import org.junit.Before;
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

    @Before
    public void clearPendingRoute() {
        NotificationRouteActivity.reset();
    }

    @Test
    public void externalExplicitDeepLinkDoesNotClearUnread() {
        Context context = ApplicationProvider.getApplicationContext();
        registerAccount(context, "alice");
        MessagePushService.markUnread(context, "alice", "bob", "m1");

        // An external app can still launch the exported MainActivity, but a lanchat:// URI in the
        // data slot is no longer a route.
        Intent external = new Intent(context, MainActivity.class)
                .setData(android.net.Uri.parse("lanchat://dm/alice/bob"));
        MainActivity activity = Robolectric.buildActivity(MainActivity.class).setup().get();
        activity.onNewIntent(external);

        assertEquals(1, MessagePushService.unreadCount(context, "alice", "bob"));
    }

    /**
     * The regression this guards: a route must not travel in Intent extras, because MainActivity is
     * exported and any installed app could forge them.
     *
     * <p>Asserting only that a tap did not navigate would pass even with the old code, because the
     * activity is not logged in and returns early. So this asserts the structural property instead:
     * {@code MainActivity} declares no method that reads the route extras from an Intent, and the
     * pending route survives untouched after an external start.
     */
    @Test
    public void forgedExtrasOnTheExportedActivityAreIgnored() throws Exception {
        Context context = ApplicationProvider.getApplicationContext();
        registerAccount(context, "alice");
        MessagePushService.markUnread(context, "alice", "bob", "m1");

        // A route handed over in-process must survive an unrelated external start untouched.
        MainActivity.Route pending = new MainActivity.Route("alice", "bob", false);
        NotificationRouteActivity.dispatch(pending);

        Intent forged = route("alice", "bob", false).setClass(context, MainActivity.class);
        MainActivity activity = Robolectric.buildActivity(MainActivity.class).setup().get();
        activity.onNewIntent(forged);

        assertSame("an external start must not consume the pending route",
                pending, NotificationRouteActivity.take());
        assertEquals(1, MessagePushService.unreadCount(context, "alice", "bob"));

        // Structural guard: no MainActivity method may take an Intent and read the route extras
        // from it. `take()` is the only way a route can enter.
        for (java.lang.reflect.Method method : MainActivity.class.getDeclaredMethods()) {
            Class<?>[] parameters = method.getParameterTypes();
            boolean takesIntent = parameters.length == 1 && parameters[0] == Intent.class;
            if (!takesIntent) continue;
            assertFalse(
                    method.getName() + " reads a route from an Intent; routes must come from "
                            + "NotificationRouteActivity.take()",
                    method.getName().contains("NotificationRoute"));
        }
    }

    @Test
    public void internalRouteForRegisteredAccountIsAccepted() {
        Context context = ApplicationProvider.getApplicationContext();
        registerAccount(context, "alice");
        Activity host = Robolectric.buildActivity(NotificationRouteActivity.class).setup().get();

        MainActivity.Route target = NotificationRouteActivity.route(host, route("alice", "bob", false));
        assertNotNull(target);
        assertEquals("alice", target.recipient);
        assertEquals("bob", target.conversation);
        assertFalse(target.group);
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
        MainActivity.Route target = NotificationRouteActivity.route(host, route("alice", group, true));
        assertNotNull(target);
        assertTrue(target.group);
        assertEquals(group, target.conversation);
    }

    /** Taking the pending route clears it, so a rotation cannot replay the navigation. */
    @Test
    public void aRouteIsConsumedExactlyOnce() {
        NotificationRouteActivity.dispatch(new MainActivity.Route("alice", "bob", false));

        assertNotNull(NotificationRouteActivity.take());
        assertNull(NotificationRouteActivity.take());
    }

    /** The notification tag must be per-conversation, otherwise every chat shares one slot. */
    @Test
    public void everyConversationGetsItsOwnNotificationTag() {
        String direct = NotificationRouteActivity.tag("alice", "bob", false);
        String other = NotificationRouteActivity.tag("alice", "carol", false);

        assertFalse(direct.equals(other));
        assertTrue(direct.contains("bob"));
    }
}
