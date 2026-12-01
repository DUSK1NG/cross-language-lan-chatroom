package dev.dusk1ng.lanchat;

import static org.junit.Assert.assertTrue;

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
}
