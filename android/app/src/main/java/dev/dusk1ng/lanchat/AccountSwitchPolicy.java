package dev.dusk1ng.lanchat;

/**
 * Decides whether a login attempt switches to a different account than the locally saved one.
 *
 * <p>Switching accounts must tear the old session down <em>before</em> the new login is attempted:
 * otherwise the old account's push token stays registered against the server and its conversation
 * state stays in memory, so a failed new login still leaves the device receiving the previous
 * account's notifications. Only a genuinely different account requires that work — the same
 * username typed with different capitalisation keeps the existing session.
 */
public final class AccountSwitchPolicy {
    private AccountSwitchPolicy() {
    }

    /**
     * A server rejection only means the saved login has expired when this attempt used exactly the
     * saved credentials. Any other rejected attempt is a mistyped manual login and must not delete
     * the saved account's local data.
     */
    public static boolean isSavedLogin(String savedUsername, String savedPassword, String username, String password) {
        return savedUsername != null && savedPassword != null && username != null && password != null
                && savedUsername.equalsIgnoreCase(username) && savedPassword.equals(password);
    }

    /**
     * @param savedUsername username of the locally saved account, or {@code null} when there is none
     * @param newUsername   username being logged in
     * @return true when the new login targets a different account than the saved one
     */
    public static boolean shouldClean(String savedUsername, String newUsername) {
        return savedUsername != null
                && newUsername != null
                && !savedUsername.equalsIgnoreCase(newUsername);
    }
}
