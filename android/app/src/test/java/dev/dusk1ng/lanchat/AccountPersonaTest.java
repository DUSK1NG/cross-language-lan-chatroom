package dev.dusk1ng.lanchat;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertThrows;

import org.json.JSONException;
import org.json.JSONObject;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;

import java.io.IOException;

@RunWith(RobolectricTestRunner.class)
public class AccountPersonaTest {

    private static JSONObject save(String id, String prompt, String error) throws JSONException {
        return AccountPersona.saveRequest(id, "botaa", prompt, error, 3);
    }

    @Test
    public void saveRequestCarriesTheRevisionAndAllFields() throws JSONException {
        JSONObject request = AccountPersona.saveRequest("工作助手", "botaa", "提示词", "出错了", 3);
        JSONObject content = new JSONObject(request.getString("content"));
        assertEquals("bot_persona_save", request.getString("type"));
        assertEquals(3, request.getLong("revision"));
        assertEquals("工作助手", content.getString("persona_id"));
        assertEquals("botaa", content.getString("bot_user_code"));
        assertEquals("提示词", content.getString("system_prompt"));
        assertEquals("出错了", content.getString("custom_error_message"));
    }

    @Test
    public void limitsAreMeasuredInUtf8BytesLikeTheServer() throws JSONException {
        save("é".repeat(128), "x", "é".repeat(512));
        save("a", "é".repeat(24576), "");
        assertThrows(IllegalArgumentException.class, () -> save("", "x", ""));
        assertThrows(IllegalArgumentException.class, () -> save("é".repeat(128) + "a", "x", ""));
        assertThrows(IllegalArgumentException.class, () -> save("a\nb", "x", ""));
        assertThrows(IllegalArgumentException.class, () -> save("a", " \n", ""));
        assertThrows(IllegalArgumentException.class, () -> save("a", "é".repeat(24576) + "a", ""));
        assertThrows(IllegalArgumentException.class, () -> save("a", "x", "é".repeat(512) + "a"));
    }

    @Test
    public void frameThatOrgJsonEncodesAboveTheLimitIsRejectedBeforeSending() throws JSONException, IOException {
        // 16 KiB of "/" is within the server's prompt limit; org.json escapes it, and the escaped text is escaped again inside content.
        JSONObject request = save("a", "/".repeat(AccountPersona.PROMPT_MAX_BYTES), "");
        assertThrows(IOException.class, () -> ChatConnection.encode(request));
        ChatConnection.encode(save("a", "x".repeat(AccountPersona.PROMPT_MAX_BYTES), ""));
    }
}
