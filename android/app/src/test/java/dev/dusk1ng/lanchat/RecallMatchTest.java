package dev.dusk1ng.lanchat;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.json.JSONException;
import org.json.JSONObject;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;

import java.time.Instant;

/** Two senders may use the same message id in different conversations; a recall must hit only its sender's message. */
@RunWith(RobolectricTestRunner.class)
public class RecallMatchTest {
    private static MainActivity.ChatMessage from(String author) {
        return new MainActivity.ChatMessage("m1", author, author, "hi", 0, Instant.parse("2026-12-01T01:00:00Z"), "", 0, false, null);
    }

    @Test
    public void recallWithASenderOnlyMatchesThatSendersMessage() {
        assertTrue(MainActivity.recalls(from("Alice1"), "m1", "alice1"));
        assertFalse(MainActivity.recalls(from("bobby2"), "m1", "alice1"));
        assertFalse(MainActivity.recalls(from("alice1"), "m2", "alice1"));
        // Older servers send no sender: match on the id alone, as before.
        assertTrue(MainActivity.recalls(from("bobby2"), "m1", ""));
    }

    @Test
    public void missingOrNullUserCodeMeansNoSender() throws JSONException {
        assertEquals("alice1", MainActivity.recalledBy(new JSONObject().put("user_code", "alice1")));
        assertEquals("", MainActivity.recalledBy(new JSONObject()));
        // optString would return the text "null" here and the recall would match nobody.
        assertEquals("", MainActivity.recalledBy(new JSONObject("{\"user_code\":null}")));
    }
}
