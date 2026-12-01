package dev.dusk1ng.lanchat;

import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;

import java.time.Instant;

/** Our own sent bubble must survive the server's echo, which carries the server's timestamp. */
@RunWith(RobolectricTestRunner.class)
public class MessageEchoTest {
    private static final Instant SENT = Instant.parse("2026-12-01T01:00:00Z");

    private static MainActivity.ChatMessage message(String text, Instant time, String delivery, String name, long revision) {
        return new MainActivity.ChatMessage("m1", "alice", name, text, 0, time, delivery, revision, false, null);
    }

    @Test
    public void echoWithServerTimeAndNameOnlyRefreshesTheVisibleBubble() {
        MainActivity.ChatMessage local = message("hi", SENT, "sending", "alice", 0);
        MainActivity.ChatMessage echo = message("hi", SENT.plusSeconds(3), "", "Alice Chen", 0);
        assertTrue(MainActivity.updatesInPlace(local, echo, true));
        // An edit changes what the bubble shows, so the list is rebuilt.
        assertFalse(MainActivity.updatesInPlace(local, message("hi!", SENT.plusSeconds(3), "", "alice", 1), true));
        // Only our own echoes get this treatment.
        assertFalse(MainActivity.updatesInPlace(local, echo, false));
    }

    @Test
    public void messageJustSentIsAppendedEvenWhenThePhoneClockIsBehind() {
        MainActivity.ChatMessage last = message("later", SENT.plusSeconds(60), "", "bob", 0);
        MainActivity.ChatMessage sent = message("hi", SENT, "sending", "alice", 0);
        assertTrue(MainActivity.appendsAtEnd(sent, last, true, true));
        assertFalse(MainActivity.appendsAtEnd(sent, last, true, false));
        assertFalse(MainActivity.appendsAtEnd(sent, last, false, true));
    }
}
