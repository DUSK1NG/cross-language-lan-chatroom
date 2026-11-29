package dev.dusk1ng.lanchat;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;

/**
 * Internal trampoline that turns a notification tap into an explicit, in-app navigation.
 *
 * <p>The notification's {@link android.app.PendingIntent} targets this activity instead of
 * {@code MainActivity}. It is declared {@code android:exported="false"}, so no other app can start
 * it, and it carries the destination in internal extras rather than a {@code lanchat://} data URI.
 * That removes the previously reachable path where any installed app could fire a deep link at
 * {@code MainActivity} and drive the chat UI, clearing unread state for a conversation of its own
 * choosing.
 *
 * <p>A route is only forwarded when every field validates: the recipient must match the account
 * stored for push delivery, and the conversation must be either a valid user code or a valid group
 * id. Anything else is dropped without starting {@code MainActivity}.
 */
public class NotificationRouteActivity extends Activity {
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
        Intent target = route(this, source);
        if (target != null) startActivity(target);
    }

    /**
     * Builds the explicit {@code MainActivity} intent for a validated route, or {@code null} when
     * the incoming intent is not a well-formed internal route for the push-registered account.
     */
    static Intent route(Activity host, Intent source) {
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
        return new Intent(host, MainActivity.class)
                .addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP | Intent.FLAG_ACTIVITY_SINGLE_TOP)
                .putExtra(MainActivity.EXTRA_ROUTE_RECIPIENT, recipient)
                .putExtra(MainActivity.EXTRA_ROUTE_CONVERSATION, conversation)
                .putExtra(MainActivity.EXTRA_ROUTE_GROUP, group);
    }
}
