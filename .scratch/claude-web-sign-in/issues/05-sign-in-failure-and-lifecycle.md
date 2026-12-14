# 05: Sign-in fails safely and cleans up

**What to build:** Every non-happy path of a sign-in ends predictably. Only one session at a time; the operator can cancel; an abandoned session expires after ten minutes; a wrong or expired code gives a plain failure and a retry is possible; if no link appears within 20 seconds the session fails with a message pointing to the terminal fallback; a sign-in whose credentials lack the permission to read usage or are not a claude.ai subscription login is rejected and the just-written credentials are deleted; repeated wrong passphrases are rate-limited with a lengthening lockout. Failure messages carry no account details. A server restart ends any session.

**Blocked by:** 04 (Sign-in happy path via Admin API)

**Status:** ready-for-agent

- [ ] Tests (fake `claude` modes: wrong code, no link, delayed link, hangs, missing scope, wrong auth method) cover each case above through the Admin API
- [ ] Cancel and expiry kill the child process and release the writer lock; second start while active is refused
- [ ] Rejected sign-ins leave no new credentials on disk and report a generic message
- [ ] Rate limiting and lockout are tested with a controllable clock or shortened settings
- [ ] No test or log shows the link, code, or passphrase
