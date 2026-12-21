# 04: Codex sign-in failures, cancel, expiry and concurrency

**What to build:** Every way a Codex sign-in can end other than success behaves as the spec says, and none of them touches the earlier login.
- `not_enabled` when device-code login is off.
- `expired` after 15 minutes without approval.
- `failed` for everything else, including a non-ChatGPT account and an App Server that cannot start or give a code in time.
- Cancel works while awaiting approval: it cancels the login and stops the sign-in App Server.
- Only one Codex session runs at a time. A Claude and a Codex session can run together.
- Wrong passphrases on either provider's endpoints count toward one lockout.
- With the Codex collector disabled, sign-in still works and triggers no poll.

**Blocked by:** 03 (Codex sign-in happy path)

**Status:** ready-for-agent

- [ ] Fake App Server scenarios added: start rejected with `invalid_request`, completion with failure, never completes, cancel honoured, non-ChatGPT account after completion
- [ ] Integration tests cover each failure code. After every failure, the pre-existing credentials file is byte-identical
- [ ] Integration tests cover: cancel ends the sign-in App Server process; expiry with shortened timings; a second start refused as busy; Codex and Claude sessions at the same time; lockout shared across both providers' endpoints; collector disabled with no poll after success
- [ ] After every ending, the collector resumes polling with a fresh App Server
