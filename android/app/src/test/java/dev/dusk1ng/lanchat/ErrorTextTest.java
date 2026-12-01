package dev.dusk1ng.lanchat;

import static org.junit.Assert.assertEquals;

import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;

import java.io.IOException;
import java.net.UnknownHostException;

/** Error toasts show the app's own Chinese text, never a platform message with hosts or class names. */
@RunWith(RobolectricTestRunner.class)
public class ErrorTextTest {

    @Test
    public void platformTextNeverReachesTheScreen() {
        assertEquals("找不到服务器，请检查地址和网络",
                MainActivity.errorText(new UnknownHostException("Unable to resolve host \"chat.example.com\"")));
        assertEquals("请稍后重试",
                MainActivity.errorText(new IOException("unexpected end of stream on Connection{203.0.113.5:443}")));
        assertEquals("服务器端口不正确", MainActivity.errorText(new IOException("服务器端口不正确")));
    }
}
