package dev.dusk1ng.lanchat;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNull;

import org.json.JSONObject;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.annotation.Config;

/**
 * Regression test for the Android 2.0.0 login crash caused by JLS §15.25 ternary unboxing of
 * {@code null} when a pre-{@code bot-platform-v1} server omits {@code is_bot} in {@code dm_contacts}
 * or {@code dm_lookup}.
 */
@RunWith(RobolectricTestRunner.class)
@Config(sdk = 35)
public class FormalBotParseTest {
    @Test
    public void missingIsBotOnLegacyServerReturnsNullWithoutUnboxingNpe() throws Exception {
        JSONObject legacyUser = new JSONObject()
                .put("user_code", "B002")
                .put("username", "Bob");
        assertNull(MainActivity.parseFormalBot(legacyUser, false));
        assertNull(MainActivity.parseFormalBot(new JSONObject().put("is_bot", JSONObject.NULL), false));
        assertNull(MainActivity.parseFormalBot(null, false));
    }

    @Test
    public void missingIsBotOnBotPlatformServerDefaultsToFalse() throws Exception {
        JSONObject modernUser = new JSONObject()
                .put("user_code", "B002")
                .put("username", "Bob");
        assertEquals(Boolean.FALSE, MainActivity.parseFormalBot(modernUser, true));
        assertEquals(Boolean.FALSE, MainActivity.parseFormalBot(new JSONObject().put("is_bot", JSONObject.NULL), true));
    }

    @Test
    public void explicitIsBotFlagIsPreservedRegardlessOfServerCapability() throws Exception {
        assertEquals(Boolean.TRUE, MainActivity.parseFormalBot(new JSONObject().put("is_bot", true), false));
        assertEquals(Boolean.TRUE, MainActivity.parseFormalBot(new JSONObject().put("is_bot", true), true));
        assertEquals(Boolean.FALSE, MainActivity.parseFormalBot(new JSONObject().put("is_bot", false), false));
        assertEquals(Boolean.FALSE, MainActivity.parseFormalBot(new JSONObject().put("is_bot", false), true));
    }
}
