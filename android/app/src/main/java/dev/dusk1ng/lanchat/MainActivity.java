package dev.dusk1ng.lanchat;

import android.animation.Animator;
import android.animation.AnimatorListenerAdapter;
import android.animation.ArgbEvaluator;
import android.animation.ValueAnimator;
import android.Manifest;
import android.app.Activity;
import android.app.AlertDialog;
import android.app.Dialog;
import android.content.ClipData;
import android.content.ClipDescription;
import android.content.ClipboardManager;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.Context;
import android.content.res.ColorStateList;
import android.content.res.Configuration;
import android.database.Cursor;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.ImageDecoder;
import android.graphics.Insets;
import android.graphics.Matrix;
import android.graphics.Paint;
import android.graphics.Rect;
import android.graphics.RectF;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.LayerDrawable;
import android.graphics.drawable.InsetDrawable;
import android.graphics.drawable.RippleDrawable;
import android.graphics.drawable.StateListDrawable;
import android.graphics.fonts.Font;
import android.graphics.fonts.FontFamily;
import android.graphics.fonts.FontStyle;
import android.net.Uri;
import android.net.ConnectivityManager;
import android.net.Network;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.PersistableBundle;
import android.provider.OpenableColumns;
import android.text.Editable;
import android.text.InputType;
import android.text.Layout;
import android.text.Spannable;
import android.text.SpannableStringBuilder;
import android.text.TextUtils;
import android.text.TextWatcher;
import android.text.style.ForegroundColorSpan;
import android.text.style.StyleSpan;
import android.transition.ChangeBounds;
import android.transition.TransitionManager;
import android.util.Base64;
import android.util.LruCache;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.ScaleGestureDetector;
import android.view.View;
import android.view.ViewTreeObserver;
import android.view.Window;
import android.view.WindowInsets;
import android.view.WindowManager;
import android.view.WindowInsetsController;
import android.view.animation.DecelerateInterpolator;
import android.view.animation.OvershootInterpolator;
import android.view.animation.PathInterpolator;
import android.view.inputmethod.BaseInputConnection;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputMethodManager;
import android.widget.Button;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.ImageButton;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.PopupWindow;
import android.widget.ProgressBar;
import android.widget.ScrollView;
import android.widget.Switch;
import android.widget.TextView;
import android.widget.Toast;
import android.window.OnBackInvokedCallback;
import android.window.OnBackInvokedDispatcher;

import androidx.core.content.FileProvider;

import com.google.firebase.FirebaseApp;
import com.google.firebase.messaging.FirebaseMessaging;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.ConnectException;
import java.net.SocketTimeoutException;
import java.net.UnknownHostException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.time.Instant;
import java.time.LocalDate;
import java.time.ZoneId;
import java.time.format.DateTimeFormatter;
import java.time.format.DateTimeParseException;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Comparator;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Objects;
import java.util.Set;
import java.util.UUID;
import java.util.function.Consumer;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.regex.Pattern;

import javax.net.ssl.SSLHandshakeException;

public final class MainActivity extends Activity {
    private static final int IMAGE_PICK = 1;
    private static final int NOTIFICATION_PERMISSION = 2;
    private static final int FILE_PICK = 3;
    private static final int SAVE_DOCUMENT = 4;
    private static final int MAX_IMAGE = 4 * 1024 * 1024;
    private static final int HISTORY_PAGE = 30;
    private static final int INITIAL_HISTORY = 16;
    private static final String RECALLED_TEXT = "消息已撤回";
    // Claude 中性色卡（与桌面 tokens.css 同源）：浅色纸白底 / 深色炭黑底，强调色 terracotta。
    // 全部视图在 onCreate 里构建，所以 applyPalette() 必须在建视图之前按 uiMode 定好这些值。
    private static boolean DARK;
    private static int INK;
    private static int MUTED;
    /** 文本/图标用的强调色：深色下要提亮才能在 #191919 上达到 4.5:1。 */
    private static int ACCENT;
    /** 填充用强调色（主按钮、自己的气泡、未读角标）：白字对比 4.87:1，深浅两套共用。 */
    private static int ACCENT_FILL;
    private static int TINT;
    private static int PAPER;
    private static int WHITE;
    private static int OUTLINE;
    private static int DANGER;
    private static int DANGER_BG;
    private static int PLACEHOLDER;
    private static int SOFT_CARD;
    private static int GRAIN_PEER;
    private static int DISABLED_INK;
    private static int RIPPLE_ACCENT;
    private static int RIPPLE_PRIMARY;
    /** 自己的气泡：浅色依旧 terracotta（品牌色块），深色改 Claude 式中性灰块 + 亮字。 */
    private static int BUBBLE_SELF;
    private static int BUBBLE_SELF_INK;

    private static void applyPalette(boolean dark) {
        DARK = dark;
        if (dark) {
            INK = 0xfff5f4ef;
            MUTED = 0xffa3a099;
            ACCENT = 0xffe08a6d;
            ACCENT_FILL = 0xffb4552f;
            TINT = 0xff242422;
            PAPER = 0xff191919;
            WHITE = 0xff1f1f1f;
            OUTLINE = 0xff3a3936;
            DANGER = 0xffe0655a;
            DANGER_BG = 0x14c4453a;
            PLACEHOLDER = 0x6bffffff;
            SOFT_CARD = 0xff232322;
            GRAIN_PEER = 0xff3b2b23;
            DISABLED_INK = 0xff6f6b64;
            RIPPLE_ACCENT = 0x33e08a6d;
            RIPPLE_PRIMARY = 0x40ffffff;
            BUBBLE_SELF = 0xff2b2b2a;
            BUBBLE_SELF_INK = 0xfff5f4ef;
        } else {
            INK = 0xff161616;
            MUTED = 0xff6b6b66;
            ACCENT = 0xffb4562f;
            ACCENT_FILL = 0xffb4562f;
            TINT = 0xfff2f0ec;
            PAPER = 0xffffffff;
            WHITE = 0xfffafafa;
            OUTLINE = 0xffe6e4dd;
            DANGER = 0xffc4453a;
            DANGER_BG = 0x0fc4453a;
            PLACEHOLDER = 0x66000000;
            SOFT_CARD = 0xfff7f6f3;
            GRAIN_PEER = 0xffefe6df;
            DISABLED_INK = 0xff3d3d3a;
            RIPPLE_ACCENT = 0x20b4562f;
            RIPPLE_PRIMARY = 0x33ffffff;
            BUBBLE_SELF = 0xffb4562f;
            BUBBLE_SELF_INK = 0xffffffff;
        }
    }
    private static final DateTimeFormatter CLOCK = DateTimeFormatter.ofPattern("HH:mm");
    private static final DateTimeFormatter DATE = DateTimeFormatter.ofPattern("yyyy年M月d日");
    private static final Pattern BOT_BOLD = Pattern.compile("\\*\\*([^*\\n]+)\\*\\*");
    private static final Pattern BOT_BULLET = Pattern.compile("(?m)^[ \\t]*[-*][ \\t]+");
    private static final Pattern BOT_EMPTY_LINES = Pattern.compile("\\n{3,}");
    private static final String[] EMOJI = {"😀", "😂", "🥹", "😊", "😉", "😍", "🤔", "😅", "😢", "😴", "😎", "🙃",
            "👍", "👏", "🙌", "🙏", "❤️", "🎉", "✨", "🔥", "👀", "💬", "🤝", "✅"};
    private static final DecelerateInterpolator ARRIVE = new DecelerateInterpolator(1.6f);
    // 动效令牌，与桌面 frontend/src/styles/tokens.css 的 Claude motion 对齐：
    // feedback 120 / surface 150 / open 250 / enter 320 / flight 400。
    private static final long MOTION_FEEDBACK = 120L;
    private static final long MOTION_SURFACE = 150L;
    private static final long MOTION_OPEN = 250L;
    private static final long MOTION_ENTER = 320L;
    private static final long MOTION_FLIGHT = 400L;

    private final ExecutorService writers = Executors.newSingleThreadExecutor();
    private final ExecutorService fileTransfers = Executors.newSingleThreadExecutor();
    private final ExecutorService imageLoads = Executors.newSingleThreadExecutor();
    private final ExecutorService socialRequests = Executors.newSingleThreadExecutor();
    private final ExecutorService updateWork = Executors.newSingleThreadExecutor();
    private final Handler main = new Handler(Looper.getMainLooper());
    private final Map<String, Contact> contacts = new LinkedHashMap<>();
    private final Map<String, Group> groupDirectory = new LinkedHashMap<>();
    private final Map<String, Map<String, ChatMessage>> histories = new LinkedHashMap<>();
    private final Map<String, String> historyCursor = new LinkedHashMap<>();
    private final Set<String> initializedHistory = new HashSet<>();
    private final Map<String, String> pendingHistory = new LinkedHashMap<>();
    private final Map<String, TextView> visibleMessageTimes = new LinkedHashMap<>();
    private final Map<String, PendingText> pendingTexts = new LinkedHashMap<>();
    private final Map<File, ImageTile> visibleImages = new LinkedHashMap<>();
    private final Set<File> queuedThumbnails = new HashSet<>();
    private final Set<File> missingImages = new LinkedHashSet<>();
    private final LruCache<File, Bitmap> thumbnails = new LruCache<>(12 * 1024 * 1024) {
        @Override protected int sizeOf(File file, Bitmap bitmap) { return bitmap.getByteCount(); }
    };
    private final Runnable refreshContacts = new Runnable() {
        @Override public void run() {
            if (connection != null) {
                send("dm_contacts");
                main.postDelayed(this, 120000);
            }
        }
    };

    private FrameLayout screen;
    private LinearLayout page;
    private OnBackInvokedCallback backCallback;
    private LinearLayout contactRows;
    private LinearLayout friendRows;
    private LinearLayout groupRows;
    private Runnable socialBack;
    private boolean socialAvailable;
    private boolean groupsAvailable;
    private boolean groupManagementAvailable;
    private boolean groupAttachmentsAvailable;
    private boolean botSettingsAvailable;
    private boolean botKeySyncAvailable;
    private boolean botPersonaSyncAvailable;
    private boolean recoveryBackupAvailable;
    private boolean e2eeGroupTextAvailable;
    private boolean e2eeDmTextAvailable;
    private boolean botPlatformAvailable;
    private boolean lanMode;
    private boolean lanLoginTab;
    private String lanServerDraft = "";
    private String lanJoinCodeDraft = "";
    private String lanExpectedFpDraft = "";
    private String lanUserCodeDraft = "";
    private volatile MlsSessionManager mlsSession;
    private Contact groupDetails;
    private boolean directorySelected;
    private LinearLayout messages;
    private ConversationScroll scroll;
    private EditText draftInput;
    private TextView connectionBanner;
    private String connectionStatus = "";
    private ChatSearch chatSearch;
    private FrameLayout chatBody;
    private ComposerPanels composerPanels;
    private ChatMessage selectedQuote;
    private LinearLayout quoteBar;
    private TextView quotePreview;
    private int visibleHistoryLimit = INITIAL_HISTORY;
    private String revealedSearchMessage;
    private LocalDate renderedDate;
    private Typeface regularFont;
    private Typeface mediumFont;
    private Typeface boldFont;
    private ChatConnection connection;
    private Contact active;
    private String ownCode;
    private String username;

    /** Internal extras set by {@link NotificationRouteActivity}; never read from external links. */
    static final String EXTRA_ROUTE_RECIPIENT = "dev.dusk1ng.lanchat.route.recipient";
    static final String EXTRA_ROUTE_CONVERSATION = "dev.dusk1ng.lanchat.route.conversation";
    static final String EXTRA_ROUTE_GROUP = "dev.dusk1ng.lanchat.route.group";

    /**
     * A validated notification route. It is handed over in-process by
     * {@link NotificationRouteActivity} instead of through Intent extras, because this activity is
     * exported and any extra it reads could also be forged by an installed app.
     */
    static final class Route {
        final String recipient;
        final String conversation;
        final boolean group;

        Route(String recipient, String conversation, boolean group) {
            this.recipient = recipient;
            this.conversation = conversation;
            this.group = group;
        }
    }
    private String pendingImagePeer;
    private boolean pendingImageGroup;
    private Uri pendingImageUri;
    private String pendingFilePeer;
    private boolean pendingFileGroup;
    private Uri pendingFileUri;
    private SavedDocument pendingSave;
    private LinearLayout transferChip;
    private ProgressBar transferBar;
    private TextView transferChipText;
    private String transferTitle = "";
    private boolean transferringFile;
    private ImageDownload download;
    private boolean imagesAvailable;
    private boolean filesAvailable;
    private boolean editingAvailable;
    private boolean authenticating;
    private boolean registering;
    private boolean settings;
    private SessionCredentials.Credentials savedAccount;
    private boolean foreground;
    private int generation;
    private int reconnectDelay = 2000;
    private final Runnable reconnect = () -> {
        if (foreground && savedAccount != null && connection == null && !authenticating) {
            login(savedAccount.username(), savedAccount.password(), null);
        }
    };
    private final ConnectivityManager.NetworkCallback networkCallback = new ConnectivityManager.NetworkCallback() {
        @Override public void onAvailable(Network network) {
            main.post(() -> { main.removeCallbacks(reconnect); reconnect.run(); });
        }
        @Override public void onLost(Network network) {
            main.post(() -> {
                if (!foreground || savedAccount == null) return;
                disconnect();
                showConnectionStatus("网络已断开，正在等待恢复…");
                main.postDelayed(reconnect, reconnectDelay);
            });
        }
    };

    private record Contact(String code, String name, boolean group, Boolean formalBot) {
        Contact(String code, String name) { this(code, name, false, null); }
        Contact(String code, String name, boolean group) { this(code, name, group, null); }
    }
    private record Group(Contact contact, int memberCount, String role, String announcement,
                         String invitedBy, long joinedAfter) {}
    private record PendingText(Contact peer, String text, Instant time) {}
    record ChatMessage(String id, String author, String authorName, String text, int imageSize, Instant time, String delivery,
                               long revision, boolean recalled, ChatConnection.Attachment attachment) {
        ChatMessage withDelivery(String state) {
            return new ChatMessage(id, author, authorName, text, imageSize, time, state, revision, recalled, attachment);
        }

        ChatMessage withRecalled() {
            return new ChatMessage(id, author, authorName, RECALLED_TEXT, 0, time, delivery, revision, true, null);
        }

        /** True when {@code other} differs only in what a bubble can show without being rebuilt: time, delivery state, author name. */
        boolean sameBubble(ChatMessage other) {
            return new ChatMessage(id, author, other.authorName, text, imageSize, other.time, other.delivery, revision,
                    recalled, attachment).equals(other);
        }
    }
    private static final Comparator<ChatMessage> MESSAGE_ORDER = Comparator
            .comparing(ChatMessage::time, Comparator.nullsFirst(Comparator.naturalOrder()))
            .thenComparing(MainActivity::messageKey);
    private record ImageDownload(Contact peer, ChatMessage message, String command, ByteArrayOutputStream bytes) {}
    private record ImageTile(Contact peer, ChatMessage message, ImageView thumbnail, TextView status) {}
    private record SavedDocument(File source, String name, String mime, boolean temporary) {}

    private final class MessageArrival extends LinearLayout {
        private final Paint grain = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final float density;
        private final boolean outgoing;
        private final ValueAnimator gather = ValueAnimator.ofFloat(0f, 1f);
        private float progress = 1f;

        MessageArrival(Context context, boolean outgoing) {
            super(context);
            density = getResources().getDisplayMetrics().density;
            this.outgoing = outgoing;
            gather.setDuration(900);
            gather.setInterpolator(ARRIVE);
            gather.addUpdateListener(animator -> {
                progress = (float) animator.getAnimatedValue();
                invalidate();
            });
        }

        void play(View bubbleGroup) {
            boolean fadeIn = fadeInNewText();
            bubbleGroup.setScaleX(1f);
            bubbleGroup.setScaleY(1f);
            bubbleGroup.setTranslationX(0f);
            bubbleGroup.setTranslationY(0f);
            String motion = bubbleMotion();
            boolean pivotRight = outgoing;
            switch (motion) {
                case BUBBLE_POP -> {
                    // 原地弹出：从气泡尾角一个小点（0.05）大回弹长到 1，与桌面 pop 同参数。
                    start(bubbleGroup, pivotRight, 0.05f, 0f, fadeIn ? 0f : 1f);
                    bubbleGroup.animate().alpha(1f).scaleX(1f).scaleY(1f)
                            .setDuration(460L).setInterpolator(new PathInterpolator(.3f, 1.9f, .5f, 1f)).start();
                }
                case BUBBLE_RISE -> {
                    // 轻微上浮：0.7 → 1，上浮 12dp，无回弹。
                    start(bubbleGroup, pivotRight, 0.7f, 12f * density, fadeIn ? 0f : 1f);
                    bubbleGroup.animate().alpha(1f).scaleX(1f).scaleY(1f).translationY(0f)
                            .setDuration(380L).setInterpolator(new PathInterpolator(.16f, 1f, .3f, 1f)).start();
                }
                case BUBBLE_MORPH -> morph(bubbleGroup, pivotRight, fadeIn);
                default -> {
                    // 从下方飞上来：下方 72dp 起、略缩小、淡入。
                    bubbleGroup.setAlpha(fadeIn ? 0.15f : 1f);
                    bubbleGroup.setScaleX(0.85f);
                    bubbleGroup.setScaleY(0.85f);
                    bubbleGroup.setTranslationY(72f * density);
                    bubbleGroup.animate().alpha(1f).scaleX(1f).scaleY(1f).translationY(0f)
                            .setDuration(MOTION_FLIGHT + 150L).setInterpolator(ARRIVE).start();
                }
            }
            gather.start();
        }

        /** 把气泡摆到动画起点；pivot 要等布局后才有宽高，所以放在首帧绘制之前。 */
        private void start(View group, boolean pivotRight, float scale, float lift, float alpha) {
            group.setAlpha(alpha);
            group.setScaleX(scale);
            group.setScaleY(scale);
            group.setTranslationY(lift);
            group.getViewTreeObserver().addOnPreDrawListener(new ViewTreeObserver.OnPreDrawListener() {
                @Override public boolean onPreDraw() {
                    group.getViewTreeObserver().removeOnPreDrawListener(this);
                    group.setPivotX(pivotRight ? group.getWidth() : 0f);
                    group.setPivotY(group.getHeight());
                    return true;
                }
            });
        }

        /** 输入框变气泡：整组从输入框的位置和大小出发，780ms 收到原位，文字延后淡入。 */
        private void morph(View group, boolean pivotRight, boolean fadeIn) {
            View input = draftInput;
            if (!outgoing || input == null || !input.isShown()) {
                start(group, pivotRight, 0.7f, 12f * density, fadeIn ? 0f : 1f);
                group.animate().alpha(1f).scaleX(1f).scaleY(1f).translationY(0f)
                        .setDuration(380L).setInterpolator(new PathInterpolator(.16f, 1f, .3f, 1f)).start();
                return;
            }
            group.setAlpha(0f);
            group.getViewTreeObserver().addOnPreDrawListener(new ViewTreeObserver.OnPreDrawListener() {
                @Override public boolean onPreDraw() {
                    group.getViewTreeObserver().removeOnPreDrawListener(this);
                    int[] from = new int[2];
                    int[] to = new int[2];
                    input.getLocationOnScreen(from);
                    group.getLocationOnScreen(to);
                    int width = Math.max(1, group.getWidth());
                    int height = Math.max(1, group.getHeight());
                    // 起点：右下角对齐输入框右下角，缩放到约 0.7 × 0.5，与桌面 morph 一致。
                    group.setPivotX(width);
                    group.setPivotY(height);
                    group.setTranslationX((from[0] + input.getWidth()) - (to[0] + width));
                    group.setTranslationY((from[1] + input.getHeight()) - (to[1] + height));
                    group.setScaleX(0.7f);
                    group.setScaleY(0.5f);
                    group.setAlpha(0.5f);
                    group.animate().alpha(1f).scaleX(1f).scaleY(1f).translationX(0f).translationY(0f)
                            .setDuration(780L).setInterpolator(new PathInterpolator(.2f, .9f, .2f, 1f)).start();
                    return false;
                }
            });
        }

        @Override protected void dispatchDraw(Canvas canvas) {
            super.dispatchDraw(canvas);
            if (progress >= 1f) return;
            LinearLayout group = (LinearLayout) getChildAt(0);
            View bubble = group.getChildAt(0);
            if (bubble.getWidth() == 0) return;
            float left = group.getX() + bubble.getX();
            float top = group.getY() + bubble.getY();
            float width = bubble.getWidth();
            float lineHeight = Math.min(bubble.getHeight(), 48f * density);
            float remaining = 1f - progress;
            for (int i = 0; i < 32; i++) {
                float targetX = left + width * ((i * 17 % 31) / 30f);
                float targetY = top + lineHeight * ((i * 11 % 29) / 28f);
                double angle = i * 2.39996323;
                float distance = (14f + i % 9 * 2f) * density * remaining;
                float x = targetX + (float) Math.cos(angle) * distance;
                float y = targetY + (float) Math.sin(angle) * distance;
                grain.setColor(i % 3 == 0 ? ACCENT : outgoing ? GRAIN_PEER : ACCENT_FILL);
                grain.setAlpha(Math.round(180f * remaining * (1f - remaining * 0.5f)));
                canvas.drawCircle(x, y, density * (1f + i % 3 * 0.3f), grain);
            }
        }

        @Override protected void onDetachedFromWindow() {
            gather.cancel();
            super.onDetachedFromWindow();
        }
    }

    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
        if ("grow".equals(preferences().getString(PREF_BUBBLE, BUBBLE_FLY))) {
            preferences().edit().putString(PREF_BUBBLE, BUBBLE_POP).apply();
        }
        applyPalette((getResources().getConfiguration().uiMode & android.content.res.Configuration.UI_MODE_NIGHT_MASK)
                == android.content.res.Configuration.UI_MODE_NIGHT_YES);
        getWindow().setBackgroundDrawable(new android.graphics.drawable.ColorDrawable(PAPER));
        getWindow().setStatusBarColor(PAPER);
        getWindow().setNavigationBarColor(PAPER);
        applyPrivacy(getWindow());
        if (state != null) {
            pendingImagePeer = state.getString("imagePeer");
            pendingImageGroup = state.getBoolean("imageGroup");
            pendingImageUri = state.getParcelable("imageUri");
            pendingFilePeer = state.getString("filePeer");
            pendingFileGroup = state.getBoolean("fileGroup");
            pendingFileUri = state.getParcelable("fileUri");
            if (state.containsKey("saveSource")) {
                pendingSave = new SavedDocument(new File(getCacheDir(), state.getString("saveSource")),
                        state.getString("saveName"), state.getString("saveMime"), state.getBoolean("saveTemporary"));
            }
        }
        regularFont = chatTypeface(400);
        mediumFont = chatTypeface(500);
        boldFont = chatTypeface(650);
        try {
            savedAccount = SessionCredentials.load(this);
            if (savedAccount != null) username = savedAccount.username();
            showLogin(savedAccount == null ? "" : "正在恢复登录…");
        } catch (java.security.GeneralSecurityException | IOException | JSONException error) {
            showLogin("无法读取已保存登录，请重新登录");
        }
    }

    @Override protected void onSaveInstanceState(Bundle state) {
        super.onSaveInstanceState(state);
        state.putString("imagePeer", pendingImagePeer);
        state.putBoolean("imageGroup", pendingImageGroup);
        state.putParcelable("imageUri", pendingImageUri);
        state.putString("filePeer", pendingFilePeer);
        state.putBoolean("fileGroup", pendingFileGroup);
        state.putParcelable("fileUri", pendingFileUri);
        if (pendingSave != null) {
            state.putString("saveSource", pendingSave.source().getName());
            state.putString("saveName", pendingSave.name());
            state.putString("saveMime", pendingSave.mime());
            state.putBoolean("saveTemporary", pendingSave.temporary());
        }
    }

    @Override protected void onStart() {
        super.onStart();
        foreground = true;
        getSystemService(ConnectivityManager.class).registerDefaultNetworkCallback(networkCallback);
        reconnect.run();
    }

    @Override protected void onStop() {
        foreground = false;
        getSystemService(ConnectivityManager.class).unregisterNetworkCallback(networkCallback);
        disconnect();
        super.onStop();
    }

    private void showLogin(String error) {
        page = newPage();
        ScrollView accountScroll = new ScrollView(this);
        accountScroll.setFillViewport(true);
        accountScroll.setVerticalScrollBarEnabled(false);
        page.addView(accountScroll, new LinearLayout.LayoutParams(-1, 0, 1));
        LinearLayout accountPage = column();
        accountPage.setGravity(Gravity.CENTER);
        accountPage.setPadding(0, dp(8), 0, dp(16));
        accountScroll.addView(accountPage, new ScrollView.LayoutParams(-1, -2));

        LinearLayout content = column();
        int width = Math.min(dp(468), getResources().getDisplayMetrics().widthPixels - dp(52));
        accountPage.addView(content, new LinearLayout.LayoutParams(width, -2));
        FrameLayout cover = new FrameLayout(this);
        cover.setBackground(bookCard(24));
        TextView brand = title("LetsChat");
        brand.setGravity(Gravity.BOTTOM | Gravity.START);
        brand.setPadding(dp(20), 0, dp(20), dp(16));
        cover.addView(brand, new FrameLayout.LayoutParams(-1, -1));
        content.addView(cover, new LinearLayout.LayoutParams(-1, dp(120)));

        LinearLayout form = column();
        form.setPadding(dp(18), dp(16), dp(18), dp(18));
        form.setBackground(card(WHITE, 23));
        addSpaced(content, form, 14);

        LinearLayout modeTabs = new LinearLayout(this);
        Button onlineTab = button("在线账号", !lanLoginTab, () -> {
            if (lanLoginTab) {
                lanLoginTab = false;
                showLogin("");
            }
        });
        Button lanTab = button("局域网进房", lanLoginTab, () -> {
            if (!lanLoginTab) {
                lanLoginTab = true;
                showLogin("");
            }
        });
        modeTabs.addView(onlineTab, new LinearLayout.LayoutParams(0, -2, 1));
        LinearLayout.LayoutParams lanTabLp = new LinearLayout.LayoutParams(0, -2, 1);
        lanTabLp.setMarginStart(dp(8));
        modeTabs.addView(lanTab, lanTabLp);
        form.addView(modeTabs);

        if (lanLoginTab) {
            buildLanLoginForm(form, error);
            if (!authenticating && error.isEmpty()) enter(content, 0, 14, 275);
            return;
        }

        TextView heading = title(registering ? "创建账号" : "登录");
        heading.setTextSize(24);
        addSpaced(form, heading, 12);

        EditText server = field("服务器地址，如 chat.example.com:8888",
                InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        server.setSingleLine(true);
        server.setText(preferences().getString(PREF_SERVER, ""));
        server.setContentDescription("服务器地址");
        addSpaced(form, server, 14);
        EditText user = field("用户名", InputType.TYPE_CLASS_TEXT);
        user.setText(username);
        user.setSingleLine(true);
        user.setAutofillHints(View.AUTOFILL_HINT_USERNAME);
        addSpaced(form, user, 8);
        EditText code = field("用户代码", InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        code.setSingleLine(true);
        if (registering) addSpaced(form, code, 8);
        EditText password = field("密码", InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD);
        password.setAutofillHints(registering ? "newPassword" : View.AUTOFILL_HINT_PASSWORD);
        addSpaced(form, password, 8);
        if (!error.isEmpty()) {
            TextView status = label(error, 13, authenticating ? MUTED : DANGER);
            status.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
            addSpaced(form, status, 8);
        }
        Button proceed = button(authenticating ? "连接中…" : registering ? "注册并登录" : "登录", true, () -> {
            String name = user.getText().toString().trim();
            String secret = password.getText().toString();
            String registrationCode = registering ? code.getText().toString().trim() : null;
            if (name.isEmpty() || secret.isEmpty() || (registering && registrationCode.isEmpty())) {
                toast("请填写账号信息");
                return;
            }
            ChatConnection.Endpoint endpoint;
            try {
                endpoint = ChatConnection.Endpoint.parse(server.getText().toString());
            } catch (IOException invalid) {
                toast(invalid.getMessage());
                return;
            }
            preferences().edit().putString(PREF_SERVER, endpoint.display()).apply();
            if (AccountSwitchPolicy.shouldClean(savedAccount == null ? null : savedAccount.username(), name)) {
                // Stop the old account's push registration and drop its session before the new
                // login starts, so a failed login cannot keep receiving the previous account.
                syncNotificationsBeforeLogout();
                clearSession();
                forgetAccount();
            }
            username = name;
            login(name, secret, registrationCode);
        });
        proceed.setEnabled(!authenticating);
        addSpaced(form, proceed, 12);
        Button changeMode = button(registering ? "返回登录" : "注册账号", false, () -> {
            registering = !registering;
            username = user.getText().toString().trim();
            showLogin("");
        });
        changeMode.setEnabled(!authenticating);
        addSpaced(form, changeMode, 8);
        if (!authenticating && error.isEmpty()) enter(content, 0, 14, 275);
    }

    private void login(String name, String password, String code) {
        main.removeCallbacks(reconnect);
        authenticating = true;
        int attempt = ++generation;
        showConnectionStatus(savedAccount == null ? "正在连接…" : "正在恢复连接…");
        new Thread(() -> {
            try (ChatConnection session = ChatConnection.open(ChatConnection.Endpoint.parse(preferences().getString(PREF_SERVER, "")))) {
                JSONObject identity = session.login(name, password, code);
                String userCode = identity.getString("user_code");
                String accountName = identity.getString("username");
                JSONArray capabilities = identity.getJSONArray("capabilities");
                boolean supportsImages = supports(capabilities, "online-images-v1");
                boolean supportsFiles = supports(capabilities, "online-files-v1");
                boolean supportsEditing = supports(capabilities, "online-message-edit-v1");
                boolean supportsSocial = supports(capabilities, "online-social-v1");
                boolean supportsGroups = supports(capabilities, "online-groups-v1");
                boolean supportsGroupManagement = supports(capabilities, "online-group-management-v1");
                boolean supportsGroupAttachments = supports(capabilities, "online-group-attachments-v1");
                boolean supportsBotSettings = supports(capabilities, "online-bot-settings-v1");
                boolean supportsBotKeySync = supports(capabilities, "online-bot-key-sync-v1");
                boolean supportsBotPersonaSync = supports(capabilities, "online-bot-persona-sync-v1");
                boolean supportsRecoveryBackup = supports(capabilities, "recovery-backup-v1");
                boolean supportsE2eeGroup = supports(capabilities, "e2ee-group-text-v1");
                boolean supportsE2eeDm = supports(capabilities, "e2ee-dm-text-v1");
                boolean supportsBotPlatform = supports(capabilities, "bot-platform-v1");
                main.post(() -> {
                    if (isDestroyed() || generation != attempt) {
                        closeConnection(session);
                        return;
                    }
                    boolean firstLogin = ownCode == null;
                    try {
                        if (firstLogin && (savedAccount == null || !savedAccount.username().equals(accountName)
                                || !savedAccount.password().equals(password))) {
                            SessionCredentials.save(this, accountName, password);
                        }
                    } catch (java.security.GeneralSecurityException | IOException | JSONException error) {
                        ++generation;
                        authenticating = false;
                        closeConnection(session);
                        showLogin("无法保存登录 · " + errorText(error));
                        return;
                    }
                    savedAccount = new SessionCredentials.Credentials(accountName, password);
                    connection = session;
                    MessagePushService.foregroundConnected = foreground;
                    ownCode = userCode;
                    preferences().edit().putString(MessagePushService.ACCOUNT, key(userCode)).apply();
                    username = accountName;
                    imagesAvailable = supportsImages;
                    filesAvailable = supportsFiles;
                    editingAvailable = supportsEditing;
                    socialAvailable = supportsSocial;
                    groupsAvailable = supportsGroups;
                    groupManagementAvailable = supportsGroupManagement;
                    groupAttachmentsAvailable = supportsGroupAttachments;
                    botSettingsAvailable = supportsBotSettings;
                    botKeySyncAvailable = supportsBotKeySync;
                    botPersonaSyncAvailable = supportsBotPersonaSync;
                    recoveryBackupAvailable = supportsRecoveryBackup;
                    e2eeGroupTextAvailable = supportsE2eeGroup;
                    e2eeDmTextAvailable = supportsE2eeDm;
                    botPlatformAvailable = supportsBotPlatform;
                    lanMode = false;
                    authenticating = false;
                    reconnectDelay = 2000;
                    if (supportsE2eeGroup || supportsE2eeDm) {
                        initMlsSessionAsync(session, userCode, supportsE2eeDm ? deviceTag() : "");
                    }
                    if (firstLogin) {
                        restorePendingTexts();
                        connectionStatus = "";
                        showHome(false);
                    } else {
                        showConnectionStatus("");
                        if (active != null && !active.group()) {
                            MessagePushService.markRead(this, ownCode, active.code());
                            requestHistory(active, "");
                        } else if (active == null && !settings) {
                            renderContacts(false);
                            if (friendRows != null) refreshFriends();
                        }
                    }
                    refreshContacts.run();
                    if (groupsAvailable) refreshGroups(true);
                    syncNotifications(false);
                    openNotificationChat();
                    if (pendingImageUri != null) {
                        Uri image = pendingImageUri;
                        pendingImageUri = null;
                        sendImage(image);
                    }
                    if (pendingFileUri != null) {
                        Uri file = pendingFileUri;
                        pendingFileUri = null;
                        sendFile(file);
                    }
                });
                while (true) {
                    JSONObject packet = session.receive();
                    if (session.completeRequest(packet)) continue;
                    main.post(() -> {
                        if (connection != session) return;
                        try {
                            receive(packet);
                        } catch (JSONException | IOException error) {
                            disconnect();
                            showConnectionStatus("服务器消息处理失败 · " + errorText(error));
                        }
                    });
                }
            } catch (IOException | JSONException error) {
                main.post(() -> {
                    if (isDestroyed() || generation != attempt) return;
                    disconnect();
                    if (error instanceof ChatConnection.AuthenticationException) {
                        // Only a rejected saved login is an expired session; a mistyped manual login keeps local data.
                        boolean expiredLogin = savedAccount != null && AccountSwitchPolicy.isSavedLogin(
                                savedAccount.username(), savedAccount.password(), name, password);
                        String expired = !expiredLogin ? null
                                : ownCode != null ? ownCode : preferences().getString(MessagePushService.ACCOUNT, null);
                        int unsent = expired == null ? 0 : unsentCount(expired);
                        syncNotificationsBeforeLogout();
                        clearSession();
                        forgetAccount();
                        if (expired != null) clearLocalDataOrWarn(expired);
                        if (!expiredLogin) showLogin("用户名或密码不正确");
                        else showLogin(unsent == 0 ? "登录已失效，请重新登录"
                                : "登录已失效，" + unsent + " 条未发送消息已从本机删除，请重新登录");
                    } else if (error instanceof JSONException) {
                        showConnectionStatus("服务器登录响应无效");
                    } else if (savedAccount != null && foreground) {
                        showConnectionStatus("连接中断，正在重连…");
                        main.postDelayed(reconnect, reconnectDelay);
                        reconnectDelay = Math.min(reconnectDelay * 2, 30000);
                    } else {
                        showLogin("连接失败 · " + errorText(error));
                    }
                });
            }
        }, "LAN Chat reader").start();
    }

    private static boolean supports(JSONArray values, String capability) throws JSONException {
        for (int index = 0; index < values.length(); index++) {
            if (capability.equals(values.getString(index))) return true;
        }
        return false;
    }

    private void showConnectionStatus(String status) {
        connectionStatus = status;
        if (ownCode == null) {
            showLogin(status);
        } else {
            connectionBanner.setText(status);
            connectionBanner.setVisibility(status.isEmpty() ? View.GONE : View.VISIBLE);
        }
    }

    @Override protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        openNotificationChat();
    }

    /** Clears unread state for the conversation a notification tap referred to. */
    private void handleInternalNotificationRoute(Route route) {
        if (route == null) return;
        // Only the signed-in account can navigate: a stale notification from a previous login
        // must not move the current session around.
        if (ownCode == null || !ownCode.equalsIgnoreCase(route.recipient)) return;
        if (!route.group) {
            if (!MessagePushService.validUserCode(route.conversation)) return;
            Contact contact = contacts.get(key(route.conversation));
            if (contact != null) openChat(contact);
            else send("dm_lookup", "target_user_code", route.conversation, "command_id", UUID.randomUUID().toString());
            return;
        }
        if (!MessagePushService.validGroupId(route.conversation)) return;
        MessagePushService.clearGroup(this, ownCode, route.conversation);
        if (groupsAvailable) {
            socialRequest("group_detail", response -> {
                Group group = readGroup(response.getJSONArray("groups").getJSONObject(0));
                groupDirectory.put(key(route.conversation), group);
                openChat(group.contact());
            }, "group_id", route.conversation);
        }
    }

    /**
     * Consumes the route handed over in-process by {@link NotificationRouteActivity}. Taking it
     * clears it, so a rotation or a later resume cannot replay the navigation.
     */
    private void openNotificationChat() {
        if (connection == null) return;
        handleInternalNotificationRoute(NotificationRouteActivity.take());
    }
    /**
     * Parses the optional protocol {@code is_bot} boolean without triggering JLS §15.25 ternary
     * unboxing of {@code null} when a pre-{@code bot-platform-v1} server omits {@code is_bot}.
     */
    static Boolean parseFormalBot(JSONObject object, boolean botPlatformAvailable) {
        if (object != null && object.has("is_bot") && !object.isNull("is_bot")) {
            return Boolean.valueOf(object.optBoolean("is_bot"));
        }
        return botPlatformAvailable ? Boolean.FALSE : null;
    }

    private void receive(JSONObject packet) throws JSONException, IOException {
        switch (packet.getString("type")) {
            case "dm_contacts" -> {
                JSONArray users = packet.optJSONArray("user_details");
                boolean changed = false;
                if (users != null) {
                    for (int i = 0; i < users.length(); i++) {
                        JSONObject user = users.getJSONObject(i);
                        String code = user.getString("user_code");
                        Boolean formalBot = parseFormalBot(user, botPlatformAvailable);
                        Contact contact = new Contact(code, user.getString("username"), false, formalBot);
                        Contact prior = contacts.put(key(code), contact);
                        changed |= !contact.equals(prior);
                    }
                }
                rememberPeerNames();
                if (changed && active == null && !settings) renderContacts(false);
            }
            case "dm_lookup" -> {
                String code = packet.getString("user_code");
                Boolean formalBot = parseFormalBot(packet, botPlatformAvailable);
                Contact contact = new Contact(code, packet.getString("username"), false, formalBot);
                contacts.put(key(code), contact);
                openChat(contact);
            }
            case "private_chat", "offline_message", "dm_edited", "dm_edit" -> {
                String author = packet.getString("user_code");
                boolean self = ownCode.equalsIgnoreCase(author);
                String peer = self ? packet.getString("target_user_code") : author;
                ChatMessage row = message(packet);
                if (self) confirmText(row.id());
                Boolean formalBot = (!self && packet.has("is_bot") && !packet.isNull("is_bot"))
                        ? Boolean.valueOf(packet.optBoolean("is_bot"))
                        : null;
                Contact existing = contacts.get(key(peer));
                if (existing == null) {
                    contacts.put(key(peer), new Contact(peer, self ? peer : packet.getString("username"), false, formalBot));
                } else if (existing.formalBot() == null && formalBot != null) {
                    contacts.put(key(peer), new Contact(existing.code(), existing.name(), existing.group(), formalBot));
                }
                rememberPeerNames();
                boolean live = packet.getString("type").equals("private_chat");
                boolean fresh = addMessage(peer, row, live);
                if (fresh && !self && !isActive(peer)
                        && (live || packet.getString("type").equals("offline_message"))) {
                    MessagePushService.markUnread(this, ownCode, peer, row.id());
                }
                if (!self && live) {
                    if (fresh && (!foreground || !isActive(peer))) MessagePushService.show(this, ownCode, author, false);
                    send("dm_received", "message_id", packet.getString("message_id"), "target_user_code", author);
                }
                if (active == null && !settings) renderContacts(false);
            }
            case "group_message" -> {
                String group = packet.getString("group_id");
                if (!MessagePushService.validGroupId(group)) throw new JSONException("服务器返回了无效的群编号");
                ChatMessage row = message(packet);
                boolean self = ownCode.equalsIgnoreCase(row.author());
                if (self) confirmText(row.id());
                if (addMessage(group, row, true) && !self && !isActive(group)) {
                    MessagePushService.markUnread(this, ownCode, group, messageKey(row));
                    MessagePushService.show(this, ownCode, group, true);
                    if (groupDirectory.containsKey(key(group))) {
                        renderGroups();
                        renderContacts(false);
                    } else {
                        refreshGroups(false);
                    }
                }
            }
            case "message_recalled" -> {
                String recalledId = packet.getString("message_id");
                // Servers that name the sender let us recall only that sender's message; older ones send no user_code.
                String recalledBy = recalledBy(packet);
                if (recalledBy.isEmpty() || ownCode.equalsIgnoreCase(recalledBy)) confirmText(recalledId);
                boolean changed = false;
                boolean activeChanged = false;
                for (Map.Entry<String, Map<String, ChatMessage>> entry : histories.entrySet()) {
                    Map<String, ChatMessage> history = entry.getValue();
                    for (String identifier : new ArrayList<>(history.keySet())) {
                        ChatMessage prior = history.get(identifier);
                        if (prior == null || prior.recalled() || !recalls(prior, recalledId, recalledBy)) continue;
                        history.put(identifier, prior.withRecalled());
                        changed = true;
                        if (active != null && key(active.code()).equals(entry.getKey())) activeChanged = true;
                    }
                }
                if (selectedQuote != null && recalls(selectedQuote, recalledId, recalledBy)) {
                    selectedQuote = null;
                    quoteBar.setVisibility(View.GONE);
                }
                if (activeChanged) {
                    renderMessages(false);
                } else if (changed && active == null && !settings) {
                    renderContacts(false);
                }
            }
            case "history_response" -> {
                if (!packet.optString("search_query").isEmpty()) {
                    if (chatSearch != null) chatSearch.receive(packet);
                    return;
                }
                String peer = packet.getString(packet.has("group_id") ? "group_id" : "target_user_code");
                String peerKey = key(peer);
                String before = pendingHistory.remove(peerKey);
                boolean prepend = before != null && !before.isEmpty();
                JSONArray history = packet.optJSONArray("messages");
                Map<String, ChatMessage> merged = histories.computeIfAbsent(peerKey, ignored -> new LinkedHashMap<>());
                String previousCursor = historyCursor.get(peerKey);
                int added = 0;
                boolean changed = false;
                if (history != null) {
                    for (int i = 0; i < history.length(); i++) {
                        ChatMessage row = message(history.getJSONObject(i));
                        if (ownCode.equalsIgnoreCase(row.author())) confirmText(row.id());
                        String id = messageKey(row);
                        ChatMessage prior = merged.get(id);
                        ChatMessage next = merged.merge(id, row, MainActivity::mergeMessage);
                        if (prior == null) added++;
                        changed |= !next.equals(prior);
                    }
                }
                if (initializedHistory.add(peerKey) || prepend) {
                    if (packet.optBoolean("has_more") && history != null && history.length() > 0) {
                        historyCursor.put(peerKey, history.getJSONObject(0).getString("message_id"));
                    } else {
                        historyCursor.remove(peerKey);
                    }
                }
                if (isActive(peer)) {
                    if (prepend) visibleHistoryLimit += added;
                    if (changed || !Objects.equals(previousCursor, historyCursor.get(peerKey))) renderMessages(false, prepend);
                    else loadNextImage();
                } else if (changed && active == null && !settings) {
                    renderContacts(false);
                }
            }
            case "dm_backlog_end" -> send("dm_ack_batch", "message_id", packet.getString("message_id"));
            case "delivery_receipt" -> {
                String id = packet.getString("message_id");
                String delivery = packet.getString("delivery_state");
                if ("sent".equals(delivery) || "delivered".equals(delivery)) confirmText(id);
                String identifier = key(ownCode) + ":" + id;
                for (Map<String, ChatMessage> history : histories.values()) {
                    ChatMessage prior = history.get(identifier);
                    if (prior == null) continue;
                    ChatMessage updated = prior.withDelivery(delivery);
                    history.put(identifier, updated);
                    TextView time = visibleMessageTimes.get(identifier);
                    if (time != null) setMessageStatus(time, updated, true);
                }
            }
            case "dm_image_get" -> receiveImage(packet);
            case "friends_changed" -> {
                if (friendRows != null) refreshFriends();
            }
            case "mls.group.welcome", "mls.group.proposal", "mls.group.commit", "mls.group.rejoin_request" -> {
                MlsSessionManager mls = mlsSession;
                ChatConnection session = connection;
                if (mls != null && session != null) {
                    socialRequests.execute(() -> {
                        try {
                            mls.handleMlsEvent(packet, session::request);
                        } catch (IOException | JSONException ignored) {
                            // Sync retry on next send handles transient MLS control errors.
                        }
                    });
                }
            }
            case "rooms_list" -> {
                JSONArray details = packet.optJSONArray("room_details");
                JSONArray names = packet.optJSONArray("rooms");
                groupDirectory.clear();
                if (details != null) {
                    for (int i = 0; i < details.length(); i++) {
                        JSONObject item = details.getJSONObject(i);
                        String rName = item.getString("name");
                        groupDirectory.put(key(rName), new Group(new Contact(rName, "# " + rName, true), 0, "", "", "", 0));
                    }
                } else if (names != null) {
                    for (int i = 0; i < names.length(); i++) {
                        String rName = names.getString(i);
                        groupDirectory.put(key(rName), new Group(new Contact(rName, "# " + rName, true), 0, "", "", "", 0));
                    }
                }
                if (active == null && !settings) renderContacts(false);
            }
            case "chat" -> {
                String room = packet.optString("room", "lobby");
                if (room.isEmpty()) room = "lobby";
                groupDirectory.putIfAbsent(key(room), new Group(new Contact(room, "# " + room, true), 0, "", "", "", 0));
                ChatMessage row = message(packet);
                boolean self = ownCode != null && ownCode.equalsIgnoreCase(row.author());
                if (self) confirmText(row.id());
                addMessage(room, row, true);
                if (active == null && !settings) renderContacts(false);
            }
            case "groups_changed" -> {
                refreshGroups(false, packet.optString("group_id"));
            }
            case "error" -> {
                String command = packet.optString("command_id");
                failText(packet.optString("message_id"));
                if (download != null && download.command().equals(command)) {
                    File failed = cachedImage(download.peer(), download.message());
                    download = null;
                    missingImages.remove(failed);
                    ImageTile tile = visibleImages.get(failed);
                    if (tile != null) tile.status().setText("图片加载失败");
                    loadNextImage();
                }
                if (command.startsWith("history:")) pendingHistory.remove(command.substring("history:".length()));
                String detail = packet.getString("content");
                if (chatSearch == null || !chatSearch.error(command, detail)) {
                    toast(detail);
                }
            }
        }
    }

    private ChatMessage message(JSONObject packet) throws JSONException {
        int size = packet.optInt("image_size", 0);
        if (size < 0 || size > MAX_IMAGE) throw new JSONException("图片大小无效");
        String timestamp = packet.optString("created_at");
        Instant time;
        try {
            time = timestamp.isEmpty() ? null : Instant.parse(timestamp);
        } catch (DateTimeParseException error) {
            throw new JSONException("消息发送时间不是有效的 UTC 时间");
        }
        boolean recalled = packet.optBoolean("recalled");
        ChatConnection.Attachment attachment = !recalled && packet.has("attachment_id")
                ? ChatConnection.Attachment.read(packet) : null;
        String author = packet.getString("user_code");
        MlsSessionManager mls = mlsSession;
        String decrypted = mls != null ? mls.decryptPacketContent(packet) : null;
        String body = recalled ? RECALLED_TEXT
                : (decrypted != null ? decrypted : packet.optString("content", ""));
        if (!recalled && packet.optBoolean("ephemeral")) {
            body = "[仅你可见] " + body;
        }
        if (!recalled && "interrupted".equals(packet.optString("stream_state"))
                && !body.contains("回复中断")) {
            body = body.isEmpty() ? "回复中断，点击重试" : body + "\n\n回复中断，点击重试";
        }
        return new ChatMessage(packet.getString("message_id"), author, packet.optString("username", author),
                body, recalled ? 0 : size, time,
                packet.optString("delivery_state"), packet.optLong("revision"), recalled, attachment);
    }

    /** The sender named by a recall event; absent or JSON null (optString would give "null") means none. */
    static String recalledBy(JSONObject packet) throws JSONException {
        return packet.isNull("user_code") ? "" : packet.getString("user_code");
    }

    /** A recall names a message id and, from current servers, its sender; an empty sender matches on the id alone. */
    static boolean recalls(ChatMessage message, String recalledId, String recalledBy) {
        return message.id().equals(recalledId) && (recalledBy.isEmpty() || message.author().equalsIgnoreCase(recalledBy));
    }

    private static ChatMessage mergeMessage(ChatMessage prior, ChatMessage received) {
        ChatMessage latest = prior.recalled() || (!received.recalled() && prior.revision() > received.revision())
                ? prior : received;
        if ("delivered".equals(prior.delivery()) || "delivered".equals(received.delivery())) {
            return latest.withDelivery("delivered");
        }
        return latest;
    }

    private boolean addMessage(String peer, ChatMessage row, boolean live) {
        Map<String, ChatMessage> history = histories.computeIfAbsent(key(peer), ignored -> new LinkedHashMap<>());
        ChatMessage last = isActive(peer) ? history.values().stream().max(MESSAGE_ORDER).orElse(null) : null;
        ChatMessage previous = history.get(messageKey(row));
        ChatMessage current = history.merge(messageKey(row), row, MainActivity::mergeMessage);
        if (!isActive(peer)) return previous == null;
        boolean self = ownCode.equalsIgnoreCase(row.author());
        if (previous == null && appendsAtEnd(row, last, live, self)) {
            if (history.size() > visibleHistoryLimit) visibleHistoryLimit++;
            appendMessage(row, live);
            scroll.followArrivals(live);
        } else if (!current.equals(previous)) {
            if (updatesInPlace(previous, current, self)) {
                // Only time or delivery state changed: update the status in place so the arriving bubble keeps animating.
                TextView time = visibleMessageTimes.get(messageKey(current));
                if (time != null) setMessageStatus(time, current, self);
            } else {
                renderMessages(false);
            }
        }
        return previous == null;
    }

    /** A new row goes to the end of the list when it sorts last, or when the user just sent it (the phone clock may run behind the server's). */
    static boolean appendsAtEnd(ChatMessage row, ChatMessage last, boolean live, boolean self) {
        return last == null || MESSAGE_ORDER.compare(row, last) > 0 || (live && self);
    }

    /**
     * The server echoes our own message with its own timestamp (and, in groups, our profile name).
     * Rebuilding the list for that would delete the bubble that is still animating in, so such an
     * echo only refreshes the visible time and status. The time may then sort differently until the
     * next full render, which orders by the server's time.
     */
    static boolean updatesInPlace(ChatMessage previous, ChatMessage current, boolean self) {
        return previous != null && (current.withDelivery(previous.delivery()).equals(previous)
                || (self && previous.sameBubble(current)));
    }

    private void showHome(boolean directory) {
        // 切换外观主题会重建 Activity；重建后直接回到设置页，避免跳回会话列表。
        if (reopenSettingsAfterRecreate) {
            reopenSettingsAfterRecreate = false;
            showSettings();
            return;
        }
        boolean returningFromChat = active != null;
        releaseChatPanels();
        socialBack = null;
        groupDetails = null;
        friendRows = null;
        groupRows = null;
        settings = false;
        active = null;
        visibleImages.clear();
        missingImages.clear();
        visibleMessageTimes.clear();
        page = newPage(returningFromChat ? -1 : 0);
        LinearLayout header = bar(directory ? "联系人" : "会话");
        TextView heading = (TextView) header.getChildAt(0);
        if (socialAvailable) {
            TextView profile = avatar(username);
            profile.setBackground(ripple(surface(TINT, 24), false));
            profile.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_YES);
            profile.setContentDescription("我的主页");
            profile.setTooltipText("我的主页");
            profile.setOnClickListener(view -> openMyProfile());
            header.addView(profile, 0, new LinearLayout.LayoutParams(dp(48), dp(48)));
        }
        header.addView(iconButton("设置", R.drawable.ic_settings, false, this::showSettings));
        page.addView(header);

        FrameLayout panels = new FrameLayout(this);
        ScrollView conversations = new ScrollView(this);
        conversations.setVerticalScrollBarEnabled(false);
        contactRows = column();
        conversations.addView(contactRows, new ScrollView.LayoutParams(-1, -2));
        panels.addView(conversations, new FrameLayout.LayoutParams(-1, -1));
        ScrollView contactsPane = new ScrollView(this);
        contactsPane.setVerticalScrollBarEnabled(false);
        LinearLayout addressBook = column();
        contactsPane.addView(addressBook, new ScrollView.LayoutParams(-1, -2));
        panels.addView(contactsPane, new FrameLayout.LayoutParams(-1, -1));
        LinearLayout.LayoutParams space = new LinearLayout.LayoutParams(-1, 0, 1);
        space.topMargin = dp(12);
        page.addView(panels, space);

        FrameLayout dock = new FrameLayout(this);
        dock.setBackground(card(WHITE, 20));
        View highlight = new View(this);
        highlight.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        highlight.setBackground(surface(TINT, 17));
        dock.addView(highlight, new FrameLayout.LayoutParams(dp(64), dp(34), Gravity.LEFT | Gravity.CENTER_VERTICAL));
        LinearLayout actions = new LinearLayout(this);
        actions.setGravity(Gravity.CENTER_VERTICAL);
        ImageButton conversationTab = iconButton("会话", R.drawable.ic_private_chat, false, () -> {});
        ImageButton contactsTab = iconButton("联系人", R.drawable.ic_friends, false, () -> {});
        conversationTab.setBackgroundColor(Color.TRANSPARENT);
        contactsTab.setBackgroundColor(Color.TRANSPARENT);
        actions.addView(conversationTab, new LinearLayout.LayoutParams(0, dp(48), 1));
        actions.addView(contactsTab, new LinearLayout.LayoutParams(0, dp(48), 1));
        dock.addView(actions, new FrameLayout.LayoutParams(-1, -1));
        LinearLayout.LayoutParams dockPosition = new LinearLayout.LayoutParams(-1, dp(56));
        dockPosition.topMargin = dp(10);
        page.addView(dock, dockPosition);

        Consumer<Boolean> moveHighlight = animate -> {
            View selected = directorySelected ? contactsTab : conversationTab;
            float target = (selected.getLeft() + selected.getRight() - highlight.getWidth()) / 2f;
            highlight.animate().cancel();
            if (animate) {
                highlight.animate().translationX(target).setDuration(MOTION_OPEN).setInterpolator(ARRIVE).start();
            } else {
                highlight.setTranslationX(target);
            }
        };
        actions.addOnLayoutChangeListener((view, l, t, r, b, oldL, oldT, oldR, oldB) -> {
            if (r - l != oldR - oldL) moveHighlight.accept(false);
        });
        Consumer<Boolean> select = showDirectory -> {
            if (actions.isLaidOut() && directorySelected == showDirectory) return;
            directorySelected = showDirectory;
            heading.setText(showDirectory ? "联系人" : "会话");
            conversations.setVisibility(showDirectory ? View.GONE : View.VISIBLE);
            contactsPane.setVisibility(showDirectory ? View.VISIBLE : View.GONE);
            conversationTab.setSelected(!showDirectory);
            contactsTab.setSelected(showDirectory);
            conversationTab.setImageTintList(ColorStateList.valueOf(showDirectory ? MUTED : ACCENT));
            contactsTab.setImageTintList(ColorStateList.valueOf(showDirectory ? ACCENT : MUTED));
            socialBack = showDirectory ? conversationTab::performClick : null;
            updateSystemBack();
            if (actions.isLaidOut()) moveHighlight.accept(true);
            if (showDirectory && addressBook.getChildCount() == 0) populateDirectory(addressBook);
        };
        conversationTab.setOnClickListener(view -> select.accept(false));
        contactsTab.setOnClickListener(view -> select.accept(true));
        select.accept(directory);
        renderContacts(!directory && !returningFromChat);
    }

    private void restoreHome() {
        showHome(directorySelected);
    }

    private void tabAction(LinearLayout row, View control) {
        LinearLayout.LayoutParams width = new LinearLayout.LayoutParams(0, -2, 1);
        if (row.getChildCount() > 0) width.setMarginStart(dp(12));
        row.addView(control, width);
    }

    private record Profile(String code, String name, String bio, String friendship) {
        static Profile read(JSONObject value) throws JSONException {
            return new Profile(value.getString("user_code"), value.getString("display_name"),
                    value.getString("bio"), value.getString("friendship"));
        }
    }

    private interface SocialReply {
        void accept(JSONObject reply) throws JSONException;
    }

    private void socialRequest(String type, SocialReply reply, Object... fields) {
        socialRequest(page, type, reply, fields);
    }

    private void socialRequest(LinearLayout source, String type, SocialReply reply, Object... fields) {
        ChatConnection session = connection;
        if (session == null) {
            toast("连接尚未恢复，请稍后重试");
            return;
        }
        socialRequests.execute(() -> {
            try {
                JSONObject response = session.request(packet(type, fields));
                main.post(() -> {
                    if (isDestroyed() || connection != session || (source != null && page != source)) return;
                    try {
                        reply.accept(response);
                    } catch (JSONException error) {
                        toast("服务器响应无效");
                    }
                });
            } catch (IOException | JSONException error) {
                main.post(() -> {
                    if (!isDestroyed() && connection == session && (source == null || page == source)) {
                        toast(errorText(error));
                    }
                });
            }
        });
    }

    private LinearLayout socialPage(String title, Runnable back, boolean slideFromLeft) {
        releaseChatPanels();
        active = null;
        groupDetails = null;
        settings = false;
        contactRows = null;
        friendRows = null;
        groupRows = null;
        socialBack = back;
        page = newPage(slideFromLeft ? -1 : 1, slideFromLeft);
        LinearLayout header = bar(title);
        header.addView(iconButton("返回", R.drawable.ic_back, false, back), 0);
        page.addView(header);
        ScrollView pane = new ScrollView(this);
        pane.setVerticalScrollBarEnabled(false);
        LinearLayout body = column();
        pane.addView(body, new ScrollView.LayoutParams(-1, -2));
        page.addView(pane, new LinearLayout.LayoutParams(-1, 0, 1));
        return body;
    }

    private void populateDirectory(LinearLayout body) {
        addSpaced(body, button("发起私聊", false, this::chooseContact), 0);
        if (socialAvailable) {
            directoryHeading(body, "好友", "添加好友", this::findFriend);
            friendRows = column();
            addSpaced(body, friendRows, 4);
            refreshFriends();
        }
        if (groupsAvailable) {
            directoryHeading(body, "群聊", "创建群聊", this::chooseGroupMembers);
            groupRows = column();
            addSpaced(body, groupRows, 4);
            if (groupDirectory.isEmpty()) refreshGroups(false);
            else renderGroups();
        }
    }

    private void directoryHeading(LinearLayout body, String name, String action, Runnable click) {
        LinearLayout row = new LinearLayout(this);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.addView(title(name), new LinearLayout.LayoutParams(0, -2, 1));
        row.addView(button(action, false, click));
        addSpaced(body, row, 14);
    }

    private static Group readGroup(JSONObject value) throws JSONException {
        String id = value.getString("id");
        if (!MessagePushService.validGroupId(id)) throw new JSONException("服务器返回了无效的群编号");
        return new Group(new Contact(id, value.getString("name"), true), value.getInt("member_count"),
                value.optString("role"), value.optString("announcement"), value.optString("invited_by_user_code"),
                value.optLong("joined_after"));
    }

    private void refreshGroups(boolean reconnected) {
        refreshGroups(reconnected, "");
    }

    private void refreshGroups(boolean reconnected, String affected) {
        socialRequest(null, "group_list", response -> {
            Map<String, Group> refreshed = new LinkedHashMap<>();
            JSONArray groups = response.optJSONArray("groups");
            if (groups != null) {
                for (int i = 0; i < groups.length(); i++) {
                    Group group = readGroup(groups.getJSONObject(i));
                    refreshed.put(key(group.contact().code()), group);
                }
            }
            Set<String> changedMemberships = new HashSet<>();
            for (Map.Entry<String, Group> entry : groupDirectory.entrySet()) {
                Group current = refreshed.get(entry.getKey());
                if (current == null || current.joinedAfter() != entry.getValue().joinedAfter()) {
                    changedMemberships.add(entry.getKey());
                }
            }
            groupDirectory.clear();
            groupDirectory.putAll(refreshed);
            rememberPeerNames();
            for (String group : changedMemberships) {
                if (groupDirectory.containsKey(group)) clearGroupHistory(group);
                else forgetGroup(group);
            }
            if (MessagePushService.validGroupId(affected) && !refreshed.containsKey(key(affected))) {
                MessagePushService.clearGroup(this, ownCode, affected);
            }
            if (active != null && active.group()) {
                Group current = refreshed.get(key(active.code()));
                if (current != null && !active.equals(current.contact())) openChat(current.contact());
                else if (current != null && (reconnected || changedMemberships.contains(key(active.code())))) {
                    renderMessages(false, false);
                    requestHistory(active, "");
                }
            }
            if (groupDetails != null && (reconnected || groupDetails.code().equals(affected))) {
                showGroupDetails(groupDetails);
            }
            renderGroups();
            renderContacts(false);
        });
    }

    private void renderGroups() {
        if (groupRows == null) return;
        groupRows.removeAllViews();
        if (groupDirectory.isEmpty()) {
            addSpaced(groupRows, label("还没有群聊", 14, MUTED), 12);
        }
        for (Group group : groupDirectory.values()) {
            Contact contact = group.contact();
            String summary = group.memberCount() + " 位成员";
            int unread = MessagePushService.unreadCount(this, ownCode, contact.code());
            if (unread > 0) summary += " · " + unread + " 条未读";
            addSpaced(groupRows, personCard(contact.name(), summary, () -> openChat(contact)), 8);
        }
    }

    private void forgetGroup(String group) {
        groupDirectory.remove(group);
        clearGroupHistory(group);
        if (isActive(group) || (groupDetails != null && groupDetails.code().equals(group))) showHome(true);
    }

    private void clearGroupHistory(String group) {
        for (String id : new ArrayList<>(pendingTexts.keySet())) {
            if (group.equals(key(pendingTexts.get(id).peer().code()))) confirmText(id);
        }
        histories.remove(group);
        initializedHistory.remove(group);
        pendingHistory.remove(group);
        historyCursor.remove(group);
        if (download != null && group.equals(key(download.peer().code()))) download = null;
        MessagePushService.clearGroup(this, ownCode, group);
    }

    private void chooseGroupMembers() {
        socialRequest("friend_list", response -> {
            JSONArray values = response.optJSONArray("profiles");
            ArrayList<Profile> friends = new ArrayList<>();
            if (values != null) {
                for (int i = 0; i < values.length(); i++) {
                    Profile profile = Profile.read(values.getJSONObject(i));
                    if ("friend".equals(profile.friendship())) friends.add(profile);
                }
            }
            if (friends.isEmpty()) {
                toast("请先添加好友");
                return;
            }
            ScrollView content = new ScrollView(this);
            LinearLayout body = column();
            body.setPadding(dp(18), dp(12), dp(18), 0);
            content.addView(body);
            EditText name = field("群名称", InputType.TYPE_CLASS_TEXT);
            name.setSingleLine(true);
            body.addView(name);
            ArrayList<android.widget.CheckBox> choices = new ArrayList<>();
            for (Profile friend : friends) {
                android.widget.CheckBox option = new android.widget.CheckBox(this);
                option.setText(friend.name().equals(friend.code()) ? friend.name() : friend.name() + " · " + friend.code());
                option.setTextColor(INK);
                option.setMinHeight(dp(48));
                choices.add(option);
                body.addView(option);
            }
            AlertDialog dialog = new AlertDialog.Builder(this).setTitle("创建群聊").setView(content)
                    .setNegativeButton("取消", null).setPositiveButton("创建", null).create();
            dialog.setOnShowListener(ignored -> dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(view -> {
                String title = name.getText().toString().trim();
                JSONArray members = new JSONArray();
                for (int i = 0; i < choices.size(); i++) {
                    if (choices.get(i).isChecked()) members.put(friends.get(i).code());
                }
                if (title.isEmpty() || title.codePointCount(0, title.length()) > 32) {
                    name.setError("群名需要 1–32 字");
                    return;
                }
                if (members.length() < 1 || members.length() > 19) {
                    toast("请选择 1–19 位好友");
                    return;
                }
                dialog.dismiss();
                socialRequest("group_create", created -> {
                    Group group = readGroup(created.getJSONArray("groups").getJSONObject(0));
                    groupDirectory.put(key(group.contact().code()), group);
                    openChat(group.contact());
                }, "room", title, "users", members);
            }));
            dialog.show();
        });
    }

    private void showGroupDetails(Contact group) {
        socialRequest("group_detail", response -> {
            Group details = readGroup(response.getJSONArray("groups").getJSONObject(0));
            Contact current = details.contact();
            groupDirectory.put(key(current.code()), details);
            boolean owner = "owner".equals(details.role());
            boolean administer = groupManagementAvailable && (owner || "admin".equals(details.role()));
            JSONArray members = response.getJSONArray("profiles");
            LinearLayout body = socialPage(current.name(), () -> openChat(current), false);
            groupDetails = current;
            if (groupManagementAvailable) {
                if (!details.invitedBy().isEmpty()) {
                    addSpaced(body, label("由 " + details.invitedBy() + " 邀请加入", 14, MUTED), 12);
                }
                if (!details.announcement().isEmpty()) {
                    addSpaced(body, label("群公告", 14, MUTED), 12);
                    addSpaced(body, label(details.announcement(), 16, INK), 4);
                }
                if (administer) {
                    if (members.length() < 20) {
                        addSpaced(body, button("邀请好友", false, () -> inviteGroupFriend(current, members)), 10);
                    }
                    addSpaced(body, button("编辑群公告", false,
                            () -> editGroupSetting(current, true, details.announcement())), 8);
                }
                if (owner) addSpaced(body, button("修改群名", false,
                        () -> editGroupSetting(current, false, current.name())), 8);
            }
            addSpaced(body, label(members.length() + " 位成员", 14, MUTED), 12);
            for (int i = 0; i < members.length(); i++) {
                JSONObject member = members.getJSONObject(i);
                String code = member.getString("user_code");
                String name = member.getString("display_name");
                String role = member.optString("role");
                String summary = switch (role) {
                    case "owner" -> code + " · 群主";
                    case "admin" -> code + " · 管理员";
                    default -> code;
                };
                boolean manageMember = administer && !ownCode.equalsIgnoreCase(code) && !"owner".equals(role)
                        && (owner || !"admin".equals(role));
                addSpaced(body, personCard(name, summary, manageMember
                        ? () -> showGroupMemberActions(current, name, code, role, owner)
                        : () -> openProfile(code, () -> showGroupDetails(current))), 8);
            }
            if (owner && groupManagementAvailable) {
                addSpaced(body, label("群主不能直接退出，可转让群主或解散群聊", 14, MUTED), 10);
                addSpaced(body, button("解散群聊", false, () -> new AlertDialog.Builder(this)
                        .setTitle("解散「" + current.name() + "」？").setMessage("所有成员都会被移出，聊天记录会被删除。")
                        .setNegativeButton("取消", null)
                        .setPositiveButton("解散", (dialog, which) -> socialRequest("group_dissolve", dissolved -> {
                            forgetGroup(key(current.code()));
                        }, "group_id", current.code())).show()), 10);
            } else {
                addSpaced(body, button("退出群聊", false, () -> new AlertDialog.Builder(this)
                        .setTitle("退出「" + current.name() + "」？").setNegativeButton("取消", null)
                        .setPositiveButton("退出", (dialog, which) -> socialRequest("group_leave", left -> {
                            forgetGroup(key(current.code()));
                        }, "group_id", current.code())).show()), 14);
            }
        }, "group_id", group.code());
    }

    private void inviteGroupFriend(Contact group, JSONArray members) {
        socialRequest("friend_list", response -> {
            Set<String> present = new HashSet<>();
            for (int index = 0; index < members.length(); index++) {
                present.add(key(members.getJSONObject(index).getString("user_code")));
            }
            ArrayList<Profile> choices = new ArrayList<>();
            JSONArray profiles = response.optJSONArray("profiles");
            if (profiles != null) {
                for (int index = 0; index < profiles.length(); index++) {
                    Profile friend = Profile.read(profiles.getJSONObject(index));
                    if ("friend".equals(friend.friendship()) && !present.contains(key(friend.code()))) choices.add(friend);
                }
            }
            if (choices.isEmpty()) {
                toast("没有可以邀请的好友");
                return;
            }
            String[] labels = choices.stream().map(friend -> friend.name() + " · " + friend.code()).toArray(String[]::new);
            new AlertDialog.Builder(this).setTitle("邀请好友").setNegativeButton("取消", null)
                    .setItems(labels, (dialog, index) -> groupAction(group, "group_invite", choices.get(index).code(), ""))
                    .show();
        });
    }

    private void showGroupMemberActions(Contact group, String name, String code, String role, boolean owner) {
        Map<String, Runnable> actions = new LinkedHashMap<>();
        actions.put("查看个人主页", () -> openProfile(code, () -> showGroupDetails(group)));
        actions.put("移出群聊", () -> confirmGroupAction("将「" + name + "」移出群聊？", "移出",
                () -> groupAction(group, "group_kick", code, "")));
        if (owner) {
            boolean admin = "admin".equals(role);
            actions.put(admin ? "取消管理员" : "设为管理员",
                    () -> groupAction(group, "group_role", code, admin ? "member" : "admin"));
            actions.put("转让群主", () -> confirmGroupAction("将群主转让给「" + name + "」？", "转让",
                    () -> groupAction(group, "group_transfer", code, "")));
        }
        String[] labels = actions.keySet().toArray(new String[0]);
        new AlertDialog.Builder(this).setTitle(name).setNegativeButton("取消", null)
                .setItems(labels, (dialog, index) -> actions.get(labels[index]).run()).show();
    }

    private void confirmGroupAction(String title, String action, Runnable confirm) {
        new AlertDialog.Builder(this).setTitle(title).setNegativeButton("取消", null)
                .setPositiveButton(action, (dialog, which) -> confirm.run()).show();
    }

    private void editGroupSetting(Contact group, boolean announcement, String value) {
        String title = announcement ? "群公告" : "群名称";
        LinearLayout form = column();
        form.setPadding(dp(18), dp(12), dp(18), 0);
        EditText input = field(title, InputType.TYPE_CLASS_TEXT);
        input.setSingleLine(true);
        input.setText(value);
        form.addView(input);
        AlertDialog dialog = new AlertDialog.Builder(this).setTitle("编辑" + title).setView(form)
                .setNegativeButton("取消", null).setPositiveButton("保存", null).create();
        dialog.setOnShowListener(ignored -> dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(view -> {
            String text = input.getText().toString().trim();
            if (text.codePointCount(0, text.length()) > (announcement ? 300 : 32) || (!announcement && text.isEmpty())) {
                input.setError(announcement ? "群公告最多 300 字" : "群名需要 1–32 字");
                return;
            }
            dialog.dismiss();
            groupAction(group, announcement ? "group_announce" : "group_update", "", text);
        }));
        dialog.show();
    }

    private void groupAction(Contact group, String type, String member, String value) {
        socialRequest(type, response -> showGroupDetails(group),
                "group_id", group.code(), "target_user_code", member, "content", value);
    }

    private void refreshFriends() {
        socialRequest("friend_list", response -> {
            friendRows.removeAllViews();
            JSONArray values = response.optJSONArray("profiles");
            if (values == null || values.length() == 0) {
                addSpaced(friendRows, label("还没有好友", 14, MUTED), 12);
                return;
            }
            for (int index = 0; index < values.length(); index++) {
                Profile profile = Profile.read(values.getJSONObject(index));
                String secondary = switch (profile.friendship()) {
                    case "incoming" -> "好友申请";
                    case "outgoing" -> "等待确认";
                    default -> profile.code();
                };
                addSpaced(friendRows, personCard(profile.name(), secondary,
                        () -> openProfile(profile.code(), this::restoreHome)), 7);
            }
        });
    }

    private View personCard(String name, String secondary, Runnable action) {
        LinearLayout entry = new LinearLayout(this);
        entry.setGravity(Gravity.CENTER_VERTICAL);
        entry.setPadding(dp(14), dp(12), dp(14), dp(15));
        entry.setBackground(ripple(bookCard(17), false));
        entry.addView(avatar(name), new LinearLayout.LayoutParams(dp(44), dp(44)));
        LinearLayout details = column();
        details.setPadding(dp(12), 0, 0, 0);
        TextView heading = label(name, 16, INK);
        heading.setTypeface(mediumFont);
        details.addView(heading);
        addSpaced(details, label(secondary, 12, MUTED), 3);
        entry.addView(details, new LinearLayout.LayoutParams(0, -2, 1));
        entry.setOnClickListener(view -> action.run());
        return entry;
    }

    private void findFriend() {
        EditText code = field("对方的用户代码", InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        code.setSingleLine(true);
        LinearLayout body = column();
        body.setPadding(dp(18), dp(12), dp(18), 0);
        body.addView(code);
        AlertDialog dialog = new AlertDialog.Builder(this).setTitle("添加好友").setView(body)
                .setNegativeButton("取消", null).setPositiveButton("查找", null).create();
        dialog.setOnShowListener(ignored -> dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(view -> {
            String target = code.getText().toString().trim();
            if (!MessagePushService.validUserCode(target) || ownCode.equalsIgnoreCase(target)) {
                code.setError("请输入其他用户的有效代码");
                return;
            }
            socialRequest("profile_get", result -> {
                dialog.dismiss();
                showProfile(Profile.read(result.getJSONObject("profile")), this::restoreHome, false);
            }, "target_user_code", target);
        }));
        dialog.show();
    }

    private void openProfile(String code, Runnable back) {
        socialRequest("profile_get", result -> showProfile(Profile.read(result.getJSONObject("profile")), back, false),
                "target_user_code", code);
    }

    private void openMyProfile() {
        socialRequest("profile_get",
                result -> showProfile(Profile.read(result.getJSONObject("profile")), this::restoreHome, true));
    }

    private void showProfile(Profile profile, Runnable back, boolean slideFromLeft) {
        LinearLayout body = socialPage("个人主页", back, slideFromLeft);
        LinearLayout cover = column();
        cover.setPadding(dp(20), dp(22), dp(20), dp(26));
        cover.setBackground(bookCard(22));
        cover.addView(avatar(profile.name()), new LinearLayout.LayoutParams(dp(60), dp(60)));
        addSpaced(cover, title(profile.name()), 11);
        addSpaced(cover, label("用户代码  " + profile.code(), 13, MUTED), 5);
        if (!profile.bio().isEmpty()) addSpaced(cover, label(profile.bio(), 15, INK), 12);
        addSpaced(body, cover, 12);
        if ("self".equals(profile.friendship())) {
            addSpaced(body, button("编辑资料", true, () -> editProfile(profile, back)), 10);
            return;
        }
        LinearLayout actions = new LinearLayout(this);
        tabAction(actions, button("私聊", true, () -> {
            Contact peer = new Contact(profile.code(), profile.name());
            contacts.put(key(peer.code()), peer);
            openChat(peer);
        }));
        if ("none".equals(profile.friendship())) {
            tabAction(actions, button("添加好友", false, () -> socialRequest("friend_request",
                    response -> showProfile(Profile.read(response.getJSONObject("profile")), back, false),
                    "target_user_code", profile.code())));
        } else if ("incoming".equals(profile.friendship())) {
            tabAction(actions, button("同意申请", false, () -> respondToFriend(profile, back, "accept")));
            tabAction(actions, button("拒绝", false, () -> respondToFriend(profile, back, "decline")));
        } else if ("outgoing".equals(profile.friendship())) {
            Button pending = button("等待确认", false, () -> {});
            pending.setEnabled(false);
            tabAction(actions, pending);
        }
        addSpaced(body, actions, 10);
    }

    private void respondToFriend(Profile profile, Runnable back, String action) {
        socialRequest("friend_respond", response -> showProfile(Profile.read(response.getJSONObject("profile")), back, false),
                "target_user_code", profile.code(), "action", action);
    }

    private void editProfile(Profile profile, Runnable back) {
        LinearLayout form = column();
        form.setPadding(dp(18), dp(12), dp(18), 0);
        EditText name = field("昵称", InputType.TYPE_CLASS_TEXT);
        EditText bio = field("个人简介", InputType.TYPE_CLASS_TEXT);
        name.setSingleLine(true);
        bio.setSingleLine(true);
        name.setText(profile.name());
        bio.setText(profile.bio());
        form.addView(name);
        addSpaced(form, bio, 8);
        AlertDialog dialog = new AlertDialog.Builder(this).setTitle("编辑资料").setView(form)
                .setNegativeButton("取消", null).setPositiveButton("保存", null).create();
        dialog.setOnShowListener(ignored -> dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(view -> {
            try {
                JSONObject changes = new JSONObject().put("display_name", name.getText().toString())
                        .put("bio", bio.getText().toString());
                socialRequest("profile_save", response -> {
                    dialog.dismiss();
                    showProfile(Profile.read(response.getJSONObject("profile")), back, false);
                }, "profile", changes);
            } catch (JSONException error) {
                name.setError(errorText(error));
            }
        }));
        dialog.show();
    }

    private void renderContacts(boolean animate) {
        if (contactRows == null) return;
        boolean reveal = animate || (contactRows.getChildCount() == 1 && contactRows.getChildAt(0) instanceof TextView);
        contactRows.removeAllViews();
        List<Contact> conversations = new ArrayList<>();
        if (ownCode != null && !ownCode.isEmpty()) {
            conversations.add(new Contact(ownCode, MlsSessionManager.FILE_HELPER_TITLE));
        }
        for (Contact c : contacts.values()) {
            if (ownCode == null || !ownCode.equalsIgnoreCase(c.code())) {
                conversations.add(c);
            }
        }
        for (Group group : groupDirectory.values()) conversations.add(group.contact());
        if (conversations.isEmpty()) {
            TextView empty = label("还没有会话", 15, MUTED);
            empty.setGravity(Gravity.CENTER);
            empty.setPadding(dp(12), dp(42), dp(12), dp(42));
            contactRows.addView(empty);
        }
        int index = 0;
        for (Contact person : conversations) {
            LinearLayout entry = new LinearLayout(this);
            entry.setGravity(Gravity.CENTER_VERTICAL);
            entry.setPadding(dp(13), dp(12), dp(13), dp(12));
            entry.setMinimumHeight(dp(71));
            entry.setBackground(ripple(bookCard(17), false));
            entry.setFocusable(true);
            entry.addView(avatar(person.name()), new LinearLayout.LayoutParams(dp(44), dp(44)));

            LinearLayout identity = column();
            TextView name = label(person.name(), 16, INK);
            name.setTypeface(mediumFont);
            name.setMaxLines(1);
            name.setEllipsize(TextUtils.TruncateAt.END);
            identity.addView(name);
            ChatMessage latest = null;
            Map<String, ChatMessage> conversation = histories.get(key(person.code()));
            if (conversation != null) {
                latest = conversation.values().stream().max(MESSAGE_ORDER).orElse(null);
            }
            String preview = latest == null ? (person.group() ? "群聊" : person.code())
                    : latest.imageSize() > 0 ? "图片" : latest.text();
            TextView summary = label(preview, 13, MUTED);
            summary.setMaxLines(1);
            summary.setEllipsize(TextUtils.TruncateAt.END);
            addSpaced(identity, summary, 3);
            LinearLayout.LayoutParams identityPosition = new LinearLayout.LayoutParams(0, -2, 1);
            identityPosition.setMarginStart(dp(12));
            entry.addView(identity, identityPosition);
            if (latest != null) {
                TextView time = label(messageTime(latest, false), 12, MUTED);
                time.setPadding(dp(8), 0, 0, 0);
                entry.addView(time);
            }
            int unread = MessagePushService.unreadCount(this, ownCode, person.code());
            if (unread > 0) {
                TextView badge = label(unread > 99 ? "99+" : Integer.toString(unread), 12, WHITE);
                badge.setGravity(Gravity.CENTER);
                badge.setContentDescription(unread > 99 ? "超过 99 条未读消息" : unread + " 条未读消息");
                badge.setPadding(dp(6), dp(3), dp(6), dp(3));
                badge.setBackground(surface(ACCENT_FILL, 12));
                LinearLayout.LayoutParams badgePosition = new LinearLayout.LayoutParams(-2, -2);
                badgePosition.setMarginStart(dp(8));
                entry.addView(badge, badgePosition);
            }
            entry.setOnClickListener(view -> openChat(person));
            addSpaced(contactRows, entry, 6);
            if (reveal && index < 6) {
                entry.setAlpha(0f);
                entry.setTranslationY(-dp(12));
                entry.animate().alpha(1f).translationY(0f).setStartDelay(index * 40L)
                        .setDuration(MOTION_ENTER).setInterpolator(ARRIVE).start();
            }
            index++;
        }
    }

    private void chooseContact() {
        EditText code = field("对方的用户代码", InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        code.setSingleLine(true);
        LinearLayout body = column();
        body.setPadding(dp(22), dp(12), dp(22), 0);
        body.addView(code);
        new AlertDialog.Builder(this).setTitle("发起私信").setView(body).setNegativeButton("取消", null)
                .setPositiveButton("打开", (dialog, which) -> send("dm_lookup", "target_user_code",
                        code.getText().toString().trim(), "command_id", UUID.randomUUID().toString())).show();
    }

    private void openChat(Contact contact) {
        if (isActive(contact.code())) {
            scroll.jumpToLatest();
            return;
        }
        releaseChatPanels();
        socialBack = contact.group() || directorySelected ? () -> showHome(true) : null;
        friendRows = null;
        groupRows = null;
        groupDetails = null;
        active = contact;
        settings = false;
        selectedQuote = null;
        visibleHistoryLimit = INITIAL_HISTORY;
        revealedSearchMessage = null;
        if (contact.group()) MessagePushService.clearGroup(this, ownCode, contact.code());
        else MessagePushService.markRead(this, ownCode, contact.code());
        contactRows = null;
        page = newPage(1);
        LinearLayout header = bar(contact.name());
        header.addView(iconButton("返回", R.drawable.ic_back, false, () -> {
            if (!isActive(contact.code())) return;
            if (chatSearch.open) chatSearch.setOpen(false);
            else if (socialBack != null) socialBack.run();
            else showHome(false);
        }), 0);
        LinearLayout.LayoutParams iconPosition = new LinearLayout.LayoutParams(dp(36), dp(36));
        iconPosition.setMarginStart(dp(9));
        TextView identity = avatar(contact.name());
        if (contact.group()) {
            identity.setContentDescription("群聊详情");
            identity.setOnClickListener(view -> showGroupDetails(contact));
        } else if (socialAvailable) {
            identity.setContentDescription("查看 " + contact.name() + " 的个人主页");
            identity.setOnClickListener(view -> openProfile(contact.code(), () -> openChat(contact)));
        }
        header.addView(identity, 1, iconPosition);
        ImageButton search = iconButton("搜索", R.drawable.ic_search, false, () -> {
            if (isActive(contact.code())) chatSearch.setOpen(true);
        });
        header.addView(search);
        FrameLayout headerSlot = new FrameLayout(this);
        headerSlot.addView(header, new FrameLayout.LayoutParams(-1, -2));
        page.addView(headerSlot);

        boolean isSelfHelper = !contact.group() && ownCode != null && ownCode.equalsIgnoreCase(contact.code());
        boolean isAiBot = !contact.group() && !isSelfHelper
                && MlsSessionManager.isBotPeer(contact.formalBot(), botPlatformAvailable, contact.code(), contact.name());
        boolean isEncryptedChat = contact.group()
                ? e2eeGroupTextAvailable
                : (e2eeDmTextAvailable && !isAiBot);
        if (isSelfHelper || isAiBot || isEncryptedChat) {
            String badgeText = isAiBot
                    ? "🤖 AI 对话 · 非加密"
                    : isSelfHelper
                            ? (isEncryptedChat ? "🔒 我的设备 · 端到端加密 · 跨设备互传" : "我的设备 · 跨设备互传")
                            : "🔒 端到端加密";
            TextView chatBadge = label(badgeText, 12, isAiBot ? MUTED : ACCENT);
            chatBadge.setPadding(dp(12), dp(4), dp(12), dp(4));
            page.addView(chatBadge);
        }

        chatBody = new FrameLayout(this);
        LinearLayout conversation = column();
        chatBody.addView(conversation, new FrameLayout.LayoutParams(-1, -1));
        page.addView(chatBody, new LinearLayout.LayoutParams(-1, 0, 1));
        chatSearch = new ChatSearch(contact, headerSlot, header, search, chatBody, conversation);

        FrameLayout messageArea = new FrameLayout(this);
        scroll = new ConversationScroll();
        scroll.setVerticalScrollBarEnabled(false);
        scroll.setClipToPadding(false);
        scroll.setPadding(0, dp(8), 0, dp(9));
        messages = column();
        messages.setClipChildren(false);
        scroll.addView(messages, new ScrollView.LayoutParams(-1, -2));
        messageArea.addView(scroll, new FrameLayout.LayoutParams(-1, -1));
        ImageButton latest = iconButton("回到最新消息", R.drawable.ic_jump_latest, false, scroll::jumpToLatest);
        latest.setBackground(ripple(card(WHITE, 24), false));
        latest.setVisibility(View.GONE);
        latest.setElevation(dp(2));
        scroll.latestButton = latest;
        FrameLayout.LayoutParams latestPosition = new FrameLayout.LayoutParams(dp(48), dp(48),
                Gravity.BOTTOM | Gravity.END);
        latestPosition.bottomMargin = dp(10);
        latestPosition.setMarginEnd(dp(6));
        messageArea.addView(latest, latestPosition);
        conversation.addView(messageArea, new LinearLayout.LayoutParams(-1, 0, 1));

        quoteBar = new LinearLayout(this);
        quoteBar.setGravity(Gravity.CENTER_VERTICAL);
        quoteBar.setPadding(dp(12), 0, dp(5), 0);
        quoteBar.setBackground(card(WHITE, 15));
        quotePreview = label("", 13, MUTED);
        quotePreview.setMaxLines(1);
        quotePreview.setEllipsize(TextUtils.TruncateAt.END);
        quoteBar.addView(quotePreview, new LinearLayout.LayoutParams(0, -2, 1));
        Button cancelQuote = button("×", false, () -> {
            selectedQuote = null;
            quoteBar.setVisibility(View.GONE);
        });
        cancelQuote.setContentDescription("取消引用");
        quoteBar.addView(cancelQuote);
        quoteBar.setVisibility(View.GONE);
        addSpaced(conversation, quoteBar, 6);

        LinearLayout composer = new LinearLayout(this);
        composer.setGravity(Gravity.BOTTOM);
        composer.setPadding(dp(5), dp(5), dp(5), dp(5));
        composer.setBackground(card(WHITE, 21));
        ImageButton attachment = iconButton(filesAvailable ? "附件" : "图片", R.drawable.ic_attachment,
                false, () -> {
                    if (!isActive(contact.code())) return;
                    if (filesAvailable) composerPanels.toggle(ComposerTool.ATTACHMENT);
                    else launchAttachmentPicker(contact, true);
                });
        attachment.setEnabled(imagesAvailable || filesAvailable);
        if (contact.group() && !groupAttachmentsAvailable) attachment.setVisibility(View.GONE);
        composer.addView(attachment);
        ImageButton emoji = iconButton("选择表情", R.drawable.ic_emoji, false, () -> {
            if (isActive(contact.code())) composerPanels.toggle(ComposerTool.EMOJI);
        });
        LinearLayout.LayoutParams emojiPosition = new LinearLayout.LayoutParams(dp(48), dp(48));
        emojiPosition.setMarginStart(dp(4));
        composer.addView(emoji, emojiPosition);
        draftInput = field("输入消息", InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_MULTI_LINE);
        draftInput.setGravity(Gravity.CENTER_VERTICAL);
        draftInput.setMaxLines(4);
        draftInput.setBackgroundColor(Color.TRANSPARENT);
        String draftKey = accountKey("draft", key(contact.code()));
        draftInput.setText(preferences().getString(draftKey, ""));
        draftInput.setOnTouchListener((view, event) -> {
            if (event.getActionMasked() == MotionEvent.ACTION_DOWN && isActive(contact.code())) composerPanels.hide();
            return false;
        });
        composer.addView(draftInput, new LinearLayout.LayoutParams(0, -2, 1));
        ImageButton sendButton = iconButton("发送", R.drawable.ic_send, true, () -> {
            // 输入法还在组字（拼音没上屏）时不能把原始拼音发出去：先让 IME 提交候选词。
            if (BaseInputConnection.getComposingSpanStart(draftInput.getText()) >= 0) {
                draftInput.setError(null);
                InputMethodManager manager = (InputMethodManager) getSystemService(INPUT_METHOD_SERVICE);
                if (manager != null) manager.viewClicked(draftInput);
                return;
            }
            String text = draftInput.getText().toString();
            if (text.trim().isEmpty()) return;
            if (selectedQuote != null) text = quoteLine(contact, selectedQuote) + "\n" + text;
            String id = UUID.randomUUID().toString();
            PendingText pending = new PendingText(contact, text, Instant.now());
            try {
                if (packet("private_chat", "content", text).toString().getBytes(StandardCharsets.UTF_8).length
                        > ChatConnection.MAX_TEXT_BYTES) {
                    draftInput.setError("消息太长，请分段发送");
                    return;
                }
                String stored = new JSONObject().put("peer", contact.code()).put("name", contact.name()).put("group", contact.group())
                        .put("text", text).put("time", pending.time().toString()).toString();
                if (!preferences().edit().putString(accountKey("outbox", id), stored).remove(draftKey).commit()) {
                    toast("无法保存待发送消息");
                    return;
                }
            } catch (JSONException error) {
                toast("无法保存待发送消息");
                return;
            }
            pendingTexts.put(id, pending);
            addMessage(contact.code(), new ChatMessage(id, ownCode, username, text, 0, pending.time(), "", 0, false, null), true);
            draftInput.setText("");
            selectedQuote = null;
            quoteBar.setVisibility(View.GONE);
            composerPanels.hide();
            sendPendingText(id);
        });
        sendButton.setEnabled(!draftInput.getText().toString().trim().isEmpty());
        draftInput.addTextChangedListener(new TextWatcher() {
            @Override public void beforeTextChanged(CharSequence s, int start, int count, int after) {}
            @Override public void onTextChanged(CharSequence s, int start, int before, int count) {
                sendButton.setEnabled(!s.toString().trim().isEmpty());
                // 组字中的拼音不写进草稿，否则重进会话会看到一串未上屏的拼音。
                if (s instanceof Spannable && BaseInputConnection.getComposingSpanStart((Spannable) s) >= 0) return;
                SharedPreferences.Editor drafts = preferences().edit();
                if (s.length() == 0) drafts.remove(draftKey);
                else drafts.putString(draftKey, s.toString());
                drafts.apply();
            }
            @Override public void afterTextChanged(Editable s) {}
        });
        composer.addView(sendButton);
        addSpaced(conversation, composer, 6);
        composerPanels = new ComposerPanels(contact, composer, draftInput, attachment, emoji);
        chatBody.addView(composerPanels, new FrameLayout.LayoutParams(-1, -1));
        renderMessages(true);
        requestHistory(contact, "");
    }

    private void releaseChatPanels() {
        if (chatSearch != null) {
            chatSearch.dispose();
            chatSearch = null;
        }
        if (composerPanels != null) {
            composerPanels.dispose();
            composerPanels = null;
        }
    }

    private void revealSearchMatch(Contact peer, ChatMessage row) {
        scroll.pauseFollowing();
        revealedSearchMessage = messageKey(row);
        addMessage(peer.code(), row, false);
        ScrollView current = scroll;
        if (messages.findViewWithTag(revealedSearchMessage) == null) renderMessages(false);
        View target = messages.findViewWithTag(revealedSearchMessage);
        if (target == null) return;
        current.getViewTreeObserver().addOnPreDrawListener(new ViewTreeObserver.OnPreDrawListener() {
            @Override public boolean onPreDraw() {
                current.getViewTreeObserver().removeOnPreDrawListener(this);
                current.scrollTo(0, target.getTop());
                return true;
            }
        });
        target.setAlpha(0.55f);
        target.animate().alpha(1f).setDuration(MOTION_OPEN).start();
    }

    private final class ChatSearch {
        private final Contact contact;
        private final FrameLayout origin;
        private final LinearLayout header;
        private final ImageButton anchor;
        private final FrameLayout body;
        private final LinearLayout conversation;
        private final PathInterpolator opening = new PathInterpolator(.22f, 1f, .36f, 1f);
        private final PathInterpolator closing = new PathInterpolator(.4f, 0f, .62f, 1f);
        private final OvershootInterpolator closePop = new OvershootInterpolator(.85f);
        private final ArgbEvaluator colors = new ArgbEvaluator();
        private FrameLayout bar;
        private FrameLayout layer;
        private View shade;
        private ScrollView panel;
        private LinearLayout results;
        private EditText query;
        private ImageButton cancel;
        private ImageButton submitButton;
        private ValueAnimator barMotion;
        private ValueAnimator panelMotion;
        private float extent;
        private float panelExtent;
        private boolean open;
        private String command = "";
        private String submittedKeyword = "";

        ChatSearch(Contact contact, FrameLayout origin, LinearLayout header, ImageButton anchor,
                   FrameLayout body, LinearLayout conversation) {
            this.contact = contact;
            this.origin = origin;
            this.header = header;
            this.anchor = anchor;
            this.body = body;
            this.conversation = conversation;
        }

        private void createViews() {
            bar = new FrameLayout(MainActivity.this) {
                private final RectF bounds = new RectF();
                private final android.graphics.Path outline = new android.graphics.Path();
                private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);

                private void updateBounds() {
                    bounds.set(anchor.getLeft() * (1 - extent), anchor.getTop() * (1 - extent),
                            anchor.getRight() + (getWidth() - anchor.getRight()) * extent,
                            anchor.getBottom() + (getHeight() - anchor.getBottom()) * extent);
                }

                @Override protected void dispatchDraw(Canvas canvas) {
                    updateBounds();
                    float radius = dp(14) + dp(6) * extent;
                    outline.rewind();
                    outline.addRoundRect(bounds, radius, radius, android.graphics.Path.Direction.CW);
                    paint.setStyle(Paint.Style.FILL);
                    paint.setColor((int) colors.evaluate(extent, TINT, WHITE));
                    canvas.drawPath(outline, paint);
                    int save = canvas.save();
                    canvas.clipPath(outline);
                    super.dispatchDraw(canvas);
                    canvas.restoreToCount(save);
                    paint.setStyle(Paint.Style.STROKE);
                    paint.setStrokeWidth(dp(1));
                    paint.setColor(OUTLINE);
                    paint.setAlpha(Math.round(255 * extent));
                    canvas.drawRoundRect(bounds, radius, radius, paint);
                }

                @Override public boolean dispatchTouchEvent(MotionEvent event) {
                    if (event.getActionMasked() == MotionEvent.ACTION_DOWN) {
                        updateBounds();
                        if (!bounds.contains(event.getX(), event.getY())) return false;
                    }
                    return super.dispatchTouchEvent(event);
                }
            };
            LinearLayout controls = new LinearLayout(MainActivity.this);
            controls.setGravity(Gravity.CENTER_VERTICAL);
            controls.setPadding(dp(7), dp(5), dp(7), dp(5));
            submitButton = iconButton("搜索", R.drawable.ic_search, false, () -> {
                if (open) submit();
                else setOpen(true);
            });
            submitButton.setTranslationZ(dp(1));
            controls.addView(submitButton);
            query = field("搜索聊天记录", InputType.TYPE_CLASS_TEXT);
            query.setSingleLine(true);
            query.setImeOptions(EditorInfo.IME_ACTION_SEARCH);
            query.setBackgroundColor(Color.TRANSPARENT);
            controls.addView(query, new LinearLayout.LayoutParams(0, -2, 1));
            cancel = iconButton("关闭搜索", R.drawable.ic_close, false, () -> setOpen(false));
            cancel.setBackground(new InsetDrawable(ripple(surface(TINT, 18), false), dp(6)));
            controls.addView(cancel);
            controls.addOnLayoutChangeListener((view, left, top, right, bottom, oldLeft, oldTop, oldRight, oldBottom) ->
                    positionSearchButton());
            query.setOnEditorActionListener((view, action, event) -> {
                if (action != EditorInfo.IME_ACTION_SEARCH && (event == null
                        || event.getKeyCode() != KeyEvent.KEYCODE_ENTER || event.getAction() != KeyEvent.ACTION_DOWN)) {
                    return false;
                }
                submit();
                return true;
            });
            bar.addView(controls, new FrameLayout.LayoutParams(-1, -1));
            origin.addView(bar, new FrameLayout.LayoutParams(-1, -1));

            layer = new FrameLayout(MainActivity.this);
            shade = new View(MainActivity.this);
            shade.setBackgroundColor(0x99000000);
            shade.setContentDescription("关闭搜索");
            shade.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            shade.setOnClickListener(view -> setOpen(false));
            layer.addView(shade, new FrameLayout.LayoutParams(-1, -1));
            panel = new ScrollView(MainActivity.this);
            panel.setBackground(card(WHITE, 20));
            panel.setClipToOutline(true);
            panel.setElevation(dp(5));
            panel.setClickable(true);
            panel.setVerticalScrollBarEnabled(false);
            panel.setVisibility(View.GONE);
            results = column();
            results.setPadding(dp(10), dp(10), dp(10), dp(10));
            panel.addView(results, new ScrollView.LayoutParams(-1, -2));
            FrameLayout.LayoutParams placement = new FrameLayout.LayoutParams(-1, -2, Gravity.TOP);
            placement.topMargin = dp(8);
            layer.addView(panel, placement);
            body.addView(layer, new FrameLayout.LayoutParams(-1, -1));
        }

        void setOpen(boolean value) {
            if (open == value) return;
            open = value;
            if (value && composerPanels != null) composerPanels.hide();
            if (bar == null) createViews();
            if (value) {
                anchor.setAlpha(0f);
                header.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS);
                conversation.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS);
                bar.setVisibility(View.VISIBLE);
                layer.setVisibility(View.VISIBLE);
            } else {
                command = "";
                hideKeyboard();
                header.setVisibility(View.VISIBLE);
            }
            ValueAnimator previous = barMotion;
            barMotion = null;
            if (previous != null) previous.cancel();
            float target = value ? 1f : 0f;
            ValueAnimator move = ValueAnimator.ofFloat(extent, target);
            barMotion = move;
            move.setDuration(Math.max(70, Math.round((value ? 300 : 220) * Math.abs(target - extent))));
            move.setInterpolator(value ? opening : closing);
            move.addUpdateListener(animation -> {
                extent = (float) animation.getAnimatedValue();
                applyMotion();
            });
            move.addListener(new AnimatorListenerAdapter() {
                @Override public void onAnimationEnd(Animator animation) {
                    if (barMotion != animation) return;
                    barMotion = null;
                    if (open && bar.isAttachedToWindow()) {
                        header.setVisibility(View.INVISIBLE);
                        query.requestFocus();
                        getSystemService(InputMethodManager.class).showSoftInput(query, InputMethodManager.SHOW_IMPLICIT);
                    } else if (!open) {
                        restoreHeader();
                    }
                }
            });
            applyMotion();
            move.start();
        }

        private void applyMotion() {
            positionSearchButton();
            float cancelProgress = Math.max(0, (extent - .59f) / .41f);
            cancel.setVisibility(cancelProgress > 0f ? View.VISIBLE : View.INVISIBLE);
            cancel.setAlpha(Math.min(1f, cancelProgress * 1.5f));
            float cancelScale = .64f + .36f * closePop.getInterpolation(cancelProgress);
            cancel.setScaleX(cancelScale);
            cancel.setScaleY(cancelScale);
            float queryProgress = Math.max(0, (extent - .74f) / .26f);
            query.setVisibility(queryProgress > 0f ? View.VISIBLE : View.INVISIBLE);
            query.setAlpha(queryProgress);
            shade.setAlpha(.19f * extent);
            float revealed = Math.min(extent, panelExtent);
            panel.setAlpha(revealed);
            panel.setTranslationY(-dp(7) * (1 - revealed));
            bar.invalidate();
        }

        private void positionSearchButton() {
            submitButton.setTranslationX((anchor.getLeft() - submitButton.getLeft()) * (1 - extent));
        }

        private void hideKeyboard() {
            getSystemService(InputMethodManager.class).hideSoftInputFromWindow(query.getWindowToken(), 0);
            query.clearFocus();
        }

        private void restoreHeader() {
            header.setVisibility(View.VISIBLE);
            anchor.setAlpha(1f);
            header.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_AUTO);
            conversation.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_AUTO);
            bar.setVisibility(View.GONE);
            layer.setVisibility(View.GONE);
            TransitionManager.endTransitions(layer);
            if (panelMotion != null) panelMotion.cancel();
            panelMotion = null;
            panelExtent = 0;
            panel.setVisibility(View.GONE);
            query.setText("");
            query.setError(null);
            results.removeAllViews();
        }

        void dispose() {
            if (bar == null) return;
            ValueAnimator previous = barMotion;
            barMotion = null;
            if (previous != null) previous.cancel();
            if (query.hasFocus()) hideKeyboard();
            restoreHeader();
        }

        private void resetResults() {
            if (panel.getVisibility() != View.VISIBLE) {
                panel.setVisibility(View.VISIBLE);
                panelMotion = ValueAnimator.ofFloat(0f, 1f);
                panelMotion.setDuration(MOTION_OPEN);
                panelMotion.setInterpolator(opening);
                panelMotion.addUpdateListener(animation -> {
                    panelExtent = (float) animation.getAnimatedValue();
                    applyMotion();
                });
                panelMotion.start();
            } else {
                ChangeBounds resize = new ChangeBounds();
                resize.addTarget(panel);
                resize.setDuration(MOTION_SURFACE);
                resize.setInterpolator(opening);
                TransitionManager.beginDelayedTransition(layer, resize);
            }
            results.removeAllViews();
            panel.scrollTo(0, 0);
        }

        private void status(String text, int color) {
            resetResults();
            addSearchStatus(text, color);
        }

        private void addSearchStatus(String text, int color) {
            TextView status = label(text, 14, color);
            status.setPadding(dp(10), dp(10), dp(10), dp(10));
            status.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
            results.addView(status);
        }

        private void submit() {
            String keyword = query.getText().toString().trim();
            if (keyword.isEmpty() || connection == null) {
                query.setError(keyword.isEmpty() ? "请输入关键词" : "连接尚未恢复");
                return;
            }
            hideKeyboard();
            command = UUID.randomUUID().toString();
            submittedKeyword = keyword;
            status("正在搜索…", MUTED);
            send(contact.group() ? "group_history" : "history_request", "private", !contact.group(),
                    contact.group() ? "group_id" : "target_user_code", contact.code(), "limit", HISTORY_PAGE,
                    "search_query", keyword, "command_id", command);
        }

        boolean error(String received, String detail) {
            if (command.isEmpty() || !command.equals(received)) return false;
            command = "";
            status(detail, DANGER);
            return true;
        }

        void connectionLost() {
            error(command, "连接已断开，请重新搜索");
        }

        void receive(JSONObject packet) throws JSONException {
            if (command.isEmpty() || !command.equals(packet.optString("command_id"))
                    || !isActive(packet.getString(contact.group() ? "group_id" : "target_user_code"))) return;
            command = "";
            JSONArray matches = packet.optJSONArray("messages");
            if (matches == null || matches.length() == 0) {
                status("未找到匹配消息", MUTED);
                return;
            }
            resetResults();
            for (int index = matches.length() - 1; index >= 0; index--) {
                ChatMessage row = message(matches.getJSONObject(index));
                String body = messageText(row);
                int match = body.indexOf(submittedKeyword);
                if (row.recalled() || match < 0) continue;
                LinearLayout result = column();
                result.setPadding(dp(12), dp(9), dp(12), dp(9));
                result.setMinimumHeight(dp(48));
                result.setFocusable(true);
                result.setBackground(ripple(surface(TINT, 10), false));
                TextView excerpt = label("", 15, INK);
                excerpt.setText(searchExcerpt(body, match));
                excerpt.setMaxLines(2);
                excerpt.setEllipsize(TextUtils.TruncateAt.END);
                result.addView(excerpt, new LinearLayout.LayoutParams(-1, -2));
                String time = messageTime(row, false);
                if (!time.isEmpty()) addSpaced(result, label(time, 11, MUTED), 3);
                result.setOnClickListener(view -> {
                    if (!open) return;
                    setOpen(false);
                    revealSearchMatch(contact, row);
                });
                addSpaced(results, result, results.getChildCount() == 0 ? 0 : 5);
            }
            if (results.getChildCount() == 0) addSearchStatus("未找到匹配消息", MUTED);
        }

        private CharSequence searchExcerpt(String body, int match) {
            int start = Math.max(0, match - 14);
            if (start > 0 && Character.isLowSurrogate(body.charAt(start))) start--;
            int matchEnd = match + submittedKeyword.length();
            int end = Math.min(body.length(), matchEnd + 58);
            if (end < body.length() && Character.isLowSurrogate(body.charAt(end))) end++;
            String lead = start == 0 ? "" : "…";
            String trail = end == body.length() ? "" : "…";
            SpannableStringBuilder excerpt = new SpannableStringBuilder(
                    lead + body.substring(start, end).replace('\n', ' ').replace('\r', ' ') + trail);
            int first = lead.length() + match - start;
            int last = first + submittedKeyword.length();
            excerpt.setSpan(new ForegroundColorSpan(ACCENT), first, last, 0);
            excerpt.setSpan(new StyleSpan(Typeface.BOLD), first, last, 0);
            return excerpt;
        }
    }

    private String accountKey(String type, String value) {
        return type + ":" + key(ownCode) + ":" + value;
    }

    private void restorePendingTexts() {
        String prefix = accountKey("outbox", "");
        for (Map.Entry<String, ?> entry : preferences().getAll().entrySet()) {
            if (!entry.getKey().startsWith(prefix)) continue;
            String id = entry.getKey().substring(prefix.length());
            try {
                if (!(entry.getValue() instanceof String json)) throw new JSONException("记录格式无效");
                JSONObject stored = new JSONObject(json);
                Contact peer = new Contact(stored.getString("peer"), stored.getString("name"), stored.optBoolean("group"));
                String text = stored.getString("text");
                Instant time = Instant.parse(stored.getString("time"));
                pendingTexts.put(id, new PendingText(peer, text, time));
                if (!peer.group()) contacts.putIfAbsent(key(peer.code()), peer);
                addMessage(peer.code(), new ChatMessage(id, ownCode, username, text, 0, time, "failed", 0, false, null), false);
            } catch (JSONException | DateTimeParseException error) {
                toast("无法恢复待发送消息 " + id + " · " + errorText(error));
            }
        }
    }

    private void sendPendingText(String id) {
        PendingText pending = pendingTexts.get(id);
        if (pending == null) return;
        ChatConnection session = connection;
        if (!foreground || session == null) {
            failText(id);
            showConnectionStatus("连接尚未恢复");
            reconnect.run();
            return;
        }
        updatePendingStatus(id, pending, "sending");
        writers.execute(() -> {
            try {
                boolean group = pending.peer().group();
                MlsSessionManager mls = mlsSession;
                boolean isSelfHelper = !group && ownCode != null && ownCode.equalsIgnoreCase(pending.peer().code());
                boolean isAiBot = !group && !isSelfHelper
                        && MlsSessionManager.isBotPeer(pending.peer().formalBot(), botPlatformAvailable, pending.peer().code(), pending.peer().name());
                JSONObject wire;
                if (lanMode && group) {
                    if (e2eeGroupTextAvailable && mls != null) {
                        String gid = MlsSessionManager.roomGroupId(pending.peer().code());
                        mls.ensureEncryptedGroup(gid, pending.peer().code(), List.of(), session::request);
                        JSONObject crypto = mls.protectTextEnvelope(gid, id, pending.text());
                        wire = packet("chat", "room", pending.peer().code(), "content", "", "crypto", crypto, "message_id", id);
                    } else {
                        wire = packet("chat", "room", pending.peer().code(), "content", pending.text(), "message_id", id);
                    }
                } else if (group && e2eeGroupTextAvailable && mls != null) {
                    String gid = MlsSessionManager.onlineGroupId(pending.peer().code());
                    List<String> targets = new ArrayList<>();
                    if (ownCode != null) targets.add(ownCode);
                    mls.ensureEncryptedGroup(gid, pending.peer().code(), targets, session::request);
                    JSONObject crypto = mls.protectTextEnvelope(gid, id, pending.text());
                    wire = packet("group_send", "group_id", pending.peer().code(), "content", "", "crypto", crypto, "message_id", id);
                } else if (!group && e2eeDmTextAvailable && mls != null && !isAiBot && ownCode != null) {
                    String gid = MlsSessionManager.dmGroupId(ownCode, pending.peer().code());
                    List<String> targets = isSelfHelper
                            ? List.of(ownCode)
                            : List.of(ownCode, pending.peer().code());
                    mls.ensureEncryptedGroup(gid, "", targets, session::request);
                    JSONObject crypto = mls.protectTextEnvelope(gid, id, pending.text());
                    wire = packet("private_chat", "target_user_code", pending.peer().code(), "content", "", "crypto", crypto, "message_id", id);
                } else {
                    wire = packet(group ? "group_send" : "private_chat",
                            group ? "group_id" : "target_user_code", pending.peer().code(),
                            "content", pending.text(), "message_id", id);
                }
                session.send(wire);
            } catch (IOException | JSONException error) {
                main.post(() -> {
                    if (connection != session || !pendingTexts.containsKey(id)) return;
                    failText(id);
                    toast("消息发送失败 · " + errorText(error));
                    if (error instanceof IOException) {
                        disconnect();
                        reconnect.run();
                    }
                });
            }
        });
    }

    private void confirmText(String id) {
        if (pendingTexts.remove(id) != null) preferences().edit().remove(accountKey("outbox", id)).apply();
    }

    private void failText(String id) {
        PendingText pending = pendingTexts.get(id);
        if (pending != null) updatePendingStatus(id, pending, "failed");
    }

    private void updatePendingStatus(String id, PendingText pending, String state) {
        Map<String, ChatMessage> history = histories.get(key(pending.peer().code()));
        String identifier = key(ownCode) + ":" + id;
        ChatMessage row = history.get(identifier).withDelivery(state);
        history.put(identifier, row);
        TextView time = visibleMessageTimes.get(identifier);
        if (time != null) setMessageStatus(time, row, true);
    }

    private void requestHistory(Contact contact, String before) {
        String peer = key(contact.code());
        if (connection == null || pendingHistory.putIfAbsent(peer, before) != null) return;
        if (lanMode && contact.group()) {
            send("room_join", "room", contact.code());
            send("history_request", "private", false, "room", contact.code(), "limit", HISTORY_PAGE,
                    "before_message_id", before, "command_id", "history:" + peer);
            return;
        }
        send(contact.group() ? "group_history" : "history_request", "private", !contact.group(),
                contact.group() ? "group_id" : "target_user_code", contact.code(), "limit", HISTORY_PAGE,
                "before_message_id", before, "command_id", "history:" + peer);
    }

    private void followConversation(boolean smooth, int previousY, boolean atEnd, int previousHeight) {
        ConversationScroll current = scroll;
        if (atEnd) {
            current.followArrivals(smooth);
            return;
        }
        LinearLayout content = messages;
        current.getViewTreeObserver().addOnPreDrawListener(new ViewTreeObserver.OnPreDrawListener() {
            @Override public boolean onPreDraw() {
                current.getViewTreeObserver().removeOnPreDrawListener(this);
                if (current != scroll || active == null || current.following) return true;
                int bottom = Math.max(0, content.getHeight() + current.getPaddingTop()
                        + current.getPaddingBottom() - current.getHeight());
                int offset = previousHeight > 0 ? content.getHeight() - previousHeight : 0;
                int next = Math.max(0, Math.min(previousY + offset, bottom));
                if (smooth && smoothScrollEnabled()) current.smoothScrollTo(0, next);
                else current.scrollTo(0, next);
                return true;
            }
        });
    }

    private void renderMessages(boolean jumpToEnd) {
        renderMessages(jumpToEnd, false);
    }

    private void renderMessages(boolean jumpToEnd, boolean prepend) {
        boolean atEnd = jumpToEnd || scroll.following;
        int previousY = scroll.getScrollY();
        int previousHeight = prepend ? messages.getHeight() : 0;
        messages.removeAllViews();
        visibleImages.clear();
        missingImages.clear();
        visibleMessageTimes.clear();
        renderedDate = null;
        Map<String, ChatMessage> history = histories.get(key(active.code()));
        if (history != null && !history.isEmpty()) {
            List<ChatMessage> rows = new ArrayList<>(history.values());
            rows.sort(MESSAGE_ORDER);
            int first = Math.max(0, rows.size() - visibleHistoryLimit);
            String cursor = historyCursor.get(key(active.code()));
            if (first > 0 || cursor != null) {
                Contact peer = active;
                addSpaced(messages, button("加载更早的消息", false, () -> {
                    scroll.pauseFollowing();
                    if (first > 0) {
                        visibleHistoryLimit = Math.min(rows.size(), visibleHistoryLimit + HISTORY_PAGE);
                        renderMessages(false, true);
                    } else {
                        requestHistory(peer, cursor);
                    }
                }), 4);
            }
            ChatMessage revealed = history.get(revealedSearchMessage);
            if (revealed != null && first > 0 && MESSAGE_ORDER.compare(revealed, rows.get(first)) < 0) {
                appendMessage(revealed, false);
            }
            for (int i = first; i < rows.size(); i++) appendMessage(rows.get(i), false);
        }
        followConversation(false, previousY, atEnd, previousHeight);
    }

    private final class ConversationScroll extends ScrollView {
        private final ValueAnimator movement = new ValueAnimator();
        private ImageButton latestButton;
        private boolean following = true;
        private boolean followQueued;
        private boolean animateNext;
        private boolean fingerDown;
        private boolean userScrolled;
        private int touchStartY;

        ConversationScroll() {
            super(MainActivity.this);
            movement.setDuration(MOTION_FLIGHT + 200L);
            movement.setInterpolator(new DecelerateInterpolator(2.4f));
            movement.addUpdateListener(animator -> scrollTo(0, (Integer) animator.getAnimatedValue()));
        }

        @Override public boolean dispatchTouchEvent(MotionEvent event) {
            int action = event.getActionMasked();
            if (action == MotionEvent.ACTION_DOWN) {
                fingerDown = true;
                touchStartY = getScrollY();
                pauseFollowing();
            }
            boolean handled = super.dispatchTouchEvent(event);
            if (action == MotionEvent.ACTION_MOVE && getScrollY() != touchStartY) userScrolled = true;
            if (action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_CANCEL) {
                fingerDown = false;
                userScrolled &= action == MotionEvent.ACTION_UP;
                if (userScrolled && !canScrollVertically(1)) jumpToLatest();
            }
            return handled;
        }

        @Override protected void onLayout(boolean changed, int left, int top, int right, int bottom) {
            super.onLayout(changed, left, top, right, bottom);
            updateLatestButton();
        }

        @Override protected void onScrollChanged(int x, int y, int oldX, int oldY) {
            super.onScrollChanged(x, y, oldX, oldY);
            if (!fingerDown && userScrolled && y > oldY && !canScrollVertically(1)) jumpToLatest();
            updateLatestButton();
        }

        @Override protected void onDetachedFromWindow() {
            movement.cancel();
            super.onDetachedFromWindow();
        }

        void pauseFollowing() {
            following = false;
            userScrolled = false;
            movement.cancel();
            updateLatestButton();
        }

        void jumpToLatest() {
            following = true;
            userScrolled = false;
            updateLatestButton();
            followArrivals(true);
        }

        private void updateLatestButton() {
            if (latestButton != null) {
                latestButton.setVisibility(!following && canScrollVertically(1) ? View.VISIBLE : View.GONE);
            }
        }

        void followArrivals(boolean smooth) {
            if (!following) return;
            if (smooth && !smoothScrollEnabled()) smooth = false;
            animateNext = smooth;
            if (followQueued) return;
            followQueued = true;
            getViewTreeObserver().addOnPreDrawListener(new ViewTreeObserver.OnPreDrawListener() {
                @Override public boolean onPreDraw() {
                    getViewTreeObserver().removeOnPreDrawListener(this);
                    followQueued = false;
                    if (scroll != ConversationScroll.this || active == null || !following) return true;
                    int bottom = Math.max(0, getChildAt(0).getHeight() + getPaddingTop()
                            + getPaddingBottom() - getHeight());
                    movement.cancel();
                    if (animateNext && getScrollY() != bottom) {
                        movement.setIntValues(getScrollY(), bottom);
                        movement.start();
                    } else {
                        scrollTo(0, bottom);
                    }
                    return true;
                }
            });
            invalidate();
        }
    }

    private void appendRecalledNotice(ChatMessage row, boolean self) {
        TextView notice = label(recalledNotice(row, self), 12, MUTED);
        notice.setGravity(Gravity.CENTER);
        LinearLayout line = new LinearLayout(this);
        line.setTag(messageKey(row));
        line.setGravity(Gravity.CENTER);
        LinearLayout.LayoutParams position = new LinearLayout.LayoutParams(-1, -2);
        position.topMargin = dp(9);
        messages.addView(line, position);
        line.addView(notice, new LinearLayout.LayoutParams(-2, -2));
    }

    private String recalledNotice(ChatMessage row, boolean self) {
        if (self || active == null || !active.group()) return RECALLED_TEXT;
        return row.authorName() + " 撤回了一条消息";
    }

    private void appendMessage(ChatMessage row, boolean animate) {
        if (row.time() != null) {
            LocalDate date = row.time().atZone(ZoneId.systemDefault()).toLocalDate();
            if (!date.equals(renderedDate)) {
                renderedDate = date;
                TextView separator = label(date.equals(LocalDate.now()) ? "今天" : date.format(DATE), 12, MUTED);
                separator.setGravity(Gravity.CENTER);
                addSpaced(messages, separator, 15);
            }
        }
        boolean self = ownCode.equalsIgnoreCase(row.author());
        if (row.recalled()) {
            appendRecalledNotice(row, self);
            return;
        }
        // With "remove animations" on in system settings (animator scale 0) the bubble just appears.
        boolean play = animate && ValueAnimator.areAnimatorsEnabled();
        LinearLayout line = play ? new MessageArrival(this, self) : new LinearLayout(this);
        line.setTag(messageKey(row));
        line.setGravity(self ? Gravity.END : Gravity.START);
        line.setClipChildren(false);
        line.setClipToPadding(false);
        line.setPadding(dp(2), 0, dp(2), 0);
        LinearLayout.LayoutParams linePosition = new LinearLayout.LayoutParams(-1, -2);
        linePosition.topMargin = dp(9);
        messages.addView(line, linePosition);

        LinearLayout cluster = column();
        cluster.setGravity(self ? Gravity.END : Gravity.START);
        line.addView(cluster, new LinearLayout.LayoutParams(-2, -2));
        if (active.group() && !self) addSpaced(cluster, label(row.authorName(), 12, MUTED), 0);
        int availableWidth = messages.getWidth();
        if (availableWidth == 0) availableWidth = getResources().getDisplayMetrics().widthPixels - dp(36);
        int bubbleWidth = Math.min(dp(420), Math.round(availableWidth * 0.82f));

        if (row.imageSize() > 0) {
            int imageWidth = Math.min(dp(184), bubbleWidth);
            cluster.addView(imageTile(active, row), new LinearLayout.LayoutParams(imageWidth, imageWidth * 3 / 4));
        } else if (row.attachment() != null) {
            ChatConnection.Attachment file = row.attachment();
            Contact conversation = active;
            Button save = button(file.name() + "\n保存 · " + android.text.format.Formatter.formatFileSize(this, file.size()),
                    false, () -> downloadFile(conversation, file));
            save.setMaxWidth(bubbleWidth);
            save.setMaxLines(3);
            save.setEllipsize(TextUtils.TruncateAt.END);
            save.setGravity(Gravity.START | Gravity.CENTER_VERTICAL);
            cluster.addView(save, new LinearLayout.LayoutParams(-2, -2));
        } else {
            TextView bubble = label("", 16, self ? BUBBLE_SELF_INK : INK);
            String body = messageText(row);
            int quoteEnd = body.startsWith("> ") ? body.indexOf('\n') : -1;
            if (quoteEnd < 0) {
                bubble.setText(body);
            } else {
                SpannableStringBuilder formatted = new SpannableStringBuilder(body);
                formatted.setSpan(new StyleSpan(Typeface.ITALIC), 0, quoteEnd, 0);
                bubble.setText(formatted);
            }
            bubble.setHorizontallyScrolling(false);
            bubble.setBreakStrategy(Layout.BREAK_STRATEGY_SIMPLE);
            bubble.setHyphenationFrequency(Layout.HYPHENATION_FREQUENCY_NONE);
            bubble.setMaxWidth(bubbleWidth);
            bubble.setLineSpacing(dp(3), 1f);
            bubble.setPadding(dp(14), dp(10), dp(14), dp(10));
            GradientDrawable shape = self ? surface(BUBBLE_SELF, 18) : card(WHITE, 18);
            float outer = dp(18);
            float start = self ? outer : dp(5);
            float end = self ? dp(5) : outer;
            shape.setCornerRadii(new float[]{outer, outer, outer, outer, end, end, start, start});
            bubble.setBackground(shape);
            if (!row.recalled()) {
                Contact peer = active;
                bubble.setOnLongClickListener(anchor -> {
                    showMessageActions(anchor, peer, row, self);
                    return true;
                });
            }
            cluster.addView(bubble, new LinearLayout.LayoutParams(-2, -2));
        }
        String timestamp = messageTime(row, self);
        if (!timestamp.isEmpty()) {
            TextView time = label(timestamp, 11, MUTED);
            setMessageStatus(time, row, self);
            LinearLayout.LayoutParams timePosition = new LinearLayout.LayoutParams(-2, -2);
            timePosition.topMargin = dp(3);
            timePosition.setMarginStart(dp(2));
            timePosition.setMarginEnd(dp(2));
            cluster.addView(time, timePosition);
            if (self) visibleMessageTimes.put(messageKey(row), time);
        }
        if (line instanceof MessageArrival arrival) arrival.play(cluster);
    }

    private String messageTime(ChatMessage row, boolean includeDelivery) {
        String clock = row.time() == null ? "" : row.time().atZone(ZoneId.systemDefault()).format(CLOCK);
        if (row.recalled()) return clock;
        if (row.revision() > 0) clock += (clock.isEmpty() ? "" : " · ") + "已编辑";
        if (includeDelivery && "delivered".equals(row.delivery())) clock += (clock.isEmpty() ? "" : " · ") + "已送达";
        if (includeDelivery && "sending".equals(row.delivery())) clock += " · 发送中";
        if (includeDelivery && "failed".equals(row.delivery())) clock += " · 未发送，点此重试";
        return clock;
    }

    private void setMessageStatus(TextView time, ChatMessage row, boolean self) {
        boolean retry = self && "failed".equals(row.delivery());
        time.setText(messageTime(row, self));
        time.setTextColor(retry ? DANGER : MUTED);
        time.setOnClickListener(retry ? view -> sendPendingText(row.id()) : null);
        time.setClickable(retry);
    }

    private static String messageText(ChatMessage row) {
        if (!"BOT001".equalsIgnoreCase(row.author())) return row.text();
        String plain = BOT_BOLD.matcher(row.text()).replaceAll("$1");
        plain = BOT_BULLET.matcher(plain).replaceAll("• ");
        return BOT_EMPTY_LINES.matcher(plain).replaceAll("\n\n").trim();
    }

    private PopupWindow chatPopup(View content, int width) {
        PopupWindow popup = new PopupWindow(content, dp(width), -2, true);
        popup.setBackgroundDrawable(card(WHITE, 16));
        popup.setElevation(dp(9));
        popup.setOutsideTouchable(true);
        return popup;
    }

    private void showChatPopup(PopupWindow popup, View anchor, int gravity) {
        View content = popup.getContentView();
        content.measure(View.MeasureSpec.makeMeasureSpec(popup.getWidth(), View.MeasureSpec.EXACTLY),
                View.MeasureSpec.makeMeasureSpec(0, View.MeasureSpec.UNSPECIFIED));
        Rect frame = new Rect();
        anchor.getWindowVisibleDisplayFrame(frame);
        int[] location = new int[2];
        anchor.getLocationOnScreen(location);
        int below = frame.bottom - location[1] - anchor.getHeight();
        int height = content.getMeasuredHeight() + dp(4);
        int offset = below < height ? -anchor.getHeight() - height : dp(4);
        popup.showAsDropDown(anchor, 0, offset, gravity);
    }

    private void showMessageActions(View anchor, Contact peer, ChatMessage row, boolean self) {
        LinearLayout actions = column();
        actions.setPadding(dp(5), dp(5), dp(5), dp(5));
        PopupWindow popup = chatPopup(actions, 136);
        actions.addView(button("引用回复", false, () -> {
            selectedQuote = row;
            quotePreview.setText(quoteLine(peer, row));
            quoteBar.setVisibility(View.VISIBLE);
            popup.dismiss();
            EditText input = draftInput;
            input.post(() -> {
                if (input != draftInput || !isActive(peer.code())) return;
                input.requestFocus();
                getSystemService(InputMethodManager.class).showSoftInput(input, InputMethodManager.SHOW_IMPLICIT);
            });
        }), new LinearLayout.LayoutParams(-1, -2));
        actions.addView(button("复制", false, () -> {
            ClipData clip = ClipData.newPlainText("消息", row.text());
            // Android 13+ shows sensitive clips as dots in the clipboard preview; older versions ignore the extra.
            PersistableBundle extras = new PersistableBundle();
            extras.putBoolean(ClipDescription.EXTRA_IS_SENSITIVE, true);
            clip.getDescription().setExtras(extras);
            getSystemService(ClipboardManager.class).setPrimaryClip(clip);
            // Android 13+ shows its own clipboard confirmation.
            if (Build.VERSION.SDK_INT < 33) toast("已复制");
            popup.dismiss();
        }), new LinearLayout.LayoutParams(-1, -2));
        if (self && !pendingTexts.containsKey(row.id())) {
            addSpaced(actions, button("撤回", false, () -> {
                popup.dismiss();
                recallMessage(row);
            }), 4);
        }
        if (self && !peer.group() && editingAvailable && !pendingTexts.containsKey(row.id())) {
            addSpaced(actions, button("编辑", false, () -> {
                popup.dismiss();
                editMessage(peer, row);
            }), 4);
        }
        showChatPopup(popup, anchor, self ? Gravity.END : Gravity.START);
    }

    private String quoteLine(Contact peer, ChatMessage row) {
        String author = ownCode.equalsIgnoreCase(row.author()) ? username : (peer.group() ? row.authorName() : peer.name());
        author = author.replaceAll("[:：\\r\\n]", " ").trim();
        if (author.length() > 40) author = author.substring(0, 40);
        String text = messageText(row);
        int quoteEnd = text.startsWith("> ") ? text.indexOf('\n') : -1;
        if (quoteEnd >= 0) text = text.substring(quoteEnd + 1);
        text = text.replaceAll("\\s+", " ").trim();
        if (text.length() > 120) text = text.substring(0, 120) + "…";
        return "> " + author + ": " + text;
    }

    private void editMessage(Contact peer, ChatMessage row) {
        LinearLayout body = column();
        body.setPadding(dp(20), dp(10), dp(20), 0);
        EditText editor = field("输入消息", InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_MULTI_LINE);
        editor.setText(row.text());
        editor.setSelection(editor.length());
        editor.setMaxLines(6);
        body.addView(editor);
        AlertDialog dialog = new AlertDialog.Builder(this).setTitle("编辑消息").setView(body)
                .setNegativeButton("取消", null).setPositiveButton("保存", null).create();
        dialog.setOnShowListener(ignored -> {
            dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(view -> {
                String text = editor.getText().toString();
                if (text.trim().isEmpty()) {
                    editor.setError("请输入消息");
                    return;
                }
                if (!text.equals(row.text())) {
                    if (connection == null) {
                        editor.setError("连接尚未恢复，请稍后重试");
                        return;
                    }
                    send("dm_edit", "target_user_code", peer.code(), "message_id", row.id(), "revision", row.revision(),
                            "content", text, "command_id", UUID.randomUUID().toString());
                }
                dialog.dismiss();
            });
            editor.requestFocus();
        });
        dialog.getWindow().setSoftInputMode(android.view.WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_VISIBLE);
        dialog.show();
    }

    private void recallMessage(ChatMessage row) {
        if (connection == null) {
            toast("连接尚未恢复，请稍后重试");
            return;
        }
        send("message_recall", "message_id", row.id(), "command_id", UUID.randomUUID().toString());
    }

    private enum ComposerTool { EMOJI, ATTACHMENT }

    private final class ComposerPanels extends FrameLayout {
        private final Contact contact;
        private final LinearLayout composer;
        private final EditText input;
        private final ImageButton attachmentButton;
        private final ImageButton emojiButton;
        private final ScrollView panel;
        private final LinearLayout contents;
        private ComposerTool selected;
        private ComposerTool displayed;
        private ValueAnimator motion;
        private float extent;

        ComposerPanels(Contact contact, LinearLayout composer, EditText input,
                       ImageButton attachmentButton, ImageButton emojiButton) {
            super(MainActivity.this);
            this.contact = contact;
            this.composer = composer;
            this.input = input;
            this.attachmentButton = attachmentButton;
            this.emojiButton = emojiButton;
            setVisibility(View.GONE);
            setClipChildren(false);
            panel = new ScrollView(MainActivity.this) {
                @Override protected void onMeasure(int width, int height) {
                    int available = Math.max(0, MeasureSpec.getSize(height) - composer.getMeasuredHeight() - dp(12));
                    super.onMeasure(width, MeasureSpec.makeMeasureSpec(available, MeasureSpec.AT_MOST));
                }
            };
            panel.setBackground(card(WHITE, 21));
            panel.setClipToOutline(true);
            panel.setElevation(dp(5));
            panel.setVerticalScrollBarEnabled(false);
            panel.setFocusable(false);
            panel.setClickable(true);
            contents = column();
            contents.setPadding(dp(8), dp(8), dp(8), dp(8));
            panel.addView(contents, new ScrollView.LayoutParams(-1, -2));
            addView(panel, new FrameLayout.LayoutParams(-1, -2, Gravity.BOTTOM));
        }

        void toggle(ComposerTool tool) {
            if (selected == tool) {
                hide();
                return;
            }
            selected = tool;
            if (displayed != tool || tool == ComposerTool.ATTACHMENT) {
                if (extent == 1f && isLaidOut()) {
                    ChangeBounds resize = new ChangeBounds();
                    resize.addTarget(panel);
                    resize.setDuration(MOTION_SURFACE);
                    resize.setInterpolator(ARRIVE);
                    TransitionManager.beginDelayedTransition(this, resize);
                }
                displayed = tool;
                contents.removeAllViews();
                if (tool == ComposerTool.EMOJI) addEmojiGrid();
                else addAttachmentOptions();
                panel.scrollTo(0, 0);
            }
            setVisibility(View.VISIBLE);
            animatePanel(1f);
        }

        boolean hide() {
            if (selected == null) return false;
            selected = null;
            animatePanel(0f);
            return true;
        }

        void dispose() {
            ValueAnimator previous = motion;
            motion = null;
            if (previous != null) previous.cancel();
            TransitionManager.endTransitions(this);
            setVisibility(View.GONE);
        }

        private void animatePanel(float target) {
            ValueAnimator previous = motion;
            motion = null;
            if (previous != null) previous.cancel();
            attachmentButton.setBackground(selected == ComposerTool.ATTACHMENT
                    ? ripple(surface(TINT, 14), false) : controlBackground(false));
            emojiButton.setBackground(selected == ComposerTool.EMOJI
                    ? ripple(surface(TINT, 14), false) : controlBackground(false));
            if (extent == target) {
                if (target == 0f) setVisibility(View.GONE);
                return;
            }
            ValueAnimator next = ValueAnimator.ofFloat(extent, target);
            motion = next;
            next.setDuration(Math.max(70, Math.round((target == 1f ? 240 : 180) * Math.abs(target - extent))));
            next.setInterpolator(ARRIVE);
            next.addUpdateListener(animation -> {
                extent = (float) animation.getAnimatedValue();
                positionPanel();
            });
            next.addListener(new AnimatorListenerAdapter() {
                @Override public void onAnimationEnd(Animator animation) {
                    if (motion != animation) return;
                    motion = null;
                    if (target == 0f) setVisibility(View.GONE);
                }
            });
            positionPanel();
            next.start();
        }

        @Override protected void onLayout(boolean changed, int left, int top, int right, int bottom) {
            super.onLayout(changed, left, top, right, bottom);
            positionPanel();
        }

        private void positionPanel() {
            View source = displayed == ComposerTool.EMOJI ? emojiButton : attachmentButton;
            panel.setPivotX(source.getLeft() + source.getWidth() * .5f);
            panel.setPivotY(panel.getHeight());
            panel.setTranslationY(composer.getTop() - getHeight() - dp(6) + dp(8) * (1 - extent));
            panel.setScaleX(.975f + .025f * extent);
            panel.setScaleY(.94f + .06f * extent);
            panel.setAlpha(extent);
        }

        @Override public boolean dispatchTouchEvent(MotionEvent event) {
            if (event.getActionMasked() == MotionEvent.ACTION_DOWN) {
                if (selected == null || event.getY() >= composer.getTop()) return false;
                if (event.getY() < panel.getY() || event.getY() > panel.getY() + panel.getHeight()) {
                    hide();
                    return true;
                }
            }
            return super.dispatchTouchEvent(event);
        }

        private void addEmojiGrid() {
            int columns = Math.min(6, Math.max(1, (chatBody.getWidth() - dp(16)) / dp(48)));
            for (int start = 0; start < EMOJI.length; start += columns) {
                LinearLayout line = new LinearLayout(MainActivity.this);
                line.setWeightSum(columns);
                for (int index = start; index < Math.min(start + columns, EMOJI.length); index++) {
                    String symbol = EMOJI[index];
                    TextView item = label(symbol, 23, INK);
                    item.setTypeface(Typeface.DEFAULT);
                    item.setGravity(Gravity.CENTER);
                    item.setBackground(ripple(surface(WHITE, 13), false));
                    item.setOnClickListener(view -> {
                        if (selected != ComposerTool.EMOJI) return;
                        int first = input.getSelectionStart();
                        int last = input.getSelectionEnd();
                        if (first < 0 || last < 0) first = last = input.length();
                        int startSelection = Math.min(first, last);
                        input.getText().replace(startSelection, Math.max(first, last), symbol);
                        input.setSelection(startSelection + symbol.length());
                    });
                    line.addView(item, new LinearLayout.LayoutParams(0, dp(48), 1));
                }
                contents.addView(line, new LinearLayout.LayoutParams(-1, -2));
            }
        }

        private void addAttachmentOptions() {
            LinearLayout row = new LinearLayout(MainActivity.this);
            if (imagesAvailable) addAttachmentOption(row, "图片", R.drawable.ic_photo, true);
            if (filesAvailable) addAttachmentOption(row, "文件", R.drawable.ic_document, false);
            contents.addView(row, new LinearLayout.LayoutParams(-1, -2));
        }

        private void addAttachmentOption(LinearLayout row, String name, int icon, boolean image) {
            LinearLayout option = column();
            option.setGravity(Gravity.CENTER);
            option.setBackground(ripple(surface(TINT, 13), false));
            option.setMinimumHeight(dp(74));
            option.setContentDescription(name);
            option.setFocusable(true);
            option.setOnClickListener(view -> {
                if (selected == ComposerTool.ATTACHMENT) launchAttachmentPicker(contact, image);
            });
            ImageView graphic = new ImageView(MainActivity.this);
            graphic.setImageResource(icon);
            graphic.setImageTintList(ColorStateList.valueOf(ACCENT));
            graphic.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            option.addView(graphic, new LinearLayout.LayoutParams(dp(24), dp(24)));
            TextView title = label(name, 14, ACCENT);
            title.setTypeface(mediumFont);
            title.setGravity(Gravity.CENTER);
            title.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
            addSpaced(option, title, 5);
            LinearLayout.LayoutParams position = new LinearLayout.LayoutParams(0, -2, 1);
            if (row.getChildCount() > 0) position.setMarginStart(dp(8));
            row.addView(option, position);
        }
    }

    private void launchAttachmentPicker(Contact contact, boolean image) {
        if (!image && transferringFile) {
            toast("请等待当前文件传输完成");
            return;
        }
        composerPanels.hide();
        if (image) {
            pendingImagePeer = contact.code();
            pendingImageGroup = contact.group();
        } else {
            pendingFilePeer = contact.code();
            pendingFileGroup = contact.group();
        }
        Intent picker = new Intent(Intent.ACTION_OPEN_DOCUMENT).setType(image ? "image/*" : "*/*")
                .addCategory(Intent.CATEGORY_OPENABLE);
        startActivityForResult(picker, image ? IMAGE_PICK : FILE_PICK);
    }

    @Override protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        Uri selected = result == RESULT_OK && data != null ? data.getData() : null;
        if (request == SAVE_DOCUMENT) {
            SavedDocument document = pendingSave;
            pendingSave = null;
            if (document != null) {
                if (selected != null) writeDocument(document, selected);
                else if (document.temporary()) document.source().delete();
            }
            return;
        }
        if (request == FILE_PICK) {
            if (selected == null || pendingFilePeer == null) return;
            if (connection == null) pendingFileUri = selected;
            else sendFile(selected);
            return;
        }
        if (request != IMAGE_PICK || selected == null || pendingImagePeer == null) return;
        if (connection == null) {
            pendingImageUri = selected;
            return;
        }
        sendImage(selected);
    }

    /**
     * Transfers run in the background behind a small chip above the composer instead of a modal
     * dialog, so the conversation stays usable while a file is uploading or downloading.
     */
    private void beginFileTransfer(String title, AtomicBoolean cancel) {
        hideTransferChip();
        transferringFile = true;
        transferTitle = title;
        if (screen == null) return;
        LinearLayout chip = new LinearLayout(this);
        chip.setOrientation(LinearLayout.VERTICAL);
        chip.setPadding(dp(14), dp(10), dp(14), dp(10));
        chip.setBackground(card(PAPER, 14));
        chip.setElevation(dp(6));
        LinearLayout heading = new LinearLayout(this);
        heading.setGravity(Gravity.CENTER_VERTICAL);
        transferChipText = label(title + " · 0%", 13, INK);
        heading.addView(transferChipText, new LinearLayout.LayoutParams(0, -2, 1));
        if (cancel != null) {
            // The transfer thread notices the flag between chunks, drops its temporary file and ends the chip.
            Button stop = button("取消", false, () -> {});
            stop.setOnClickListener(view -> {
                cancel.set(true);
                stop.setEnabled(false);
                stop.setText("正在取消…");
            });
            heading.addView(stop, new LinearLayout.LayoutParams(-2, -2));
        }
        chip.addView(heading, new LinearLayout.LayoutParams(-1, -2));
        transferBar = new ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal);
        transferBar.setMax(100);
        transferBar.setProgressTintList(ColorStateList.valueOf(ACCENT));
        LinearLayout.LayoutParams bar = new LinearLayout.LayoutParams(-1, dp(4));
        bar.topMargin = dp(8);
        chip.addView(transferBar, bar);
        FrameLayout.LayoutParams params = new FrameLayout.LayoutParams(-1, -2);
        params.gravity = Gravity.BOTTOM;
        params.setMargins(dp(16), 0, dp(16), dp(86));
        screen.addView(chip, params);
        transferChip = chip;
    }

    private void updateTransfer(long bytes, long size) {
        int percentage = size <= 0 ? 100 : (int) Math.min(100, bytes * 100 / size);
        main.post(() -> {
            if (isDestroyed() || transferBar == null) return;
            transferBar.setProgress(percentage);
            if (transferChipText != null) transferChipText.setText(transferTitle + " · " + percentage + "%");
        });
    }

    private void endFileTransfer() {
        transferringFile = false;
        hideTransferChip();
    }

    private void hideTransferChip() {
        if (transferChip != null && transferChip.getParent() == screen) screen.removeView(transferChip);
        transferChip = null;
        transferBar = null;
        transferChipText = null;
    }

    private void sendFile(Uri selected) {
        if (transferringFile) {
            toast("请等待当前文件传输完成");
            return;
        }
        boolean group = pendingFileGroup;
        if (!filesAvailable || (group && !groupAttachmentsAvailable)) {
            toast("服务器暂未开放普通文件传输");
            return;
        }
        String peer = pendingFilePeer;
        ChatConnection session = connection;
        AtomicBoolean cancel = new AtomicBoolean();
        beginFileTransfer("正在发送文件", cancel);
        fileTransfers.execute(() -> {
            File staging = null;
            String detail = null;
            try {
                String name;
                try (Cursor cursor = getContentResolver().query(selected, new String[]{OpenableColumns.DISPLAY_NAME}, null, null, null)) {
                    if (cursor == null || !cursor.moveToFirst()) throw new IOException("无法读取所选文件的名称");
                    name = cursor.getString(0);
                }
                if (!ChatConnection.Attachment.validName(name)) throw new IOException("文件名不符合发送要求");
                staging = File.createTempFile("upload-", ".part", getCacheDir());
                try (InputStream input = getContentResolver().openInputStream(selected);
                     FileOutputStream output = new FileOutputStream(staging)) {
                    if (input == null) throw new IOException("无法打开所选文件");
                    byte[] buffer = new byte[32 * 1024];
                    long total = 0;
                    for (int length; (length = input.read(buffer)) != -1; ) {
                        if (cancel.get()) throw new ChatConnection.Cancelled(false);
                        total += length;
                        if (total > ChatConnection.MAX_FILE_BYTES) throw new IOException("文件超过 32 MiB");
                        output.write(buffer, 0, length);
                    }
                }
                long size = staging.length();
                session.uploadAttachment(staging, name, peer, group, count -> updateTransfer(count, size), cancel::get);
            } catch (ChatConnection.Cancelled stopped) {
                detail = stopped.serverUploadPending ? "已取消发送，服务器上未完成的上传会在 24 小时内自动清除" : "已取消发送";
            } catch (IOException | JSONException | SecurityException error) {
                detail = "文件发送失败 · " + errorText(error);
            } finally {
                if (staging != null) staging.delete();
            }
            String result = detail;
            main.post(() -> {
                if (isDestroyed()) return;
                endFileTransfer();
                if (result != null) toast(result);
            });
        });
    }

    private void downloadFile(Contact conversation, ChatConnection.Attachment file) {
        ChatConnection session = connection;
        if (session == null || transferringFile) {
            toast(session == null ? "连接尚未恢复，请稍后重试" : "请等待当前文件传输完成");
            return;
        }
        Group membership = groupDirectory.get(key(conversation.code()));
        AtomicBoolean cancel = new AtomicBoolean();
        beginFileTransfer("正在下载文件", cancel);
        fileTransfers.execute(() -> {
            File staging = null;
            try {
                staging = File.createTempFile("download-", ".part", getCacheDir());
                session.downloadAttachment(file, staging, count -> updateTransfer(count, file.size()), cancel::get);
                SavedDocument document = new SavedDocument(staging, file.name(), "application/octet-stream", true);
                main.post(() -> {
                    endFileTransfer();
                    Group current = groupDirectory.get(key(conversation.code()));
                    if (conversation.group() && (membership == null || current == null
                            || membership.joinedAfter() != current.joinedAfter())) {
                        document.source().delete();
                        if (!isDestroyed()) toast("该群聊的成员资格已变更");
                        return;
                    }
                    if (isDestroyed() || ownCode == null || !foreground) {
                        document.source().delete();
                        return;
                    }
                    chooseSaveLocation(document);
                });
            } catch (IOException | JSONException error) {
                if (staging != null) staging.delete();
                main.post(() -> {
                    if (isDestroyed()) return;
                    endFileTransfer();
                    toast(error instanceof ChatConnection.Cancelled ? "已取消下载" : "文件下载失败 · " + errorText(error));
                });
            }
        });
    }

    private void chooseSaveLocation(SavedDocument document) {
        pendingSave = document;
        startActivityForResult(new Intent(Intent.ACTION_CREATE_DOCUMENT).setType(document.mime())
                .addCategory(Intent.CATEGORY_OPENABLE).putExtra(Intent.EXTRA_TITLE, document.name()), SAVE_DOCUMENT);
    }

    private void writeDocument(SavedDocument document, Uri destination) {
        fileTransfers.execute(() -> {
            try (OutputStream output = getContentResolver().openOutputStream(destination, "w")) {
                if (output == null) throw new IOException("无法打开保存位置");
                Files.copy(document.source().toPath(), output);
                main.post(() -> toast("已保存 " + document.name()));
            } catch (IOException | SecurityException error) {
                main.post(() -> toast("保存失败 · " + errorText(error)));
            } finally {
                if (document.temporary()) document.source().delete();
            }
        });
    }

    private void sendImage(Uri uri) {
        String peer = pendingImagePeer;
        boolean group = pendingImageGroup;
        if (!imagesAvailable || (group && !groupAttachmentsAvailable)) {
            toast("服务器暂未开放图片传输");
            return;
        }
        ChatConnection session = connection;
        if (transferringFile) {
            toast("请等待当前文件传输完成");
            return;
        }
        // No cancel button here: image chunks are not acknowledged, so there is no clean point to stop at.
        beginFileTransfer("正在发送图片", null);
        writers.execute(() -> {
            try {
                Bitmap picture = ImageDecoder.decodeBitmap(ImageDecoder.createSource(getContentResolver(), uri), (decoder, info, source) -> {
                    int width = info.getSize().getWidth();
                    int height = info.getSize().getHeight();
                    int longest = Math.max(width, height);
                    if (longest > 2048) decoder.setTargetSize(Math.max(1, width * 2048 / longest), Math.max(1, height * 2048 / longest));
                    decoder.setAllocator(ImageDecoder.ALLOCATOR_SOFTWARE);
                });
                ByteArrayOutputStream output = new ByteArrayOutputStream();
                if (!picture.compress(Bitmap.CompressFormat.JPEG, 88, output) || output.size() > MAX_IMAGE) {
                    throw new IOException("图片压缩后仍超过 4 MiB");
                }
                byte[] bytes = output.toByteArray();
                String id = UUID.randomUUID().toString();
                for (int index = 0, offset = 0; offset < bytes.length; index++) {
                    int length = TransportCodec.chunkLength(bytes.length, index);
                    session.send(packet("dm_image_chunk", "message_id", id, group ? "group_id" : "target_user_code", peer,
                            "image_size", bytes.length, "chunk_index", index,
                            "image_data", Base64.encodeToString(bytes, offset, length, Base64.NO_WRAP)));
                    offset += length;
                    updateTransfer(offset, bytes.length);
                }
            } catch (IOException | JSONException error) {
                main.post(() -> toast("图片发送失败 · " + errorText(error)));
            } finally {
                main.post(() -> {
                    if (!isDestroyed()) endFileTransfer();
                });
            }
        });
    }

    private void fetchImage(Contact peer, ChatMessage row) {
        download = new ImageDownload(peer, row, UUID.randomUUID().toString(), new ByteArrayOutputStream(row.imageSize()));
        requestImageChunk();
    }

    private FrameLayout imageTile(Contact peer, ChatMessage row) {
        File file = cachedImage(peer, row);
        FrameLayout box = new FrameLayout(this);
        box.setBackground(surface(TINT, 17));
        box.setClipToOutline(true);
        ImageView thumbnail = new ImageView(this);
        thumbnail.setContentDescription("打开大图");
        thumbnail.setScaleType(ImageView.ScaleType.CENTER_CROP);
        thumbnail.setForeground(new RippleDrawable(ColorStateList.valueOf(RIPPLE_ACCENT), null, surface(WHITE, 17)));
        thumbnail.setOnClickListener(view -> showImage(file));
        thumbnail.setVisibility(View.INVISIBLE);
        box.addView(thumbnail, new FrameLayout.LayoutParams(-1, -1));
        TextView status = label("正在加载图片…", 14, MUTED);
        status.setGravity(Gravity.CENTER);
        box.addView(status, new FrameLayout.LayoutParams(-1, -1));
        visibleImages.put(file, new ImageTile(peer, row, thumbnail, status));

        Bitmap bitmap = thumbnails.get(file);
        if (bitmap != null) {
            showThumbnail(file, bitmap);
        } else if (queuedThumbnails.add(file)) {
            imageLoads.execute(() -> {
                boolean exists = file.isFile();
                Bitmap decoded = exists ? decodeThumbnail(file) : null;
                main.post(() -> {
                    queuedThumbnails.remove(file);
                    if (isDestroyed()) return;
                    if (exists) {
                        showThumbnail(file, decoded);
                    } else if (visibleImages.containsKey(file)) {
                        missingImages.add(file);
                        loadNextImage();
                    }
                });
            });
        }
        return box;
    }

    private static Bitmap decodeThumbnail(File file) {
        BitmapFactory.Options options = new BitmapFactory.Options();
        options.inSampleSize = 4;
        return BitmapFactory.decodeFile(file.getPath(), options);
    }

    private void showThumbnail(File file, Bitmap bitmap) {
        ImageTile tile = visibleImages.get(file);
        missingImages.remove(file);
        if (bitmap == null) {
            if (tile != null) tile.status().setText("图片加载失败");
            return;
        }
        thumbnails.put(file, bitmap);
        if (tile != null) {
            tile.thumbnail().setImageBitmap(bitmap);
            tile.thumbnail().setVisibility(View.VISIBLE);
            tile.status().setVisibility(View.GONE);
        }
    }

    private void loadNextImage() {
        if (connection == null || download != null || missingImages.isEmpty()) return;
        File next = missingImages.iterator().next();
        ImageTile tile = visibleImages.get(next);
        fetchImage(tile.peer(), tile.message());
    }

    private void requestImageChunk() {
        Contact peer = download.peer();
        send("dm_image_get", "message_id", download.message().id(), "user_code", download.message().author(),
                peer.group() ? "group_id" : "target_user_code", peer.code(),
                "chunk_index", download.bytes().size() / ChatConnection.CHUNK_BYTES,
                "command_id", download.command());
    }

    private void receiveImage(JSONObject packet) throws JSONException, IOException {
        if (download == null || !download.command().equals(packet.getString("command_id"))) return;
        int offset = download.bytes().size();
        int total = download.message().imageSize();
        byte[] data;
        try {
            data = Base64.decode(packet.getString("image_data"), Base64.DEFAULT);
        } catch (IllegalArgumentException error) {
            download = null;
            throw new IOException("图片分片编码无效", error);
        }
        // The wire encoder omits chunk_index for the first chunk (index 0).
        long chunkIndex = packet.has("chunk_index") ? packet.getLong("chunk_index") : 0;
        int expectedIndex = offset / ChatConnection.CHUNK_BYTES;
        if (chunkIndex != expectedIndex || total != packet.getInt("image_size")
                || (download.peer().group() && (!download.message().id().equals(packet.getString("message_id"))
                    || !download.message().author().equalsIgnoreCase(packet.getString("user_code"))
                    || !download.peer().code().equals(packet.getString("group_id"))))
                || data.length != TransportCodec.chunkLength(total, expectedIndex)) {
            download = null;
            throw new IOException("图片分片序号或大小与预期不符");
        }
        download.bytes().write(data);
        if (download.bytes().size() < total) {
            requestImageChunk();
            return;
        }
        ImageDownload finished = download;
        File file = cachedImage(finished.peer(), finished.message());
        imageLoads.execute(() -> {
            Bitmap decoded = null;
            Path temporary = null;
            try {
                temporary = Files.createTempFile(file.getParentFile().toPath(), "image-", ".part");
                try (OutputStream output = Files.newOutputStream(temporary)) {
                    finished.bytes().writeTo(output);
                }
                Files.move(temporary, file.toPath(), StandardCopyOption.ATOMIC_MOVE);
                decoded = decodeThumbnail(file);
            } catch (IOException error) {
                String detail = errorText(error);
                main.post(() -> toast("无法保存聊天图片 · " + detail));
            } finally {
                if (temporary != null) temporary.toFile().delete();
            }
            Bitmap thumbnail = decoded;
            main.post(() -> {
                if (isDestroyed()) return;
                showThumbnail(file, thumbnail);
                if (download == finished) download = null;
                loadNextImage();
            });
        });
    }

    private File cachedImage(Contact peer, ChatMessage row) {
        String identity = key(ownCode) + ":" + key(peer.code()) + ":" + messageKey(row);
        String name = Base64.encodeToString(identity.getBytes(java.nio.charset.StandardCharsets.UTF_8), Base64.NO_WRAP | Base64.URL_SAFE);
        return new File(getCacheDir(), name + ".image");
    }

    private void showImage(File file) {
        int screen = Math.max(getResources().getDisplayMetrics().widthPixels, getResources().getDisplayMetrics().heightPixels);
        imageLoads.execute(() -> {
            BitmapFactory.Options options = new BitmapFactory.Options();
            options.inJustDecodeBounds = true;
            BitmapFactory.decodeFile(file.getPath(), options);
            Bitmap decoded = null;
            if (options.outWidth > 0 && options.outHeight > 0) {
                // A 4096 px image would be a 64 MB bitmap; decode it no larger than the screen.
                int longest = Math.max(options.outWidth, options.outHeight);
                options.inSampleSize = 1;
                while (longest / options.inSampleSize > screen) options.inSampleSize *= 2;
                options.inJustDecodeBounds = false;
                try {
                    decoded = BitmapFactory.decodeFile(file.getPath(), options);
                } catch (OutOfMemoryError error) {
                    decoded = null; // reported below as 无法打开这张图片
                }
            }
            Bitmap bitmap = decoded;
            main.post(() -> {
                if (isDestroyed()) return;
                if (bitmap == null) toast("无法打开这张图片");
                else showImage(file, bitmap, options.outMimeType);
            });
        });
    }

    private void showImage(File file, Bitmap bitmap, String mime) {
        Dialog dialog = new Dialog(this, android.R.style.Theme_Material_NoActionBar);
        LinearLayout fullScreen = column();
        fullScreen.setBackgroundColor(0xff161616);
        fullScreen.setPadding(dp(16), dp(10), dp(16), dp(12));
        LinearLayout header = new LinearLayout(this);
        header.setGravity(Gravity.END | Gravity.CENTER_VERTICAL);
        fullScreen.addView(header, new LinearLayout.LayoutParams(-1, dp(52)));
        ImageView viewer = new ImageViewport(this, bitmap);
        viewer.setContentDescription("聊天图片");
        fullScreen.addView(viewer, new LinearLayout.LayoutParams(-1, 0, 1));
        String extension = "image/png".equals(mime) ? ".png" : ".jpg";
        header.addView(button("保存", false,
                () -> chooseSaveLocation(new SavedDocument(file, "LetsChat" + extension, mime, false))));
        header.addView(button("分享", false, () -> shareImage(file, mime, extension)));
        Button close = button("关闭", false, () -> {
            viewer.animate().alpha(0f).scaleX(0.97f).scaleY(0.97f)
                    .setDuration(MOTION_SURFACE).withEndAction(dialog::dismiss).start();
        });
        header.addView(close);
        fullScreen.setOnApplyWindowInsetsListener((view, insets) -> {
            if (Build.VERSION.SDK_INT >= 30) {
                Insets bars = insets.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
                view.setPadding(dp(16) + bars.left, dp(8) + bars.top, dp(16) + bars.right, dp(10) + bars.bottom);
            }
            return insets;
        });
        dialog.setContentView(fullScreen);
        applyPrivacy(dialog.getWindow());
        dialog.show();
        dialog.getWindow().setLayout(-1, -1);
        dialog.getWindow().setStatusBarColor(0xff161616);
        dialog.getWindow().setNavigationBarColor(0xff161616);
        viewer.setScaleX(0.92f);
        viewer.setScaleY(0.92f);
        viewer.setAlpha(0.25f);
        viewer.animate().alpha(1f).scaleX(1f).scaleY(1f).setDuration(MOTION_ENTER).setInterpolator(ARRIVE).start();
    }

    private void shareImage(File source, String mime, String extension) {
        fileTransfers.execute(() -> {
            try {
                File directory = new File(getCacheDir(), "shared-images");
                Files.createDirectories(directory.toPath());
                File copy = new File(directory, source.getName() + extension);
                Files.copy(source.toPath(), copy.toPath(), java.nio.file.StandardCopyOption.REPLACE_EXISTING);
                Uri uri = FileProvider.getUriForFile(this, getPackageName() + ".files", copy);
                main.post(() -> {
                    if (isDestroyed() || !foreground) return;
                    Intent share = new Intent(Intent.ACTION_SEND).setType(mime).putExtra(Intent.EXTRA_STREAM, uri)
                            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
                    startActivity(Intent.createChooser(share, null));
                });
            } catch (IOException | IllegalArgumentException error) {
                main.post(() -> toast("无法分享图片 · " + errorText(error)));
            }
        });
    }

    private static final class ImageViewport extends ImageView {
        private final Matrix transform = new Matrix();
        private final Bitmap image;
        private final ScaleGestureDetector detector;
        private float fit;
        private float scale;
        private float left;
        private float top;
        private float touchX;
        private float touchY;
        private boolean dragging;

        ImageViewport(Context context, Bitmap image) {
            super(context);
            this.image = image;
            setScaleType(ScaleType.MATRIX);
            setImageBitmap(image);
            detector = new ScaleGestureDetector(context, new ScaleGestureDetector.SimpleOnScaleGestureListener() {
                @Override public boolean onScale(ScaleGestureDetector gesture) {
                    float next = Math.max(fit, Math.min(fit * 4, scale * gesture.getScaleFactor()));
                    float focusX = gesture.getFocusX();
                    float focusY = gesture.getFocusY();
                    left = focusX - (focusX - left) * next / scale;
                    top = focusY - (focusY - top) * next / scale;
                    scale = next;
                    placeImage();
                    return true;
                }
            });
        }

        @Override protected void onSizeChanged(int width, int height, int previousWidth, int previousHeight) {
            super.onSizeChanged(width, height, previousWidth, previousHeight);
            if (width == 0 || height == 0) return;
            fit = Math.min((float) width / image.getWidth(), (float) height / image.getHeight());
            scale = fit;
            placeImage();
        }

        private void placeImage() {
            float width = image.getWidth() * scale;
            float height = image.getHeight() * scale;
            left = width <= getWidth() ? (getWidth() - width) / 2 : Math.max(getWidth() - width, Math.min(0, left));
            top = height <= getHeight() ? (getHeight() - height) / 2 : Math.max(getHeight() - height, Math.min(0, top));
            transform.setScale(scale, scale);
            transform.postTranslate(left, top);
            setImageMatrix(transform);
        }

        @Override public boolean onTouchEvent(MotionEvent event) {
            detector.onTouchEvent(event);
            boolean singleTouch = event.getPointerCount() == 1;
            if (event.getActionMasked() == MotionEvent.ACTION_MOVE && singleTouch && dragging && scale > fit) {
                left += event.getX() - touchX;
                top += event.getY() - touchY;
                placeImage();
            }
            dragging = singleTouch;
            touchX = event.getX();
            touchY = event.getY();
            if (event.getActionMasked() == MotionEvent.ACTION_UP) performClick();
            return true;
        }

        @Override public boolean performClick() {
            super.performClick();
            return true;
        }
    }

    private void showSettings() {
        releaseChatPanels();
        socialBack = this::restoreHome;
        friendRows = null;
        groupRows = null;
        groupDetails = null;
        settings = true;
        active = null;
        visibleImages.clear();
        missingImages.clear();
        contactRows = null;
        visibleMessageTimes.clear();
        page = newPage();
        LinearLayout header = bar("设置");
        header.addView(iconButton("返回", R.drawable.ic_back, false, this::restoreHome), 0);
        page.addView(header);
        ScrollView settingsScroll = new ScrollView(this);
        settingsScroll.setVerticalScrollBarEnabled(false);
        page.addView(settingsScroll, new LinearLayout.LayoutParams(-1, 0, 1));
        LinearLayout options = column();
        options.setPadding(0, dp(14), 0, dp(12));
        settingsScroll.addView(options, new ScrollView.LayoutParams(-1, -2));

        LinearLayout identity = new LinearLayout(this);
        identity.setGravity(Gravity.CENTER_VERTICAL);
        identity.setPadding(dp(14), dp(15), dp(14), dp(15));
        identity.setBackground(card(WHITE, 18));
        identity.addView(avatar(username), new LinearLayout.LayoutParams(dp(46), dp(46)));
        LinearLayout names = column();
        TextView displayName = label(username, 17, INK);
        displayName.setTypeface(mediumFont);
        names.addView(displayName);
        addSpaced(names, label("用户代码  " + ownCode, 13, MUTED), 3);
        LinearLayout.LayoutParams details = new LinearLayout.LayoutParams(0, -2, 1);
        details.setMarginStart(dp(12));
        identity.addView(names, details);
        options.addView(identity);

        TextView appearanceTitle = label("外观", 13, MUTED);
        appearanceTitle.setPadding(dp(4), 0, 0, 0);
        addSpaced(options, appearanceTitle, 24);
        addSpaced(options, themeSlider(), 8);

        TextView motionTitle = label("动效", 13, MUTED);
        motionTitle.setPadding(dp(4), 0, 0, 0);
        addSpaced(options, motionTitle, 24);
        addSpaced(options, labeledSlider("新文字淡入",
                motionSlider(PREF_NEW_TEXT, "fade", new String[]{"fade", "instant"},
                        new String[]{"淡入", "直接出现"})), 8);
        addSpaced(options, labeledSlider("消息气泡动画",
                motionSlider(PREF_BUBBLE, "fly", new String[]{"pop", "morph", "rise", "fly"},
                        new String[]{"弹出", "变气泡", "上浮", "飞入"})), 16);
        addSpaced(options, labeledSlider("聊天区滚动动画",
                motionSlider(PREF_SCROLL, "smooth", new String[]{"smooth", "jump"},
                        new String[]{"跟随滑动", "直接跳到"})), 16);
        Switch caretMotion = new Switch(this);
        caretMotion.setText("输入光标跟随");
        caretMotion.setTextSize(16);
        caretMotion.setTextColor(INK);
        caretMotion.setChecked(preferences().getBoolean(PREF_CARET, true));
        caretMotion.setOnCheckedChangeListener((button, checked) -> preferences().edit().putBoolean(PREF_CARET, checked).apply());
        addSpaced(options, caretMotion, 16);

        TextView privacyTitle = label("隐私", 13, MUTED);
        privacyTitle.setPadding(dp(4), 0, 0, 0);
        addSpaced(options, privacyTitle, 24);
        Switch privacy = new Switch(this);
        privacy.setText("隐私模式（禁止截屏，最近任务不显示内容）");
        privacy.setTextSize(16);
        privacy.setTextColor(INK);
        privacy.setChecked(preferences().getBoolean(PREF_PRIVACY, false));
        privacy.setOnCheckedChangeListener((button, checked) -> {
            preferences().edit().putBoolean(PREF_PRIVACY, checked).apply();
            applyPrivacy(getWindow());
        });
        addSpaced(options, privacy, 8);

        Switch autoReceive = new Switch(this);
        autoReceive.setText("本账号常用设备免确认直收（文件传输助手自动下载）");
        autoReceive.setTextSize(15);
        autoReceive.setTextColor(INK);
        autoReceive.setChecked(preferences().getBoolean(PREF_AUTO_RECEIVE_OWN_DEVICES, false));
        autoReceive.setOnCheckedChangeListener((button, checked) ->
                preferences().edit().putBoolean(PREF_AUTO_RECEIVE_OWN_DEVICES, checked).apply());
        addSpaced(options, autoReceive, 8);

        TextView notificationTitle = label("通知", 13, MUTED);
        notificationTitle.setPadding(dp(4), 0, 0, 0);
        addSpaced(options, notificationTitle, 24);
        Switch permission = new Switch(this);
        permission.setText("消息系统通知");
        permission.setTextSize(16);
        permission.setTextColor(INK);
        permission.setMinHeight(dp(60));
        permission.setPadding(dp(14), dp(8), dp(14), dp(8));
        permission.setThumbTintList(ColorStateList.valueOf(WHITE));
        permission.setTrackTintList(new ColorStateList(
                new int[][]{new int[]{android.R.attr.state_checked}, new int[]{}},
                new int[]{ACCENT, OUTLINE}));
        permission.setChecked(preferences().getBoolean(MessagePushService.ENABLED, false));
        permission.setOnCheckedChangeListener((button, enabled) -> {
            preferences().edit().putBoolean(MessagePushService.ENABLED, enabled).apply();
            syncNotifications(true);
        });
        permission.setBackground(ripple(card(WHITE, 18), false));
        addSpaced(options, permission, 8);
        addSpaced(options, button("检查更新", false, this::showUpdates), 16);
        addSpaced(options, button("机器人设置", false, this::showBotSettings), 16);
        addSpaced(options, button("聊天记录恢复码", false, this::showRecoveryBackup), 16);
        TextView dangerTitle = label("危险操作", 13, DANGER);
        dangerTitle.setPadding(dp(4), 0, 0, 0);
        addSpaced(options, dangerTitle, 24);
        LinearLayout dangerZone = column();
        dangerZone.setPadding(dp(14), dp(14), dp(14), dp(14));
        GradientDrawable dangerCard = surface(DANGER_BG, 18);
        dangerCard.setStroke(dp(1), DANGER);
        dangerZone.setBackground(dangerCard);
        dangerZone.addView(label("退出后会断开当前账号并回到登录页；重置本地加密钥匙仅重建当前账号的本地群聊加密密钥，不删除其他本地数据。", 13, MUTED));
        Button resetKeys = button("重置本地加密钥匙", false, () -> new AlertDialog.Builder(this)
                .setTitle("重置本地加密钥匙？")
                .setMessage("仅当本机群聊加密钥匙损坏或无法解密时使用。操作会清理当前账号的本地加密钥匙并生成新钥匙，不会删除其他本地文件。")
                .setNegativeButton("取消", null)
                .setPositiveButton("确认重置", (dialog, which) -> resetLocalEncryptionKeys()).show());
        resetKeys.setTextColor(DANGER);
        addSpaced(dangerZone, resetKeys, 12);
        Button logout = button("退出登录", false, () -> {
            int unsent = unsentCount(ownCode);
            if (unsent == 0) {
                logOut();
                return;
            }
            new AlertDialog.Builder(this).setTitle("退出登录？")
                    .setMessage("有 " + unsent + " 条未发送消息，退出后会删除。")
                    .setNegativeButton("取消", null)
                    .setPositiveButton("退出", (dialog, which) -> logOut()).show();
        });
        logout.setTextColor(DANGER);
        addSpaced(dangerZone, logout, 12);
        addSpaced(options, dangerZone, 8);
        enter(options, 12, 0, 260);
    }

    private void showUpdates() {
        LinearLayout body = socialPage("检查更新", this::showSettings, false);
        body.setPadding(0, dp(14), 0, dp(16));
        new UpdateScreen(body);
    }

    private void resetLocalEncryptionKeys() {
        String account = ownCode;
        if (account == null || account.isEmpty()) {
            toast("请先登录账号");
            return;
        }
        socialRequests.execute(() -> {
            try {
                MlsKeyStore.resetLocalKeysAndRelease(MainActivity.this, account);
                main.post(() -> {
                    if (!isDestroyed()) toast("已重置本地加密钥匙，后续可安全重新入组");
                });
            } catch (java.security.GeneralSecurityException | IOException error) {
                main.post(() -> {
                    if (!isDestroyed()) toast("重置本地加密钥匙失败 · " + errorText(error));
                });
            }
        });
    }

    private void showRecoveryBackup() {
        LinearLayout body = socialPage("聊天记录恢复码", this::showSettings, false);
        body.setPadding(0, dp(14), 0, dp(16));
        new RecoveryBackupScreen(body);
    }

    private Map<String, List<RecoveryBackupClient.BackupRow>> snapshotHistoriesForBackup() {
        Map<String, List<RecoveryBackupClient.BackupRow>> out = new LinkedHashMap<>();
        String selfCode = ownCode == null ? "" : ownCode;
        for (Map.Entry<String, Map<String, ChatMessage>> entry : histories.entrySet()) {
            String rawKey = entry.getKey();
            String convKey = groupDirectory.containsKey(rawKey) ? "group:" + rawKey : "dm:" + rawKey;
            List<RecoveryBackupClient.BackupRow> rows = new ArrayList<>();
            for (ChatMessage row : entry.getValue().values()) {
                if (row.recalled() || row.text() == null || row.text().isEmpty()) continue;
                Instant when = row.time() != null ? row.time() : Instant.now();
                String clock = CLOCK.format(when.atZone(ZoneId.systemDefault()));
                rows.add(new RecoveryBackupClient.BackupRow(
                        row.id(),
                        row.authorName() == null ? "" : row.authorName(),
                        row.author() == null ? "" : row.author(),
                        clock,
                        when.toString(),
                        row.text(),
                        row.author() != null && row.author().equalsIgnoreCase(selfCode),
                        false
                ));
            }
            if (!rows.isEmpty()) out.put(convKey, rows);
        }
        return out;
    }

    private int applyRestoredBackupHistories(Map<String, List<RecoveryBackupClient.BackupRow>> restored) {
        int count = 0;
        for (Map.Entry<String, List<RecoveryBackupClient.BackupRow>> entry : restored.entrySet()) {
            String convKey = entry.getKey();
            String peerKey = convKey;
            if (convKey.startsWith("group:")) peerKey = convKey.substring("group:".length());
            else if (convKey.startsWith("dm:")) peerKey = convKey.substring("dm:".length());
            else if (convKey.startsWith("room:")) peerKey = convKey.substring("room:".length());
            peerKey = key(peerKey);
            Map<String, ChatMessage> target = histories.computeIfAbsent(peerKey, ignored -> new LinkedHashMap<>());
            for (RecoveryBackupClient.BackupRow item : entry.getValue()) {
                if (item.systemMessage() || item.content().isEmpty()) continue;
                Instant when = Instant.now();
                if (!item.createdAt().isEmpty()) {
                    try {
                        when = Instant.parse(item.createdAt());
                    } catch (DateTimeParseException ignored) {
                        // Fall back to current timestamp if a legacy row omitted ISO time.
                    }
                }
                String msgId = item.messageId().isEmpty() ? UUID.randomUUID().toString() : item.messageId();
                String author = item.userCode().isEmpty() ? (ownCode == null ? "" : ownCode) : item.userCode();
                String name = item.displayName().isEmpty() ? author : item.displayName();
                ChatMessage row = new ChatMessage(msgId, author, name, item.content(), 0, when, "delivered", 0, false, null);
                target.merge(messageKey(row), row, MainActivity::mergeMessage);
                count++;
            }
        }
        return count;
    }

    private final class RecoveryBackupScreen {
        private final LinearLayout screenPage = page;
        private final EditText codeInput;
        private final TextView status;
        private final List<View> controls = new ArrayList<>();
        private boolean busy;

        RecoveryBackupScreen(LinearLayout body) {
            body.addView(label("聊天记录恢复码仅保存在您的设备上，上传云端前会在本地完成加密，服务器只存储密文。请妥善保管恢复码，遗失后无法找回云端备份。", 14, MUTED));

            codeInput = field("点击「生成恢复码」或粘贴已有聊天记录恢复码", InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
            codeInput.setSaveEnabled(false);
            codeInput.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO);
            addSpaced(body, codeInput, 14);
            controls.add(codeInput);

            LinearLayout codeActions = new LinearLayout(MainActivity.this);
            Button generate = button("生成恢复码", false, this::generateCode);
            Button copy = button("复制恢复码", false, this::copyCode);
            controls.add(generate);
            controls.add(copy);
            codeActions.addView(generate, new LinearLayout.LayoutParams(0, -2, 1));
            LinearLayout.LayoutParams second = new LinearLayout.LayoutParams(0, -2, 1);
            second.setMarginStart(dp(8));
            codeActions.addView(copy, second);
            addSpaced(body, codeActions, 10);

            Button backup = button("加密并备份到云端", true, this::createBackup);
            Button restore = button("从云端恢复聊天记录", false, this::restoreBackup);
            Button delete = button("删除云端备份", false, this::confirmDelete);
            delete.setTextColor(DANGER);
            controls.add(backup);
            controls.add(restore);
            controls.add(delete);
            addSpaced(body, backup, 14);
            addSpaced(body, restore, 10);
            addSpaced(body, delete, 10);

            status = label(recoveryBackupAvailable ? "" : "当前服务器不支持聊天记录云端恢复备份", 13, MUTED);
            status.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
            addSpaced(body, status, 12);
        }

        private void setBusy(boolean value, String message) {
            busy = value;
            for (View control : controls) control.setEnabled(!value);
            if (message != null) status.setText(message);
        }

        private void generateCode() {
            if (busy) return;
            setBusy(true, "正在生成聊天记录恢复码…");
            socialRequests.execute(() -> {
                try {
                    String generated = MlsCryptoBridge.defaultBackend().generateRecoveryCode();
                    main.post(() -> {
                        if (isDestroyed() || page != screenPage) return;
                        codeInput.setText(generated);
                        setBusy(false, "已生成新的聊天记录恢复码，请妥善保存");
                    });
                } catch (IOException error) {
                    main.post(() -> {
                        if (isDestroyed() || page != screenPage) return;
                        setBusy(false, "生成聊天记录恢复码失败 · " + errorText(error));
                    });
                }
            });
        }

        private void copyCode() {
            String value = codeInput.getText().toString().trim();
            if (value.isEmpty()) {
                status.setText("请先生成或填写聊天记录恢复码");
                return;
            }
            ClipData clip = ClipData.newPlainText("聊天记录恢复码", value);
            PersistableBundle extras = new PersistableBundle();
            extras.putBoolean(ClipDescription.EXTRA_IS_SENSITIVE, true);
            clip.getDescription().setExtras(extras);
            getSystemService(ClipboardManager.class).setPrimaryClip(clip);
            status.setText("已复制聊天记录恢复码");
            if (Build.VERSION.SDK_INT < 33) toast("已复制聊天记录恢复码");
        }

        private void createBackup() {
            if (busy) return;
            ChatConnection session = connection;
            String account = ownCode;
            if (session == null || account == null) {
                status.setText("连接尚未恢复，请稍后重试");
                return;
            }
            if (!recoveryBackupAvailable) {
                status.setText("当前服务器不支持聊天记录云端恢复备份");
                return;
            }
            String code = codeInput.getText().toString().trim();
            if (code.isEmpty()) {
                status.setText("请先生成或填写聊天记录恢复码");
                return;
            }
            Map<String, List<RecoveryBackupClient.BackupRow>> snapshot = snapshotHistoriesForBackup();
            setBusy(true, "正在本地加密并上传聊天记录备份…");
            socialRequests.execute(() -> {
                try {
                    byte[] plaintext = RecoveryBackupClient.encodePayloadV1(snapshot);
                    RecoveryBackupClient.BackupResult result = RecoveryBackupClient.uploadEncryptedBackup(
                            session::request, account, code, plaintext);
                    main.post(() -> {
                        if (isDestroyed() || page != screenPage) return;
                        setBusy(false, "已完成加密备份（修订 #" + result.revision() + "，" + result.byteSize() + " 字节）");
                    });
                } catch (IOException | JSONException error) {
                    main.post(() -> {
                        if (isDestroyed() || page != screenPage) return;
                        setBusy(false, "加密备份失败 · " + errorText(error));
                    });
                }
            });
        }

        private void restoreBackup() {
            if (busy) return;
            ChatConnection session = connection;
            String account = ownCode;
            if (session == null || account == null) {
                status.setText("连接尚未恢复，请稍后重试");
                return;
            }
            if (!recoveryBackupAvailable) {
                status.setText("当前服务器不支持聊天记录云端恢复备份");
                return;
            }
            String code = codeInput.getText().toString().trim();
            if (code.isEmpty()) {
                status.setText("请先填写聊天记录恢复码");
                return;
            }
            setBusy(true, "正在下载并在本地解密聊天记录备份…");
            socialRequests.execute(() -> {
                try {
                    RecoveryBackupClient.RestoreResult result = RecoveryBackupClient.downloadAndDecryptBackup(
                            session::request, account, code);
                    Map<String, List<RecoveryBackupClient.BackupRow>> restored =
                            RecoveryBackupClient.decodePayloadV1(result.plaintext());
                    main.post(() -> {
                        if (isDestroyed() || page != screenPage) return;
                        int count = applyRestoredBackupHistories(restored);
                        setBusy(false, "已恢复 " + count + " 条聊天记录（修订 #" + result.revision() + "）");
                    });
                } catch (IOException | JSONException error) {
                    main.post(() -> {
                        if (isDestroyed() || page != screenPage) return;
                        setBusy(false, "恢复聊天记录失败 · " + errorText(error));
                    });
                }
            });
        }

        private void confirmDelete() {
            if (busy) return;
            new AlertDialog.Builder(MainActivity.this)
                    .setTitle("删除云端备份？")
                    .setMessage("删除后云端加密聊天记录备份将不可恢复，本机已有记录不受影响。")
                    .setNegativeButton("取消", null)
                    .setPositiveButton("确认删除", (dialog, which) -> deleteBackup())
                    .show();
        }

        private void deleteBackup() {
            ChatConnection session = connection;
            if (session == null) {
                status.setText("连接尚未恢复，请稍后重试");
                return;
            }
            if (!recoveryBackupAvailable) {
                status.setText("当前服务器不支持聊天记录云端恢复备份");
                return;
            }
            setBusy(true, "正在删除云端备份…");
            socialRequests.execute(() -> {
                try {
                    RecoveryBackupClient.deleteBackup(session::request);
                    main.post(() -> {
                        if (isDestroyed() || page != screenPage) return;
                        setBusy(false, "已删除云端聊天记录备份");
                    });
                } catch (IOException | JSONException error) {
                    main.post(() -> {
                        if (isDestroyed() || page != screenPage) return;
                        setBusy(false, "删除云端备份失败 · " + errorText(error));
                    });
                }
            });
        }
    }

    /**
     * Manual update check. The package is only offered for install after its minisign signature has
     * verified; both sources are checked the same way.
     */
    private final class UpdateScreen {
        private final LinearLayout body;
        private final Button official;
        private final Button mirror;
        private final TextView status = label("", 14, MUTED);
        private final TextView notesTitle = label("更新说明", 13, MUTED);
        private final TextView notes = label("", 15, INK);
        private final TextView verified = label("安装包已通过签名校验", 14, ACCENT);
        private final Button action;
        private UpdateSource source;
        private UpdateController.Available available;
        private File apk;
        private boolean busy;

        UpdateScreen(LinearLayout body) {
            this.body = body;
            source = savedUpdateSource();
            addSpaced(body, label("更新源", 13, MUTED), 0);
            LinearLayout choice = new LinearLayout(MainActivity.this);
            official = button(UpdateSource.GITHUB.label(), false, () -> choose(UpdateSource.GITHUB));
            mirror = button(UpdateSource.MIRROR.label(), false, () -> choose(UpdateSource.MIRROR));
            choice.addView(official, new LinearLayout.LayoutParams(0, -2, 1));
            LinearLayout.LayoutParams second = new LinearLayout.LayoutParams(0, -2, 1);
            second.setMarginStart(dp(8));
            choice.addView(mirror, second);
            addSpaced(body, choice, 8);
            addSpaced(body, label("国内网络打不开 GitHub 时选镜像源。两个源下载后都会用内置公钥验签，签名不对会直接终止。", 13, MUTED), 8);
            action = button("检查更新", true, this::act);
            addSpaced(body, action, 18);
            addSpaced(body, status, 14);
            addSpaced(body, notesTitle, 18);
            addSpaced(body, notes, 6);
            addSpaced(body, verified, 14);
            notesTitle.setVisibility(View.GONE);
            notes.setVisibility(View.GONE);
            verified.setVisibility(View.GONE);
            highlight();
            updateWork.execute(() -> UpdateInstaller.clear(MainActivity.this));
        }

        private UpdateSource savedUpdateSource() {
            try {
                return UpdateSource.parse(preferences().getString(PREF_UPDATE_SOURCE, UpdateSource.GITHUB.id()));
            } catch (IOException unknown) {
                return UpdateSource.GITHUB;
            }
        }

        private void choose(UpdateSource next) {
            if (busy) return;
            source = next;
            preferences().edit().putString(PREF_UPDATE_SOURCE, next.id()).apply();
            available = null;
            apk = null;
            action.setText("检查更新");
            notesTitle.setVisibility(View.GONE);
            notes.setVisibility(View.GONE);
            verified.setVisibility(View.GONE);
            status.setText("");
            highlight();
        }

        private void highlight() {
            official.setBackground(controlBackground(source == UpdateSource.GITHUB));
            official.setTextColor(controlInk(source == UpdateSource.GITHUB));
            mirror.setBackground(controlBackground(source == UpdateSource.MIRROR));
            mirror.setTextColor(controlInk(source == UpdateSource.MIRROR));
        }

        private void act() {
            if (busy) return;
            if (apk != null) install();
            else if (available != null) download();
            else check();
        }

        private void working(String text) {
            busy = true;
            action.setEnabled(false);
            status.setTextColor(MUTED);
            status.setText(text);
        }

        private void settle(String text, boolean failed) {
            busy = false;
            action.setEnabled(true);
            status.setTextColor(failed ? DANGER : MUTED);
            status.setText(text);
        }

        private void check() {
            working("正在检查…");
            UpdateSource checked = source;
            updateWork.execute(() -> {
                try {
                    UpdateController.Available found = controller().check(checked);
                    main.post(() -> {
                        if (!body.isAttachedToWindow()) return;
                        available = found;
                        if (found == null) {
                            settle("已是最新版本", false);
                            return;
                        }
                        settle("可更新至 " + found.release().version() + " · "
                                + String.format(java.util.Locale.ROOT, "%.1f", found.release().size() / 1048576.0)
                                + " MiB\n来源：" + found.source().label(), false);
                        notesTitle.setVisibility(View.VISIBLE);
                        notes.setText(found.release().notes().isEmpty() ? "这一版没有附更新说明。" : found.release().notes());
                        notes.setVisibility(View.VISIBLE);
                        action.setText("下载安装包");
                    });
                } catch (IOException error) {
                    main.post(() -> { if (body.isAttachedToWindow()) settle(String.valueOf(error.getMessage()), true); });
                }
            });
        }

        private void download() {
            working("正在下载 0%");
            UpdateController.Available target = available;
            updateWork.execute(() -> {
                try {
                    long total = target.release().size();
                    File verifiedApk = controller().download(target, UpdateInstaller.directory(MainActivity.this), received ->
                            main.post(() -> { if (busy) status.setText("正在下载 " + (received * 100 / total) + "%"); }));
                    main.post(() -> {
                        if (!body.isAttachedToWindow()) return;
                        apk = verifiedApk;
                        settle("下载完成", false);
                        verified.setVisibility(View.VISIBLE);
                        action.setText("安装更新");
                    });
                } catch (IOException error) {
                    main.post(() -> { if (body.isAttachedToWindow()) settle(String.valueOf(error.getMessage()), true); });
                }
            });
        }

        private void install() {
            if (!UpdateInstaller.mayInstall(MainActivity.this)) {
                status.setTextColor(MUTED);
                status.setText("请先允许本应用安装应用，返回后再点「安装更新」。");
                startActivity(UpdateInstaller.permissionIntent(MainActivity.this));
                return;
            }
            startActivity(UpdateInstaller.installIntent(MainActivity.this, apk));
        }

        private UpdateController controller() throws IOException {
            return new UpdateController(new HttpsFetcher(), BuildConfig.UPDATER_PUBLIC_KEY,
                    UpdateManifest.releaseVersion(BuildConfig.VERSION_NAME), System.getenv("LETSCHAT_MIRROR_PREFIX"));
        }
    }

    private void showBotSettings() {
        LinearLayout body = socialPage("机器人设置", this::showSettings, false);
        new BotSettings(body).account(false);
    }

    private final class BotSettings {
        private final LinearLayout screen = page;
        private final List<View> controls = new ArrayList<>();
        private final Map<AstrBot.Resource, EditText> ids = new LinkedHashMap<>();
        private final EditText endpoint;
        private final EditText token;
        private final TextView status = label("", 13, MUTED);
        private final Button saveAccount;
        private long revision = -1;
        private boolean busy;
        private final TextView personaStatus = label("", 13, MUTED);
        private EditText personaId;
        private EditText personaBot;
        private EditText personaPrompt;
        private EditText personaError;
        private String personaLoaded;
        private long personaRevision;

        BotSettings(LinearLayout body) {
            body.setPadding(0, dp(14), 0, dp(16));
            endpoint = botField(body, "AstrBot 地址", InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
            endpoint.setHint("https://bot.example.com");
            token = botField(body, "AstrBot OpenAPI Key", InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD);
            endpoint.addTextChangedListener(new TextWatcher() {
                @Override public void beforeTextChanged(CharSequence s, int start, int count, int after) {}
                @Override public void onTextChanged(CharSequence s, int start, int before, int count) {
                    token.setText("");
                }
                @Override public void afterTextChanged(Editable s) {}
            });
            addSpaced(body, label(botKeySyncAvailable
                    ? "保存到账号后，密钥会加密同步到同账号设备。清空并保存可移除已同步的密钥。"
                    : "使用拥有 provider 和 persona 权限的 OpenAPI Key。当前服务器同步地址和配置编号。", 13, MUTED), 6);
            controls.add(endpoint);
            controls.add(token);

            for (AstrBot.Resource resource : AstrBot.Resource.values()) {
                String title = title(resource);
                LinearLayout card = column();
                card.setPadding(dp(12), dp(4), dp(12), dp(12));
                card.setBackground(card(WHITE, 18));
                addSpaced(body, card, 14);
                EditText id = botField(card, title + "编号", InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
                ids.put(resource, id);
                controls.add(id);
                LinearLayout actions = new LinearLayout(MainActivity.this);
                Button list = button("读取列表", false, () -> list(resource));
                Button read = button("读取配置", false, () -> open(resource, false));
                Button create = button("新建", false, () -> open(resource, true));
                for (Button action : new Button[]{list, read, create}) {
                    controls.add(action);
                    tabAction(actions, action);
                }
                addSpaced(card, actions, 8);
            }
            LinearLayout accountActions = new LinearLayout(MainActivity.this);
            Button reload = button("读取账号设置", false, () -> account(false));
            saveAccount = button("保存到账号", true, () -> account(true));
            saveAccount.setEnabled(false);
            controls.add(reload);
            tabAction(accountActions, reload);
            tabAction(accountActions, saveAccount);
            addSpaced(body, accountActions, 16);
            status.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
            addSpaced(body, status, 8);
            if (botPersonaSyncAvailable) personaCard(body);
        }

        private void personaCard(LinearLayout body) {
            LinearLayout card = column();
            card.setPadding(dp(12), dp(4), dp(12), dp(12));
            card.setBackground(card(WHITE, 18));
            addSpaced(body, card, 16);
            addSpaced(card, label("账号人格", 16, INK), 12);
            addSpaced(card, label("人格保存在账号里，由 AstrBot 插件在下一个同步周期写入 AstrBot。"
                    + "人格编号不要与 AstrBot 里已有的人格重名，否则插件会拒绝写入。"
                    + "保存时提示版本冲突，请先读取列表并重新读取该人格。", 13, MUTED), 6);
            int plain = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS;
            int multiline = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_MULTI_LINE;
            personaId = botField(card, "人格编号", plain);
            personaBot = botField(card, "机器人账号编号", plain);
            personaPrompt = botField(card, "系统提示词", multiline);
            personaError = botField(card, "自定义出错回复", multiline);
            LinearLayout actions = new LinearLayout(MainActivity.this);
            for (Button action : new Button[]{button("读取列表", false, this::personaList),
                    button("保存到账号", true, this::personaSave), button("从账号删除", false, this::personaDelete)}) {
                controls.add(action);
                tabAction(actions, action);
            }
            controls.addAll(List.of(personaId, personaBot, personaPrompt, personaError));
            addSpaced(card, actions, 8);
            personaStatus.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
            addSpaced(card, personaStatus, 8);
        }

        private ChatConnection personaSession() {
            ChatConnection session = connection;
            if (session == null) personaStatus.setText("连接尚未恢复，请稍后重试");
            return session;
        }

        private void personaList() {
            ChatConnection session = personaSession();
            if (session == null) return;
            run(() -> session.request(packet("bot_persona_list")), response -> {
                JSONArray values = new JSONArray(response.getString("content"));
                if (values.length() == 0) {
                    personaStatus.setText("账号里还没有人格，填写后保存即可新建");
                    return;
                }
                String[] ids = new String[values.length()];
                String[] options = new String[ids.length];
                for (int i = 0; i < ids.length; i++) {
                    JSONObject entry = values.getJSONObject(i);
                    ids[i] = entry.getString("persona_id");
                    options[i] = ids[i] + " · 机器人 " + entry.getString("bot_user_code");
                }
                personaStatus.setText("");
                new AlertDialog.Builder(MainActivity.this).setTitle("选择账号人格")
                        .setItems(options, (dialog, index) -> personaGet(ids[index]))
                        .setNegativeButton("取消", null).show();
            }, personaStatus, "正在读取账号人格列表…");
        }

        private void personaGet(String id) {
            ChatConnection session = personaSession();
            if (session == null) return;
            run(() -> session.request(packet("bot_persona_get")
                    .put("content", AccountPersona.reference(id).toString())), response -> {
                JSONObject persona = new JSONObject(response.getString("content"));
                personaId.setText(persona.getString("persona_id"));
                personaBot.setText(persona.getString("bot_user_code"));
                personaPrompt.setText(persona.getString("system_prompt"));
                personaError.setText(persona.getString("custom_error_message"));
                personaLoaded = id;
                personaRevision = response.getLong("revision");
                personaStatus.setText("已读取账号人格");
            }, personaStatus, "正在读取账号人格…");
        }

        private void personaSave() {
            ChatConnection session = personaSession();
            if (session == null) return;
            String id = personaId.getText().toString();
            JSONObject request;
            try {
                request = AccountPersona.saveRequest(id, personaBot.getText().toString().trim(),
                        personaPrompt.getText().toString(), personaError.getText().toString(),
                        id.equals(personaLoaded) ? personaRevision : 0);
            } catch (IllegalArgumentException error) {
                personaStatus.setText(error.getMessage());
                return;
            } catch (JSONException error) {
                personaStatus.setText("人格格式无效");
                return;
            }
            run(() -> session.request(request), response -> {
                personaLoaded = id;
                personaRevision = response.getLong("revision");
                personaStatus.setText("已保存到账号，AstrBot 插件会在下一个同步周期写入");
            }, personaStatus, "正在保存账号人格…");
        }

        private void personaDelete() {
            String id = personaId.getText().toString();
            if (id.isEmpty()) {
                personaStatus.setText("请填写要删除的人格编号");
                return;
            }
            new AlertDialog.Builder(MainActivity.this).setTitle("从账号删除人格？")
                    .setMessage("将删除账号里的「" + id + "」。AstrBot 里已写入的同名人格不会被删除。")
                    .setNegativeButton("取消", null)
                    .setPositiveButton("删除", (dialog, which) -> {
                        ChatConnection session = personaSession();
                        if (session == null) return;
                        run(() -> session.request(packet("bot_persona_delete")
                                .put("content", AccountPersona.reference(id).toString())), response -> {
                            personaLoaded = null;
                            personaStatus.setText("已从账号删除");
                        }, personaStatus, "正在删除账号人格…");
                    }).show();
        }

        private String title(AstrBot.Resource resource) {
            return switch (resource) {
                case SOURCE -> "模型源";
                case PROVIDER -> "模型";
                case PERSONA -> "人格";
            };
        }

        void account(boolean save) {
            if (busy) return;
            ChatConnection session = connection;
            if (session == null || !botSettingsAvailable) {
                status.setText(session == null ? "连接尚未恢复，请稍后重试" : "服务器不支持机器人设置同步");
                return;
            }
            try {
                boolean withKey = botKeySyncAvailable;
                String kind = save ? "bot_settings_save" : "bot_settings_get";
                JSONObject request = packet(withKey ? kind + "_with_key" : kind);
                if (save) {
                    JSONObject content = new JSONObject().put("endpoint", endpoint.getText().toString().trim());
                    for (var entry : ids.entrySet()) {
                        content.put(entry.getKey().idField, entry.getValue().getText().toString());
                    }
                    if (withKey) {
                        content = new JSONObject().put("settings", content)
                                .put("openapi_key", token.getText().toString().trim());
                    }
                    request.put("revision", revision).put("content", content.toString());
                }
                run(() -> session.request(request), response -> {
                    JSONObject envelope = new JSONObject(response.getString("content"));
                    JSONObject content = withKey ? envelope.getJSONObject("settings") : envelope;
                    String url = content.getString("endpoint");
                    if (!url.contentEquals(endpoint.getText())) endpoint.setText(url);
                    if (withKey) token.setText(envelope.getString("openapi_key"));
                    for (var entry : ids.entrySet()) {
                        entry.getValue().setText(content.getString(entry.getKey().idField));
                    }
                    revision = response.optLong("revision", 0);
                    status.setText("账号设置已同步");
                }, status, save ? "正在保存账号设置…" : "正在读取账号设置…");
            } catch (JSONException error) {
                status.setText("账号设置格式无效");
            }
        }

        private void list(AstrBot.Resource resource) {
            String url = endpoint.getText().toString().trim();
            String key = token.getText().toString().trim();
            run(() -> new JSONObject().put("ids", new JSONArray(Arrays.asList(new AstrBot(url, key).list(resource)))), response -> {
                JSONArray values = response.getJSONArray("ids");
                if (values.length() == 0) {
                    status.setText("请填写编号新建配置");
                    return;
                }
                String[] options = new String[values.length()];
                for (int i = 0; i < options.length; i++) options[i] = values.getString(i);
                status.setText("");
                new AlertDialog.Builder(MainActivity.this).setTitle("选择" + title(resource))
                        .setItems(options, (dialog, index) -> ids.get(resource).setText(options[index]))
                        .setNegativeButton("取消", null).show();
            }, status, "正在联系 AstrBot…");
        }

        private void open(AstrBot.Resource resource, boolean create) {
            String id = ids.get(resource).getText().toString();
            if (id.trim().isEmpty()) {
                status.setText("请填写配置编号");
                return;
            }
            String url = endpoint.getText().toString().trim();
            String key = token.getText().toString().trim();
            String sourceId = ids.get(AstrBot.Resource.SOURCE).getText().toString();
            if (create) {
                editor(resource, url, key, id, sourceId, true, new JSONObject());
            } else {
                run(() -> new AstrBot(url, key).read(resource, id), fields -> {
                    status.setText("");
                    editor(resource, url, key, id, sourceId, false, fields);
                }, status, "正在联系 AstrBot…");
            }
        }

        private void editor(AstrBot.Resource resource, String url, String key, String id,
                            String sourceId, boolean create, JSONObject data) {
            ScrollView scroll = new ScrollView(MainActivity.this);
            LinearLayout form = column();
            form.setPadding(dp(20), 0, dp(20), dp(12));
            scroll.addView(form);
            Map<String, EditText> fields = new LinkedHashMap<>();
            switch (resource) {
                case SOURCE -> {
                    fields.put("api_base", botField(form, "模型 API 地址", InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI));
                    EditText secret = botField(form, "模型 API Key", InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD);
                    if (!create) secret.setHint("留空保留现有密钥");
                    fields.put("api_key", secret);
                }
                case PROVIDER -> fields.put("model", botField(form, "模型名称", InputType.TYPE_CLASS_TEXT));
                case PERSONA -> {
                    int multiline = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_MULTI_LINE;
                    fields.put("system_prompt", botField(form, "系统提示词", multiline));
                    fields.put("custom_error_message", botField(form, "自定义出错回复", multiline));
                }
            }
            for (var entry : fields.entrySet()) entry.getValue().setText(data.optString(entry.getKey(), ""));
            TextView outcome = label("", 13, MUTED);
            outcome.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
            addSpaced(form, outcome, 8);
            String title = create && resource == AstrBot.Resource.SOURCE ? "新建 OpenAI 兼容模型源"
                    : (create ? "新建" : "编辑") + title(resource);
            AlertDialog dialog = new AlertDialog.Builder(MainActivity.this).setTitle(title).setView(scroll)
                    .setNegativeButton("取消", null).setPositiveButton(create ? "创建到 AstrBot" : "保存到 AstrBot", null).create();
            dialog.setOnShowListener(ignored -> dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(view -> {
                if (busy) return;
                try {
                    JSONObject values = new JSONObject().put("source_id", sourceId);
                    for (var entry : fields.entrySet()) values.put(entry.getKey(), entry.getValue().getText().toString());
                    run(() -> {
                        new AstrBot(url, key).save(resource, id, values, create);
                        return new JSONObject();
                    }, result -> {
                        dialog.dismiss();
                        status.setText("已保存到 AstrBot");
                    }, outcome, "正在保存到 AstrBot…");
                } catch (JSONException error) {
                    outcome.setText("表单格式无效");
                }
            }));
            dialog.show();
        }

        private void run(BotRequest task, SocialReply accept, TextView outcome, String pending) {
            if (busy) return;
            busy = true;
            controls.forEach(control -> control.setEnabled(false));
            saveAccount.setEnabled(false);
            outcome.setText(pending);
            socialRequests.execute(() -> {
                try {
                    JSONObject result = task.call();
                    main.post(() -> complete(() -> accept.accept(result), outcome));
                } catch (IOException | JSONException error) {
                    String message = error instanceof IOException ? errorText(error) : "机器人配置响应无效";
                    main.post(() -> complete(() -> outcome.setText(message), outcome));
                }
            });
        }

        private void complete(SocialReplyCompletion result, TextView outcome) {
            if (isDestroyed() || page != screen) return;
            try {
                result.accept();
            } catch (JSONException error) {
                outcome.setText("机器人配置响应无效");
            } finally {
                busy = false;
                controls.forEach(control -> control.setEnabled(true));
                saveAccount.setEnabled(revision >= 0);
            }
        }
    }

    private interface SocialReplyCompletion {
        void accept() throws JSONException;
    }

    private interface BotRequest {
        JSONObject call() throws IOException, JSONException;
    }

    private EditText botField(LinearLayout parent, String name, int inputType) {
        EditText input = field("", inputType);
        input.setId(View.generateViewId());
        input.setSaveEnabled(false);
        input.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO);
        TextView caption = label(name, 14, INK);
        caption.setLabelFor(input.getId());
        addSpaced(parent, caption, 8);
        addSpaced(parent, input, 4);
        return input;
    }

    private SharedPreferences preferences() {
        return getSharedPreferences(MessagePushService.PREFERENCES, MODE_PRIVATE);
    }

    private void applyPrivacy(Window window) {
        if (preferences().getBoolean(PREF_PRIVACY, false)) window.addFlags(WindowManager.LayoutParams.FLAG_SECURE);
        else window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE);
    }

    /** App 内主题偏好：system / light / dark。视图全在 onCreate 里建，所以在 attachBaseContext 就定好 uiMode。 */
    private static final String PREF_THEME = "appearance_theme";
    /** 动效偏好，与桌面设置页「动效」对应。 */
    private static final String PREF_NEW_TEXT = "motion_new_text";
    private static final String PREF_BUBBLE = "motion_bubble";
    private static final String PREF_SCROLL = "motion_scroll";
    private static final String PREF_CARET = "motion_caret";
    private static final String PREF_SERVER = "server_endpoint";
    /** 隐私模式：禁止截屏、录屏，最近任务里不显示内容。默认关闭，以免挡住用户自己截图。 */
    private static final String PREF_PRIVACY = "privacy_mode";
    private static final String PREF_AUTO_RECEIVE_OWN_DEVICES = "auto_receive_own_devices";
    private static final String PREF_LAN_SERVER = "lan_server_endpoint";
    private static final String PREF_LAN_DEVICE_SECRET = "lan_device_secret";
    private static final String PREF_UPDATE_SOURCE = "update_source";
    /** 主题切换重建 Activity 后，下一次进入主页时改回设置页。 */
    private static boolean reopenSettingsAfterRecreate;

    /** 新文字：fade（淡入，默认）/ instant（直接出现）。 */
    private boolean fadeInNewText() {
        return !"instant".equals(preferences().getString(PREF_NEW_TEXT, "fade"));
    }

    private static final String BUBBLE_POP = "pop";
    private static final String BUBBLE_MORPH = "morph";
    private static final String BUBBLE_RISE = "rise";
    private static final String BUBBLE_FLY = "fly";

    /** 气泡入场：pop（原地弹出）/ morph（输入框变气泡）/ rise（轻微上浮）/ fly（从下方飞上来，默认）；旧值 grow 视为 pop。 */
    private String bubbleMotion() {
        String saved = preferences().getString(PREF_BUBBLE, BUBBLE_FLY);
        if ("grow".equals(saved)) return BUBBLE_POP;
        return BUBBLE_POP.equals(saved) || BUBBLE_MORPH.equals(saved) || BUBBLE_RISE.equals(saved) ? saved : BUBBLE_FLY;
    }

    /** 滚动：smooth（跟随滑动，默认）/ jump（直接跳到底部）。 */
    private boolean smoothScrollEnabled() {
        return !"jump".equals(preferences().getString(PREF_SCROLL, "smooth"));
    }

    @Override
    protected void attachBaseContext(Context base) {
        String theme = base.getSharedPreferences(MessagePushService.PREFERENCES, MODE_PRIVATE)
                .getString(PREF_THEME, "system");
        int night = "dark".equals(theme) ? Configuration.UI_MODE_NIGHT_YES
                : "light".equals(theme) ? Configuration.UI_MODE_NIGHT_NO
                : Configuration.UI_MODE_NIGHT_UNDEFINED;
        if (night == Configuration.UI_MODE_NIGHT_UNDEFINED) {
            super.attachBaseContext(base);
            return;
        }
        Configuration configuration = new Configuration(base.getResources().getConfiguration());
        configuration.uiMode = (configuration.uiMode & ~Configuration.UI_MODE_NIGHT_MASK) | night;
        super.attachBaseContext(base.createConfigurationContext(configuration));
    }

    /** 外观主题：三档滑块（跟随系统 / 浅色 / 深色），与桌面设置页的 SegmentedRadio 同形制。 */
    private View themeSlider() {
        return segmentedSlider(PREF_THEME, "system", new String[]{"system", "light", "dark"},
                new String[]{"跟随系统", "浅色", "深色"}, () -> {
                    // 主题在 attachBaseContext 定稿，重建 Activity 让资源与对话框配色一起切过去。
                    reopenSettingsAfterRecreate = true;
                    recreate();
                });
    }

    /** 带小标题的滑块行：标题 14px，滑块距标题 6px。 */
    private View labeledSlider(String text, View slider) {
        LinearLayout row = column();
        row.addView(label(text, 14, INK));
        addSpaced(row, slider, 6);
        return row;
    }

    /** 动效偏好滑块：写入即生效，下一条消息 / 下一次滚动就按新值执行。 */
    private View motionSlider(String key, String fallback, String[] values, String[] texts) {
        return segmentedSlider(key, fallback, values, texts, null);
    }

    /** 三档滑块本体：TINT 轨道 + PAPER 胶囊，点击后胶囊滑到选中项（160ms，与桌面 surface 档一致）。 */
    private View segmentedSlider(String key, String fallback, String[] values, String[] texts, Runnable afterChange) {
        final String current = preferences().getString(key, fallback);
        FrameLayout holder = new FrameLayout(this);
        holder.setBackground(card(TINT, 18));
        holder.setPadding(dp(4), dp(4), dp(4), dp(4));
        final View pill = new View(this);
        pill.setBackground(surface(PAPER, 15));
        holder.addView(pill, new FrameLayout.LayoutParams(0, dp(40)));
        final TextView[] items = new TextView[texts.length];
        LinearLayout labels = new LinearLayout(this);
        labels.setOrientation(LinearLayout.HORIZONTAL);
        for (int i = 0; i < texts.length; i++) {
            final String value = values[i];
            boolean selected = value.equals(current);
            TextView item = label(texts[i], 14, selected ? INK : MUTED);
            item.setGravity(Gravity.CENTER);
            if (selected) item.setTypeface(mediumFont);
            item.setOnClickListener(view -> {
                if (value.equals(preferences().getString(key, fallback))) return;
                preferences().edit().putString(key, value).apply();
                int index = 0;
                for (int candidate = 0; candidate < values.length; candidate++) {
                    boolean activeItem = values[candidate].equals(value);
                    items[candidate].setTextColor(activeItem ? INK : MUTED);
                    items[candidate].setTypeface(activeItem ? mediumFont : regularFont);
                    if (activeItem) index = candidate;
                }
                int width = holder.getWidth() - holder.getPaddingLeft() - holder.getPaddingRight();
                pill.animate().translationX((width / (float) texts.length) * index)
                        .setDuration(MOTION_SURFACE).setInterpolator(ARRIVE).start();
                if (afterChange != null) afterChange.run();
            });
            item.setBackground(ripple(surface(Color.TRANSPARENT, 15), false));
            labels.addView(item, new LinearLayout.LayoutParams(0, dp(40), 1));
            items[i] = item;
        }
        holder.addView(labels, new FrameLayout.LayoutParams(-1, dp(40)));
        holder.addOnLayoutChangeListener((view, left, top, right, bottom, oldLeft, oldTop, oldRight, oldBottom) -> {
            int width = right - left - holder.getPaddingLeft() - holder.getPaddingRight();
            FrameLayout.LayoutParams pillParams = (FrameLayout.LayoutParams) pill.getLayoutParams();
            pillParams.width = width / texts.length;
            pill.setLayoutParams(pillParams);
            String saved = preferences().getString(key, fallback);
            int index = 0;
            for (int i = 0; i < values.length; i++) if (values[i].equals(saved)) index = i;
            pill.setTranslationX((width / (float) texts.length) * index);
        });
        return holder;
    }

    private void syncNotifications(boolean requestPermission) {
        if (connection == null) return;
        boolean enabled = preferences().getBoolean(MessagePushService.ENABLED, false);
        if (!enabled && !requestPermission) return;
        if (enabled && !MessagePushService.hasPermission(this)) {
            if (requestPermission && Build.VERSION.SDK_INT >= 33) {
                requestPermissions(new String[]{Manifest.permission.POST_NOTIFICATIONS}, NOTIFICATION_PERMISSION);
            }
            return;
        }
        if (FirebaseApp.getApps(this).isEmpty()) {
            if (enabled) toast("此安装包尚未配置 Firebase 推送");
            return;
        }
        ChatConnection session = connection;
        FirebaseMessaging.getInstance().getToken().addOnCompleteListener(result -> {
            if (connection != session || preferences().getBoolean(MessagePushService.ENABLED, false) != enabled) return;
            if (!result.isSuccessful()) {
                if (enabled) toast("系统推送注册失败 · " + errorText(result.getException()));
                return;
            }
            send("dm_push_register", "content", result.getResult(), "enabled", enabled);
        });
    }

    private void syncNotificationsBeforeLogout() {
        preferences().edit().putBoolean(MessagePushService.ENABLED, false).remove(MessagePushService.ACCOUNT).apply();
        if (!FirebaseApp.getApps(this).isEmpty()) FirebaseMessaging.getInstance().deleteToken();
    }

    @Override public void onRequestPermissionsResult(int request, String[] permissions, int[] results) {
        super.onRequestPermissionsResult(request, permissions, results);
        if (request != NOTIFICATION_PERMISSION) return;
        if (!MessagePushService.hasPermission(this)) preferences().edit().putBoolean(MessagePushService.ENABLED, false).apply();
        syncNotifications(false);
        if (settings) showSettings();
    }

    private void send(String type, Object... fields) {
        ChatConnection session = connection;
        if (session == null) { toast("连接尚未恢复，请稍后重试"); return; }
        writers.execute(() -> {
            try {
                session.send(packet(type, fields));
            } catch (IOException | JSONException error) {
                main.post(() -> {
                    toast("请求发送失败 · " + errorText(error));
                    if (connection == session && error instanceof IOException) {
                        disconnect();
                        reconnect.run();
                    }
                });
            }
        });
    }

    private static JSONObject packet(String type, Object... fields) throws JSONException {
        JSONObject packet = ChatConnection.packet(type);
        for (int index = 0; index < fields.length; index += 2) packet.put((String) fields[index], fields[index + 1]);
        return packet;
    }

    private boolean isActive(String peer) { return active != null && active.code().equalsIgnoreCase(peer); }
    private static String key(String value) { return value.toLowerCase(Locale.ROOT); }
    private static String messageKey(ChatMessage row) { return key(row.author()) + ":" + row.id(); }

    private void forgetAccount() {
        savedAccount = null;
        pendingImageUri = null;
        pendingFileUri = null;
        SessionCredentials.clear(this);
    }

    /** Lets a notification name the conversation while the app is closed; removed again on sign-out. */
    private void rememberPeerNames() {
        Map<String, String> names = new LinkedHashMap<>();
        for (Contact contact : contacts.values()) names.put(key(contact.code()), contact.name());
        for (Group group : groupDirectory.values()) names.put(key(group.contact().code()), group.contact().name());
        MessagePushService.rememberNames(this, ownCode, names);
    }

    private int unsentCount(String userCode) {
        String prefix = "outbox:" + key(userCode) + ":";
        return (int) preferences().getAll().keySet().stream().filter(name -> name.startsWith(prefix)).count();
    }

    private void logOut() {
        String account = ownCode;
        syncNotificationsBeforeLogout();
        forgetAccount();
        clearSession();
        clearLocalDataOrWarn(account);
        registering = false;
        showLogin("");
    }

    private void clearLocalDataOrWarn(String account) {
        int failed = clearLocalData(this, account);
        if (failed > 0) toast(failed + " 个本机缓存文件未能删除");
    }

    /**
     * Deletes what this device keeps for an account after it signs out: unsent texts, drafts and
     * unread markers of that account, plus every cached chat image, shared copy and transfer file.
     * Cached files are not per-account, so they all go. Every file is tried; returns how many could not be deleted.
     */
    static int clearLocalData(Context context, String userCode) {
        SharedPreferences preferences = context.getSharedPreferences(MessagePushService.PREFERENCES, MODE_PRIVATE);
        // Same layout as accountKey(): "<type>:<user code>:<value>".
        String account = ":" + key(userCode) + ":";
        SharedPreferences.Editor editor = preferences.edit();
        for (String name : preferences.getAll().keySet()) {
            if (name.startsWith("outbox" + account) || name.startsWith("draft" + account)
                    || name.startsWith(MessagePushService.NAME_TYPE + account)) editor.remove(name);
        }
        editor.apply();
        MessagePushService.clearUnread(context, userCode);
        File[] cached = context.getCacheDir().listFiles();
        if (cached == null) return 1;
        int failed = 0;
        for (File file : cached) {
            String name = file.getName();
            if (name.equals("shared-images") && file.isDirectory()) {
                File[] copies = file.listFiles();
                if (copies == null) {
                    failed++;
                    continue;
                }
                for (File copy : copies) failed += deleteCached(copy);
                failed += deleteCached(file);
            } else if (name.endsWith(".image") || (name.endsWith(".part")
                    && (name.startsWith("image-") || name.startsWith("upload-") || name.startsWith("download-")))) {
                failed += deleteCached(file);
            }
        }
        return failed;
    }

    private static int deleteCached(File file) {
        try {
            Files.deleteIfExists(file.toPath());
            return 0;
        } catch (IOException error) {
            return 1;
        }
    }

    /** Short Chinese text for an error. Never shows the platform's text, which can name hosts, addresses or classes. */
    static String errorText(Throwable error) {
        // Firebase reports a cancelled task with a null exception.
        if (error == null) return "请稍后重试";
        if (error instanceof UnknownHostException) return "找不到服务器，请检查地址和网络";
        if (error instanceof SocketTimeoutException) return "连接服务器超时";
        if (error instanceof SSLHandshakeException) return "无法建立安全连接，请检查服务器证书";
        if (error instanceof ConnectException) return "无法连接服务器";
        if (error instanceof JSONException) return "服务器数据无效";
        // This app, its JNI transport and the server word their errors in Chinese and throw them as
        // plain IOException; platform errors are English, so they never reach the screen.
        String message = error.getMessage();
        if (error.getClass() == IOException.class && message != null
                && message.codePoints().anyMatch(c -> Character.UnicodeScript.of(c) == Character.UnicodeScript.HAN)) {
            return message;
        }
        return "请稍后重试";
    }

    private void closeConnection(ChatConnection session) {
        // Closing a TLS socket may send close_notify, even without an active upload.
        new Thread(() -> {
            try {
                session.close();
            } catch (IOException error) {
                main.post(() -> {
                    if (foreground && !isDestroyed()) toast("关闭连接失败 · " + errorText(error));
                });
            }
        }, "LAN Chat closer").start();
    }

    private void disconnect() {
        pendingHistory.clear();
        if (chatSearch != null) chatSearch.connectionLost();
        MessagePushService.foregroundConnected = false;
        ++generation;
        main.removeCallbacks(reconnect);
        main.removeCallbacks(refreshContacts);
        ChatConnection previous = connection;
        connection = null;
        authenticating = false;
        download = null;
        for (Map.Entry<String, PendingText> entry : pendingTexts.entrySet()) {
            updatePendingStatus(entry.getKey(), entry.getValue(), "failed");
        }
        if (previous != null) closeConnection(previous);
    }

    private void clearSession() {
        releaseChatPanels();
        socialBack = null;
        friendRows = null;
        groupRows = null;
        groupDetails = null;
        historyCursor.clear();
        initializedHistory.clear();
        disconnect();
        active = null;
        settings = false;
        contacts.clear();
        groupDirectory.clear();
        histories.clear();
        pendingTexts.clear();
        contactRows = null;
        visibleMessageTimes.clear();
        visibleImages.clear();
        missingImages.clear();
        thumbnails.evictAll();
        ownCode = null;
        lanMode = false;
        e2eeGroupTextAvailable = false;
        e2eeDmTextAvailable = false;
        botPlatformAvailable = false;
        closeMlsSession();
        connectionStatus = "";
    }

    private void closeMlsSession() {
        MlsSessionManager existing = mlsSession;
        mlsSession = null;
        if (existing != null) existing.close();
    }

    private String deviceTag() {
        String secret = getOrCreateDeviceSecret();
        return secret.length() >= 8 ? secret.substring(0, 8) : secret;
    }

    private String getOrCreateDeviceSecret() {
        String existing = preferences().getString(PREF_LAN_DEVICE_SECRET, null);
        if (existing != null && !existing.isEmpty()) return existing;
        String created = UUID.randomUUID().toString().replace("-", "");
        preferences().edit().putString(PREF_LAN_DEVICE_SECRET, created).apply();
        return created;
    }

    private void initMlsSessionAsync(ChatConnection session, String userCode, String deviceTag) {
        socialRequests.execute(() -> {
            try {
                MlsSessionManager created = MlsSessionManager.open(MainActivity.this, userCode, deviceTag);
                if (connection != session || isDestroyed()) {
                    created.close();
                    return;
                }
                closeMlsSession();
                mlsSession = created;
                session.send(created.buildPublishKeyPackagePacket());
            } catch (java.security.GeneralSecurityException | IOException | JSONException error) {
                main.post(() -> {
                    if (!isDestroyed() && connection == session) {
                        toast("初始化本地加密钥匙失败 · " + errorText(error));
                    }
                });
            }
        });
    }

    private void buildLanLoginForm(LinearLayout form, String error) {
        TextView heading = title("加入局域网聊天室");
        heading.setTextSize(22);
        addSpaced(form, heading, 12);
        addSpaced(form, label("可粘贴房主二维码的 lanchat://join 邀请链接，或手动填写局域网地址与 4 位入房码。", 13, MUTED), 4);

        EditText hostInput = field("局域网房主地址，如 192.168.1.5:8888",
                InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        hostInput.setSingleLine(true);
        hostInput.setText(lanServerDraft.isEmpty() ? preferences().getString(PREF_LAN_SERVER, "") : lanServerDraft);
        addSpaced(form, hostInput, 12);

        TextView codeLabel = label("4 位入房码（可选）", 13, MUTED);
        addSpaced(form, codeLabel, 10);
        LinearLayout cellsRow = new LinearLayout(this);
        EditText[] cells = new EditText[4];
        for (int i = 0; i < 4; i++) {
            final int idx = i;
            EditText cell = field("", InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_CAP_CHARACTERS | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
            cell.setGravity(Gravity.CENTER);
            cell.setTextSize(20);
            cell.setTypeface(boldFont);
            cell.setSingleLine(true);
            cell.setContentDescription("入房码第 " + (i + 1) + " 位");
            cell.setFilters(new android.text.InputFilter[]{new android.text.InputFilter.LengthFilter(1)});
            if (lanJoinCodeDraft.length() > i) cell.setText(String.valueOf(lanJoinCodeDraft.charAt(i)));
            cell.addTextChangedListener(new TextWatcher() {
                @Override public void beforeTextChanged(CharSequence s, int start, int count, int after) {}
                @Override public void onTextChanged(CharSequence s, int start, int before, int count) {}
                @Override public void afterTextChanged(Editable s) {
                    if (s.length() == 1 && idx < 3) cells[idx + 1].requestFocus();
                    else if (s.length() == 0 && idx > 0) cells[idx - 1].requestFocus();
                }
            });
            LinearLayout.LayoutParams cellLp = new LinearLayout.LayoutParams(0, dp(52), 1);
            if (i > 0) cellLp.setMarginStart(dp(8));
            cellsRow.addView(cell, cellLp);
            cells[i] = cell;
        }
        addSpaced(form, cellsRow, 6);

        EditText userInput = field("用户名", InputType.TYPE_CLASS_TEXT);
        userInput.setSingleLine(true);
        userInput.setText(username);
        addSpaced(form, userInput, 10);

        EditText codeInput = field("用户代码（如 A001）", InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        codeInput.setSingleLine(true);
        codeInput.setText(lanUserCodeDraft);
        addSpaced(form, codeInput, 8);

        Button pasteUri = button("粘贴邀请链接 / 扫码结果", false, () -> {
            ClipboardManager cm = getSystemService(ClipboardManager.class);
            String clipText = "";
            if (cm != null && cm.hasPrimaryClip() && cm.getPrimaryClip() != null && cm.getPrimaryClip().getItemCount() > 0) {
                CharSequence cs = cm.getPrimaryClip().getItemAt(0).coerceToText(this);
                if (cs != null) clipText = cs.toString().trim();
            }
            if (clipText.startsWith("lanchat://join?")) {
                applyLanInviteUri(clipText, hostInput, cells);
                return;
            }
            EditText uriField = field("lanchat://join?v=1&host=...&port=8888&code=...&fp=...",
                    InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
            new AlertDialog.Builder(this)
                    .setTitle("粘贴局域网邀请链接")
                    .setView(uriField)
                    .setNegativeButton("取消", null)
                    .setPositiveButton("解析并填入", (d, w) -> applyLanInviteUri(uriField.getText().toString(), hostInput, cells))
                    .show();
        });
        addSpaced(form, pasteUri, 10);

        if (!error.isEmpty()) {
            TextView status = label(error, 13, authenticating ? MUTED : DANGER);
            status.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
            addSpaced(form, status, 8);
        }

        Button connect = button(authenticating ? "连接中…" : "核对指纹并加入局域网", true, () -> {
            String hostText = hostInput.getText().toString().trim();
            String nameText = userInput.getText().toString().trim();
            String codeText = codeInput.getText().toString().trim();
            StringBuilder jc = new StringBuilder(4);
            for (EditText cell : cells) jc.append(cell.getText().toString().trim());
            String joinCode = jc.toString().toUpperCase(Locale.ROOT);
            if (hostText.isEmpty() || nameText.isEmpty() || codeText.isEmpty()) {
                toast("请填写局域网地址、用户名与用户代码");
                return;
            }
            ChatConnection.Endpoint endpoint;
            try {
                endpoint = ChatConnection.Endpoint.parse(hostText);
            } catch (IOException invalid) {
                toast(invalid.getMessage());
                return;
            }
            lanServerDraft = endpoint.display();
            lanJoinCodeDraft = joinCode;
            lanUserCodeDraft = codeText;
            username = nameText;
            preferences().edit().putString(PREF_LAN_SERVER, endpoint.display()).apply();
            probeAndConnectLan(endpoint, nameText, codeText, joinCode, lanExpectedFpDraft);
        });
        connect.setEnabled(!authenticating);
        addSpaced(form, connect, 12);
    }

    private void applyLanInviteUri(String raw, EditText hostInput, EditText[] cells) {
        socialRequests.execute(() -> {
            try {
                LanModeSupport.JoinLink link = LanModeSupport.parseJoinLink(raw);
                main.post(() -> {
                    if (isDestroyed()) return;
                    lanServerDraft = link.endpoint().display();
                    lanJoinCodeDraft = link.code();
                    lanExpectedFpDraft = link.fingerprint();
                    hostInput.setText(lanServerDraft);
                    for (int i = 0; i < 4; i++) {
                        cells[i].setText(i < link.code().length() ? String.valueOf(link.code().charAt(i)) : "");
                    }
                    String suffix = link.name().isEmpty() ? "" : "（" + link.name() + "）";
                    toast("已填入邀请链接" + suffix + " · 证书校验码 " + link.fingerprint());
                });
            } catch (IOException error) {
                main.post(() -> {
                    if (!isDestroyed()) toast("邀请链接无效 · " + errorText(error));
                });
            }
        });
    }

    private void probeAndConnectLan(ChatConnection.Endpoint endpoint, String name, String code,
                                    String joinCode, String expectedFp) {
        authenticating = true;
        showLogin("正在探测房主证书并校验指纹…");
        socialRequests.execute(() -> {
            try {
                LanModeSupport.CertInfo info = LanModeSupport.probeHostCertificate(endpoint, MlsCryptoBridge.defaultBackend());
                boolean alreadyPinned = LanModeSupport.verifyPinStatus(MainActivity.this, endpoint, info, expectedFp);
                main.post(() -> {
                    if (isDestroyed()) return;
                    if (alreadyPinned) {
                        connectLanWithPin(endpoint, info.sha256(), name, code, joinCode);
                    } else {
                        authenticating = false;
                        showLogin("");
                        new AlertDialog.Builder(MainActivity.this)
                                .setTitle("核对房主证书指纹")
                                .setMessage("首次连接 " + endpoint.display() + "，请与房主当面核对以下信息：\n\n4 位校验码："
                                        + info.code() + "\nSHA-256：" + info.sha256())
                                .setNegativeButton("取消", null)
                                .setPositiveButton("指纹一致，信任并连接", (d, w) -> {
                                    LanModeSupport.rememberPin(MainActivity.this, endpoint, info.sha256());
                                    connectLanWithPin(endpoint, info.sha256(), name, code, joinCode);
                                })
                                .show();
                    }
                });
            } catch (IOException error) {
                main.post(() -> {
                    if (isDestroyed()) return;
                    authenticating = false;
                    showLogin("局域网证书校验失败 · " + errorText(error));
                });
            }
        });
    }

    private void connectLanWithPin(ChatConnection.Endpoint endpoint, String pinnedSha256,
                                   String name, String code, String joinCode) {
        main.removeCallbacks(reconnect);
        authenticating = true;
        int attempt = ++generation;
        showLogin("正在连接局域网房主…");
        String secret = getOrCreateDeviceSecret();
        new Thread(() -> {
            try (ChatConnection session = ChatConnection.openPinned(endpoint, pinnedSha256)) {
                JSONObject identity = session.loginLan(name, code, joinCode, secret,
                        () -> main.post(() -> {
                            if (!isDestroyed() && generation == attempt) showLogin("已提交申请，正在等待房主批准…");
                        }));
                String userCode = identity.optString("user_code", code);
                String accountName = identity.optString("username", name);
                JSONArray capabilities = identity.optJSONArray("capabilities");
                boolean supportsE2eeGroup = capabilities != null && supports(capabilities, "e2ee-group-text-v1");
                boolean supportsE2eeDm = capabilities != null && supports(capabilities, "e2ee-dm-text-v1");
                main.post(() -> {
                    if (isDestroyed() || generation != attempt) {
                        closeConnection(session);
                        return;
                    }
                    connection = session;
                    ownCode = userCode;
                    username = accountName;
                    lanMode = true;
                    e2eeGroupTextAvailable = supportsE2eeGroup;
                    e2eeDmTextAvailable = supportsE2eeDm;
                    botPlatformAvailable = false;
                    recoveryBackupAvailable = false;
                    authenticating = false;
                    connectionStatus = "";
                    showHome(false);
                    if (supportsE2eeGroup || supportsE2eeDm) {
                        initMlsSessionAsync(session, userCode, "");
                    }
                    send("rooms_request", "rooms_offset", 0);
                });
                while (true) {
                    JSONObject packet = session.receive();
                    if (session.completeRequest(packet)) continue;
                    main.post(() -> {
                        if (connection != session) return;
                        try {
                            receive(packet);
                        } catch (JSONException | IOException error) {
                            disconnect();
                            showConnectionStatus("局域网消息处理失败 · " + errorText(error));
                        }
                    });
                }
            } catch (IOException | JSONException error) {
                main.post(() -> {
                    if (isDestroyed() || generation != attempt) return;
                    disconnect();
                    authenticating = false;
                    showLogin("局域网连接失败 · " + errorText(error));
                });
            }
        }, "LAN Chat LAN reader").start();
    }

    @Override public void onBackPressed() {
        if (ownCode != null && (settings || active != null || socialBack != null)) handleSystemBack();
        else super.onBackPressed();
    }

    private void handleSystemBack() {
        if (Build.VERSION.SDK_INT >= 30) {
            View decor = getWindow().getDecorView();
            WindowInsets insets = decor.getRootWindowInsets();
            if (insets != null && insets.isVisible(WindowInsets.Type.ime())) {
                getWindow().getInsetsController().hide(WindowInsets.Type.ime());
                return;
            }
        }
        if (composerPanels != null && composerPanels.hide()) return;
        if (chatSearch != null && chatSearch.open) chatSearch.setOpen(false);
        else if (socialBack != null) socialBack.run();
        else showHome(false);
    }

    private void updateSystemBack() {
        if (Build.VERSION.SDK_INT < 33) return;
        if (active != null || settings || socialBack != null) {
            if (backCallback == null) {
                backCallback = this::handleSystemBack;
                getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                        OnBackInvokedDispatcher.PRIORITY_DEFAULT, backCallback);
            }
        } else if (backCallback != null) {
            getOnBackInvokedDispatcher().unregisterOnBackInvokedCallback(backCallback);
            backCallback = null;
        }
    }

    @Override protected void onDestroy() {
        clearSession();
        updateSystemBack();
        hideTransferChip();
        writers.shutdownNow();
        fileTransfers.shutdownNow();
        imageLoads.shutdownNow();
        socialRequests.shutdownNow();
        super.onDestroy();
    }

    private LinearLayout newPage() {
        return newPage(0);
    }

    private LinearLayout newPage(int direction) {
        return newPage(direction, false);
    }

    private LinearLayout newPage(int direction, boolean slideFromLeftEdge) {
        LinearLayout result = column();
        result.setBackground(new GradientDrawable(GradientDrawable.Orientation.TOP_BOTTOM,
                new int[]{TINT, PAPER, PAPER}));
        result.setFocusableInTouchMode(true);
        if (ownCode != null) {
            connectionBanner = label(connectionStatus, 12, DANGER);
            connectionBanner.setPadding(dp(8), dp(4), dp(8), dp(6));
            connectionBanner.setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
            connectionBanner.setVisibility(connectionStatus.isEmpty() ? View.GONE : View.VISIBLE);
            result.addView(connectionBanner);
        }
        result.setOnApplyWindowInsetsListener((view, windowInsets) -> {
            if (Build.VERSION.SDK_INT >= 30) {
                int lightBars = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS
                        | WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS;
                int barAppearance = DARK ? 0 : lightBars;
                WindowInsetsController controller = view.getWindowInsetsController();
                if (controller != null) controller.setSystemBarsAppearance(barAppearance, lightBars);
                Insets insets = windowInsets.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout() | WindowInsets.Type.ime());
                int bottom = dp(10) + insets.bottom;
                boolean stickToLatest = result.getPaddingBottom() != bottom
                        && active != null && chatBody != null && chatBody.getParent() == result && scroll.following;
                result.setPadding(dp(16) + insets.left, dp(8) + insets.top, dp(16) + insets.right, bottom);
                if (stickToLatest) followConversation(false, 0, true, 0);
            }
            return windowInsets;
        });
        result.setPadding(dp(16), dp(8), dp(16), dp(10));
        if (screen == null) {
            screen = new FrameLayout(this);
            setContentView(screen);
        }
        View previous = screen.getChildCount() == 0 ? null : screen.getChildAt(screen.getChildCount() - 1);
        if (direction != 0 && previous != null && previous.isLaidOut()) {
            while (screen.getChildCount() > 1) {
                screen.getChildAt(0).animate().cancel();
                screen.removeViewAt(0);
            }
            previous.animate().cancel();
            previous.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS);
            result.setTranslationX(slideFromLeftEdge ? -previous.getWidth() : direction * dp(20));
            result.getViewTreeObserver().addOnPreDrawListener(new ViewTreeObserver.OnPreDrawListener() {
                @Override public boolean onPreDraw() {
                    result.getViewTreeObserver().removeOnPreDrawListener(this);
                    result.postOnAnimation(() -> {
                        if (screen.getChildAt(screen.getChildCount() - 1) != result) return;
                        if (!slideFromLeftEdge) {
                            previous.animate().translationX(-direction * dp(8)).setDuration(MOTION_OPEN).setInterpolator(ARRIVE).start();
                        }
                        result.animate().translationX(0).setDuration(slideFromLeftEdge ? MOTION_ENTER : MOTION_OPEN).setInterpolator(ARRIVE)
                                .withEndAction(() -> screen.removeView(previous)).start();
                    });
                    return true;
                }
            });
        } else {
            for (int index = screen.getChildCount() - 1; index >= 0; index--) {
                screen.getChildAt(index).animate().cancel();
            }
            screen.removeAllViews();
        }
        screen.addView(result, new FrameLayout.LayoutParams(-1, -1));
        updateSystemBack();
        result.requestFocus();
        result.requestApplyInsets();
        return result;
    }

    private LinearLayout bar(String text) {
        LinearLayout row = new LinearLayout(this);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setMinimumHeight(dp(59));
        row.setPadding(dp(7), dp(5), dp(7), dp(5));
        row.setBackground(card(WHITE, 20));
        TextView heading = title(text);
        heading.setTextSize(22);
        heading.setMaxLines(1);
        heading.setEllipsize(TextUtils.TruncateAt.END);
        heading.setPadding(dp(8), 0, dp(8), 0);
        row.addView(heading, new LinearLayout.LayoutParams(0, -2, 1));
        return row;
    }

    private TextView avatar(String name) {
        String initial = name.substring(0, name.offsetByCodePoints(0, 1));
        TextView avatar = label(initial.toUpperCase(Locale.ROOT), 16, ACCENT);
        avatar.setTypeface(mediumFont);
        avatar.setGravity(Gravity.CENTER);
        avatar.setBackground(surface(TINT, 16));
        avatar.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        return avatar;
    }

    private void enter(View view, int x, int y, long duration) {
        view.setAlpha(0f);
        view.setTranslationX(dp(x));
        view.setTranslationY(dp(y));
        view.animate().alpha(1f).translationX(0).translationY(0).setDuration(duration)
                .setInterpolator(ARRIVE).start();
    }

    private LinearLayout column() {
        LinearLayout layout = new LinearLayout(this);
        layout.setOrientation(LinearLayout.VERTICAL);
        return layout;
    }

    private void addSpaced(LinearLayout parent, View view, int spacing) {
        LinearLayout.LayoutParams margin = new LinearLayout.LayoutParams(-1, -2);
        margin.topMargin = dp(spacing);
        parent.addView(view, margin);
    }

    private TextView title(String text) {
        TextView title = label(text, 27, INK);
        title.setTypeface(boldFont);
        return title;
    }

    private TextView label(String text, int size, int color) {
        TextView view = new TextView(this);
        view.setTypeface(regularFont);
        view.setText(text);
        view.setTextSize(size);
        view.setTextColor(color);
        return view;
    }

    private Button button(String text, boolean primary, Runnable action) {
        Button button = new Button(this);
        button.setText(text);
        button.setTextColor(controlInk(primary));
        button.setAllCaps(false);
        button.setTextSize(14);
        button.setTypeface(mediumFont);
        button.setMinimumWidth(0);
        button.setMinWidth(0);
        button.setMinHeight(dp(48));
        button.setPadding(dp(13), 0, dp(13), 0);
        button.setBackgroundTintList(null);
        button.setBackground(controlBackground(primary));
        button.setOnClickListener(view -> action.run());
        return button;
    }

    private ImageButton iconButton(String description, int drawable, boolean primary, Runnable action) {
        ImageButton button = new ImageButton(this);
        button.setLayoutParams(new LinearLayout.LayoutParams(dp(48), dp(48)));
        button.setContentDescription(description);
        button.setTooltipText(description);
        button.setImageResource(drawable);
        button.setScaleType(ImageView.ScaleType.CENTER);
        button.setImageTintList(controlInk(primary));
        button.setBackgroundTintList(null);
        button.setBackground(controlBackground(primary));
        button.setPadding(0, 0, 0, 0);
        button.setOnClickListener(view -> action.run());
        return button;
    }

    private ColorStateList controlInk(boolean primary) {
        return new ColorStateList(new int[][]{new int[]{-android.R.attr.state_enabled}, new int[]{}},
                new int[]{DISABLED_INK, primary ? Color.WHITE : ACCENT});
    }

    private RippleDrawable controlBackground(boolean primary) {
        StateListDrawable shape = new StateListDrawable();
        shape.addState(new int[]{-android.R.attr.state_enabled}, surface(TINT, 14));
        shape.addState(new int[]{}, surface(primary ? ACCENT_FILL : TINT, 14));
        return ripple(shape, primary);
    }

    private EditText field(String placeholder, int inputType) {
        EditText text = new MotionEditText(this, this::fadeInNewText,
                () -> preferences().getBoolean(PREF_CARET, true), MOTION_FEEDBACK);
        text.setHint(placeholder);
        text.setInputType(inputType);
        text.setTypeface(regularFont);
        text.setTextSize(16);
        text.setTextColor(INK);
        text.setHintTextColor(PLACEHOLDER);
        text.setMinHeight(dp(48));
        text.setPadding(dp(12), dp(8), dp(12), dp(8));
        StateListDrawable shape = new StateListDrawable();
        GradientDrawable focused = surface(WHITE, 13);
        focused.setStroke(dp(1), ACCENT);
        shape.addState(new int[]{android.R.attr.state_focused}, focused);
        shape.addState(new int[]{}, card(PAPER, 13));
        text.setBackground(shape);
        return text;
    }

    private GradientDrawable card(int color, int radius) {
        GradientDrawable shape = surface(color, radius);
        shape.setStroke(dp(1), OUTLINE);
        return shape;
    }

    private LayerDrawable bookCard(int radius) {
        GradientDrawable page = new GradientDrawable(GradientDrawable.Orientation.TL_BR,
                new int[]{PAPER, WHITE});
        page.setCornerRadius(dp(radius));
        page.setStroke(dp(1), OUTLINE);
        LayerDrawable book = new LayerDrawable(new Drawable[]{
                card(OUTLINE, radius), card(SOFT_CARD, radius), page
        });
        book.setPaddingMode(LayerDrawable.PADDING_MODE_STACK);
        book.setLayerInset(0, 0, dp(4), 0, 0);
        book.setLayerInset(1, 0, dp(2), dp(1), dp(2));
        book.setLayerInset(2, 0, 0, dp(2), dp(4));
        return book;
    }

    private RippleDrawable ripple(android.graphics.drawable.Drawable content, boolean primary) {
        return new RippleDrawable(ColorStateList.valueOf(primary ? RIPPLE_PRIMARY : RIPPLE_ACCENT), content, null);
    }

    private GradientDrawable surface(int color, int radius) {
        GradientDrawable surface = new GradientDrawable();
        surface.setColor(color);
        surface.setCornerRadius(dp(radius));
        return surface;
    }

    private Typeface chatTypeface(int weight) {
        if (Build.VERSION.SDK_INT == 28) {
            return Typeface.create(Typeface.createFromAsset(getAssets(), "CascadiaNextSC.wght.ttf"), weight, false);
        }
        try {
            Font latin = new Font.Builder(getAssets(), "CascadiaCode.ttf").setFontVariationSettings("'wght' " + weight).build();
            Font chinese = new Font.Builder(getAssets(), "CascadiaNextSC.wght.ttf").setFontVariationSettings("'wght' " + weight).build();
            return new Typeface.CustomFallbackBuilder(new FontFamily.Builder(latin).build())
                    .addCustomFallback(new FontFamily.Builder(chinese).build())
                    .setSystemFallback("sans-serif").setStyle(new FontStyle(weight, FontStyle.FONT_SLANT_UPRIGHT)).build();
        } catch (IOException error) {
            throw new IllegalStateException("无法读取内置字体", error);
        }
    }

    private int dp(int value) { return Math.round(value * getResources().getDisplayMetrics().density); }
    private void toast(String text) { Toast.makeText(this, text, Toast.LENGTH_SHORT).show(); }
}
