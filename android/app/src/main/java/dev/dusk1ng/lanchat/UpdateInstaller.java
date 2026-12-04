package dev.dusk1ng.lanchat;

import android.content.Context;
import android.content.Intent;
import android.net.Uri;
import android.provider.Settings;

import androidx.core.content.FileProvider;

import java.io.File;

/** Hands a verified APK to the system installer. Android itself still checks the app signature on install. */
final class UpdateInstaller {
    private static final String APK_MIME = "application/vnd.android.package-archive";

    private UpdateInstaller() {}

    static File directory(Context context) {
        return new File(context.getCacheDir(), "updates");
    }

    static Intent installIntent(Context context, File apk) {
        Uri uri = FileProvider.getUriForFile(context, context.getPackageName() + ".files", apk);
        return new Intent(Intent.ACTION_VIEW)
                .setDataAndType(uri, APK_MIME)
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_ACTIVITY_NEW_TASK);
    }

    /** The screen where the user lets this app install packages. */
    static Intent permissionIntent(Context context) {
        return new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:" + context.getPackageName()));
    }

    static boolean mayInstall(Context context) {
        return context.getPackageManager().canRequestPackageInstalls();
    }

    static void clear(Context context) {
        File[] files = directory(context).listFiles();
        if (files == null) return;
        for (File file : files) {
            if (!file.delete()) file.deleteOnExit();
        }
    }
}
