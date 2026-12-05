package dev.dusk1ng.lanchat;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.json.JSONException;
import org.json.JSONObject;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;

import java.io.IOException;
import java.util.concurrent.atomic.AtomicReference;

/** A hostile or broken server must not be able to crash the reader thread with one frame. */
@RunWith(RobolectricTestRunner.class)
public class ChatConnectionTest {

    @Test
    public void deeplyNestedFrameIsAnIOException() throws InterruptedException {
        // The largest frame the transport accepts, all opening brackets.
        String frame = "[".repeat(65536);
        AtomicReference<Throwable> thrown = new AtomicReference<>();
        // A small stack makes the recursive parser overflow on every JVM, as it does on a phone's reader thread.
        Thread reader = new Thread(null, () -> {
            try {
                ChatConnection.parse(frame);
            } catch (Throwable error) {
                thrown.set(error);
            }
        }, "reader", 256 * 1024);
        reader.start();
        reader.join();
        assertTrue(String.valueOf(thrown.get()), thrown.get() instanceof IOException);
    }

    @Test
    public void loginFailureUsesStructuredErrorCodeAndKeepsLegacyFallback() throws JSONException {
        // New server: error_code=invalid_credentials classifies as AuthenticationException even if content wording changes.
        IOException structuredAuth = ChatConnection.loginFailure(new JSONObject()
                .put("type", "login_error")
                .put("error_code", "invalid_credentials")
                .put("content", "账号凭据已失效"));
        assertTrue(structuredAuth instanceof ChatConnection.AuthenticationException);

        // Structured non-auth errors never misclassify as AuthenticationException and map to Chinese even if content is English.
        IOException rateLimited = ChatConnection.loginFailure(new JSONObject()
                .put("type", "login_error")
                .put("error_code", "rate_limited")
                .put("content", "too many requests"));
        assertFalse(rateLimited instanceof ChatConnection.AuthenticationException);
        assertEquals("操作过于频繁，请稍后再试", MainActivity.errorText(rateLimited));

        IOException sessionLimit = ChatConnection.loginFailure(new JSONObject()
                .put("type", "login_error")
                .put("error_code", "session_limit")
                .put("content", "该账号同时在线设备数已达上限"));
        assertFalse(sessionLimit instanceof ChatConnection.AuthenticationException);
        assertEquals("该账号同时在线设备数已达上限", MainActivity.errorText(sessionLimit));

        // Legacy server without error_code still classifies the exact Chinese credential error.
        IOException legacyAuth = ChatConnection.loginFailure(new JSONObject()
                .put("type", "login_error")
                .put("content", "用户名或密码不正确"));
        assertTrue(legacyAuth instanceof ChatConnection.AuthenticationException);
    }
}
