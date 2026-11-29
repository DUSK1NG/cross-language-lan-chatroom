package dev.dusk1ng.lanchat;

import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

/**
 * Account switching must be decided by identity, not by the exact spelling of the username.
 * A false negative here leaves the previous account's push token and session alive.
 */
public class NotificationAccountSwitcherTest {

    @Test
    public void differentAccountRequiresCleanup() {
        assertTrue(AccountSwitchPolicy.shouldClean("alice", "bob"));
    }

    @Test
    public void caseDifferenceIsStillADifferentAccount() {
        // "Alice" was saved, "bob" is being logged in: different people, so clean up.
        assertTrue(AccountSwitchPolicy.shouldClean("Alice", "bob"));
    }

    @Test
    public void sameAccountWithDifferentCaseKeepsTheSession() {
        assertFalse(AccountSwitchPolicy.shouldClean("alice", "ALICE"));
        assertFalse(AccountSwitchPolicy.shouldClean("alice", "alice"));
    }

    @Test
    public void missingSavedOrNewAccountNeverTriggersCleanup() {
        assertFalse(AccountSwitchPolicy.shouldClean(null, "bob"));
        assertFalse(AccountSwitchPolicy.shouldClean("alice", null));
        assertFalse(AccountSwitchPolicy.shouldClean(null, null));
    }
}
