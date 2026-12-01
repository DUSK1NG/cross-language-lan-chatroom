package dev.dusk1ng.lanchat;

import android.Manifest;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.os.Build;

import java.util.Map;
import java.util.Collections;
import java.util.HashSet;
import java.util.Locale;
import java.util.Set;
import java.util.regex.Pattern;

import com.google.firebase.messaging.FirebaseMessagingService;
import com.google.firebase.messaging.RemoteMessage;

public final class MessagePushService extends FirebaseMessagingService {
    static final String PREFERENCES = "lan-chat";
    static final String ENABLED = "message-notifications";
    static final String ACCOUNT = "notification-account";
    static volatile boolean foregroundConnected;
    private static final Pattern USER_CODE = Pattern.compile("[A-Za-z0-9]{3,16}");
    private static final Pattern GROUP_ID = Pattern.compile("[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}");

    static boolean hasPermission(Context context) {
        return Build.VERSION.SDK_INT < 33 || context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)
                == PackageManager.PERMISSION_GRANTED;
    }

    @Override
    public void onMessageReceived(RemoteMessage message) {
        if (foregroundConnected || !getSharedPreferences(PREFERENCES, MODE_PRIVATE).getBoolean(ENABLED, false)) return;
        Map<String, String> data = message.getData();
        String recipient = data.get("recipient");
        if (!validUserCode(recipient) || !recipient.equalsIgnoreCase(
                getSharedPreferences(PREFERENCES, MODE_PRIVATE).getString(ACCOUNT, null))) return;
        if ("direct_message".equals(data.get("type"))) {
            String sender = data.get("sender");
            String id = data.get("message_id");
            if (!validUserCode(sender) || id == null || id.isEmpty()) return;
            markUnread(this, recipient, sender, id);
            show(this, recipient, sender, false);
        } else if ("group_message".equals(data.get("type"))) {
            String group = data.get("groupId");
            String sender = data.get("senderUserCode");
            String id = data.get("messageId");
            if (!validGroupId(group) || !validUserCode(sender) || id == null || id.isEmpty()) return;
            markUnread(this, recipient, group, sender.toLowerCase(Locale.ROOT) + ":" + id);
            show(this, recipient, group, true);
        }
    }

    static boolean validUserCode(String code) {
        return code != null && USER_CODE.matcher(code).matches();
    }

    static boolean validGroupId(String id) {
        return id != null && GROUP_ID.matcher(id).matches();
    }

    static void clearGroup(Context context, String recipient, String group) {
        markRead(context, recipient, group);
        // Must match the tag `show` used, or the notification survives opening the group.
        context.getSystemService(NotificationManager.class)
                .cancel(NotificationRouteActivity.tag(recipient, group, true), 1);
    }

    private static String unreadKey(String recipient, String sender) {
        return "unread:" + recipient.toLowerCase(Locale.ROOT) + ":" + sender.toLowerCase(Locale.ROOT);
    }

    static synchronized void markUnread(Context context, String recipient, String sender, String id) {
        SharedPreferences preferences = context.getSharedPreferences(PREFERENCES, MODE_PRIVATE);
        String key = unreadKey(recipient, sender);
        Set<String> pending = new HashSet<>(preferences.getStringSet(key, Collections.emptySet()));
        if (pending.size() < 100 && pending.add(id)) preferences.edit().putStringSet(key, pending).apply();
    }

    static synchronized void markRead(Context context, String recipient, String sender) {
        context.getSharedPreferences(PREFERENCES, MODE_PRIVATE).edit().remove(unreadKey(recipient, sender)).apply();
    }

    static synchronized void clearUnread(Context context, String recipient) {
        SharedPreferences preferences = context.getSharedPreferences(PREFERENCES, MODE_PRIVATE);
        String prefix = "unread:" + recipient.toLowerCase(Locale.ROOT) + ":";
        SharedPreferences.Editor editor = preferences.edit();
        for (String key : preferences.getAll().keySet()) {
            if (key.startsWith(prefix)) editor.remove(key);
        }
        editor.apply();
    }

    /** Same layout as the other per-account keys: "<type>:<user code>:<value>". */
    static final String NAME_TYPE = "peer-name";

    private static String nameKey(String recipient, String conversation) {
        return NAME_TYPE + ":" + recipient.toLowerCase(Locale.ROOT) + ":" + conversation.toLowerCase(Locale.ROOT);
    }

    /**
     * Keeps the contact and group names this device already knows, so a notification can name the
     * conversation without the app being open. The push payload itself carries no names or text.
     */
    static synchronized void rememberNames(Context context, String recipient, Map<String, String> names) {
        SharedPreferences preferences = context.getSharedPreferences(PREFERENCES, MODE_PRIVATE);
        SharedPreferences.Editor editor = preferences.edit();
        boolean changed = false;
        for (Map.Entry<String, String> entry : names.entrySet()) {
            String key = nameKey(recipient, entry.getKey());
            if (entry.getValue().equals(preferences.getString(key, null))) continue;
            editor.putString(key, entry.getValue());
            changed = true;
        }
        if (changed) editor.apply();
    }

    static String knownName(Context context, String recipient, String conversation) {
        return context.getSharedPreferences(PREFERENCES, MODE_PRIVATE).getString(nameKey(recipient, conversation), null);
    }

    static int unreadCount(Context context, String recipient, String sender) {
        return context.getSharedPreferences(PREFERENCES, MODE_PRIVATE)
                .getStringSet(unreadKey(recipient, sender), Collections.emptySet()).size();
    }

    static void show(Context context, String recipient, String conversation, boolean group) {
        if (!hasPermission(context)
                || !context.getSharedPreferences(PREFERENCES, MODE_PRIVATE).getBoolean(ENABLED, false)) return;

        NotificationManager manager = context.getSystemService(NotificationManager.class);
        String channel = group ? "group-messages" : "direct-messages";
        manager.createNotificationChannel(new NotificationChannel(channel, group ? "群聊" : "私信",
                NotificationManager.IMPORTANCE_HIGH));
        Intent open = new Intent(context, NotificationRouteActivity.class)
                .putExtra(MainActivity.EXTRA_ROUTE_RECIPIENT, recipient.toLowerCase(Locale.ROOT))
                .putExtra(MainActivity.EXTRA_ROUTE_CONVERSATION, conversation.toLowerCase(Locale.ROOT))
                .putExtra(MainActivity.EXTRA_ROUTE_GROUP, group);
        // One PendingIntent per conversation, so tapping two different notifications opens the
        // right chat; the previous shared request code collapsed them into one.
        String tag = NotificationRouteActivity.tag(recipient, conversation, group);
        PendingIntent action = PendingIntent.getActivity(context, tag.hashCode(), open,
                PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        // On a secure lock screen only the generic text below is shown; the contact or group name
        // appears once the device is unlocked. Neither carries message text.
        Notification lockScreen = new Notification.Builder(context, channel)
                .setSmallIcon(R.drawable.ic_notification)
                .setContentTitle("LAN Chat")
                .setContentText("收到新消息")
                .build();
        String name = knownName(context, recipient, conversation);
        Notification notification = new Notification.Builder(context, channel)
                .setSmallIcon(R.drawable.ic_notification)
                .setContentTitle(name == null || name.isEmpty() ? "LAN Chat" : name)
                .setContentText(group ? "收到新群消息" : "收到新消息")
                .setVisibility(Notification.VISIBILITY_PRIVATE)
                .setPublicVersion(lockScreen)
                .setCategory(Notification.CATEGORY_MESSAGE)
                .setContentIntent(action)
                .setAutoCancel(true)
                .build();
        // The tag must be per-conversation: the previous code used the null data URI of an Intent
        // without a data slot, which collapsed every chat into one notification and made
        // `clearGroup`'s cancel miss. `NotificationRouteActivity.tag` is the single source of truth
        // for this string, so `show` and `clearGroup` cannot drift apart.
        manager.notify(tag, 1, notification);
    }
}
