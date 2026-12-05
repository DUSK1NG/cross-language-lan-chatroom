package dev.dusk1ng.lanchat;

import org.json.JSONException;
import org.json.JSONObject;

import java.nio.charset.StandardCharsets;

/** Requests for the account personas the server stores for the AstrBot plugin; limits match the server's. */
final class AccountPersona {
    static final int ID_MAX_BYTES = 256;
    static final int PROMPT_MAX_BYTES = 48 * 1024;
    static final int ERROR_MAX_BYTES = 1024;

    private AccountPersona() {}

    static JSONObject reference(String id) throws JSONException {
        return new JSONObject().put("persona_id", id);
    }

    /** {@code revision} is 0 for a persona that is not in the account yet, otherwise the revision last read. */
    static JSONObject saveRequest(String id, String botUserCode, String systemPrompt, String customErrorMessage,
                                  long revision) throws JSONException {
        if (id.isEmpty() || utf8Length(id) > ID_MAX_BYTES || id.codePoints().anyMatch(Character::isISOControl)) {
            throw new IllegalArgumentException("人格编号须为 1–256 字节的单行文字");
        }
        if (systemPrompt.strip().isEmpty() || utf8Length(systemPrompt) > PROMPT_MAX_BYTES) {
            throw new IllegalArgumentException("系统提示词须非空且不超过 48 KiB");
        }
        if (utf8Length(customErrorMessage) > ERROR_MAX_BYTES) {
            throw new IllegalArgumentException("自定义出错回复不超过 1 KiB");
        }
        JSONObject content = new JSONObject().put("persona_id", id).put("bot_user_code", botUserCode)
                .put("system_prompt", systemPrompt).put("custom_error_message", customErrorMessage);
        return ChatConnection.packet("bot_persona_save").put("revision", revision).put("content", content.toString());
    }

    private static int utf8Length(String text) {
        return text.getBytes(StandardCharsets.UTF_8).length;
    }
}
