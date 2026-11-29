package dev.dusk1ng.lanchat;

import android.app.Activity;
import android.content.Context;
import android.content.Intent;
import android.os.Bundle;

/**
 * Internal trampoline that turns a notification tap into an in-app navigation.
 *
 * <p>The notification's {@link android.app.PendingIntent} targets this activity instead of
 * {@code MainActivity}. It is declared {@code android:exported="false"}, so no other app can start
 * it, and it never puts the destination into an {@link Intent}: the validated route is handed over
 * in-process through {@link #dispatch}/{@link #take}. That matters because {@code MainActivity} is
 * exported (it carries the LAUNCHER filter), so any extras it reads from an Intent could also be
 * forged by an installed app. Keeping the route out of the Intent removes that surface entirely.
 *
 * <p>A route is only forwarded when every field validates: the recipient must match the account
 * stored for push delivery, and the conversation must be either a valid user code or a valid group
 * id. Anything else is dropped without starting {@code MainActivity}.
 */
public class NotificationRouteActivity extends Activity {
    /** Pending route, consumed exactly once by {@link MainActivity}. Guarded by the class lock. */
    private static MainActivity.Route pending;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        forward(getIntent());
        finish();
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        forward(intent);
        finish();
    }

    private void forward(Intent source) {
        MainActivity.Route route = route(this, source);
        if (route == null) return;
        dispatch(route);
        startActivity(new Intent(this, MainActivity.class)
                .addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP | Intent.FLAG_ACTIVITY_SINGLE_TOP));
    }

    /** Stores the route for the next {@code MainActivity} start. A newer tap wins. */
    static void dispatch(MainActivity.Route route) {
        synchronized (NotificationRouteActivity.class) {
            pending = route;
        }
    }

    /** Returns and clears the pending route, so a rotation or resume cannot replay it. */
    static MainActivity.Route take() {
        synchronized (NotificationRouteActivity.class) {
            MainActivity.Route route = pending;
            pending = null;
            return route;
        }
    }

    /** Test hook: forget any route left behind by another case. */
    static void reset() {
        synchronized (NotificationRouteActivity.class) {
            pending = null;
        }
    }

    /**
     * Validates the incoming route against the push-registered account, or returns {@code null}
     * when the intent is not a well-formed internal route.
     */
    static MainActivity.Route route(Activity host, Intent source) {
        if (source == null) return null;
        String recipient = source.getStringExtra(MainActivity.EXTRA_ROUTE_RECIPIENT);
        String conversation = source.getStringExtra(MainActivity.EXTRA_ROUTE_CONVERSATION);
        boolean group = source.getBooleanExtra(MainActivity.EXTRA_ROUTE_GROUP, false);
        if (!MessagePushService.validUserCode(recipient) || conversation == null) return null;

        String account = host.getSharedPreferences(MessagePushService.PREFERENCES, MODE_PRIVATE)
                .getString(MessagePushService.ACCOUNT, null);
        if (!recipient.equalsIgnoreCase(account)) return null;

        if (group) {
            if (!MessagePushService.validGroupId(conversation)) return null;
        } else if (!MessagePushService.validUserCode(conversation)) {
            return null;
        }
        return new MainActivity.Route(recipient, conversation, group);
    }

    /** Same notification tag the push service uses, so a tap clears exactly its own slot. */
    static String tag(String recipient, String conversation, boolean group) {
        return new android.net.Uri.Builder().scheme("lanchat")
                .authority(group ? "group" : "dm")
                .appendPath(recipient.toLowerCase(java.util.Locale.ROOT))
                .appendPath(conversation.toLowerCase(java.util.Locale.ROOT))
                .build().toString();
    }
}
