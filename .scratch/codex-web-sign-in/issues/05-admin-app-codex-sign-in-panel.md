# 05: Codex sign-in panel and card state in the Admin app

**What to build:** The Codex provider page in the Admin app gets a "Codex sign-in" panel, matching the Claude panel's look and components. Panel states:
- unavailable (no passphrase file);
- idle, with a passphrase field and Start;
- the verification link and code, each with a copy button, and a "waiting for approval" message;
- success;
- failure, with the specific message for `not_enabled` (where to enable device-code login) or `expired`, or the generic message with the terminal fallback command. Every failure message says the earlier login still works;
- lockout.

The panel learns the outcome by polling the status endpoint on the existing cadence, and shows no login end date. The Codex card shows "signing in" during a session, and links to the panel when Codex reports it is not signed in or its renewal was rejected. The mock API serves the three Codex endpoints. Parts are shared with the Claude panel only where both then use them.

**Blocked by:** 03 (Codex sign-in happy path, which fixes the API contract)

**Status:** ready-for-agent

- [ ] Front-end unit tests, in the existing sign-in test style, cover state-to-UI mapping, including each failure code, and passphrase validation
- [ ] The Claude panel's behaviour and its tests are unchanged
- [ ] Visual check in a real browser against the mock API, covering every panel state and the card's signing-in state
