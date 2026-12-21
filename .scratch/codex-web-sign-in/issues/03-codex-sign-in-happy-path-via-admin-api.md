# 03: Operator completes a Codex sign-in through the Admin API

**What to build:** With the Sign-in passphrase, the operator can start a Codex sign-in through the Admin API and receive the verification link and one-time code, once.

The server runs its own Codex App Server and starts the device-code login. It learns of approval from the App Server, verifies that the account is a ChatGPT account, and reports success on the status endpoint. While the session runs:
- the Codex collector's App Server is stopped;
- polls are deferred, not reported as errors;
- the Codex provider reports "signing in" with Last-known usage.

When the session ends, the collector starts a fresh App Server. After success it polls immediately.

The status endpoint is callable without the passphrase and never returns the link, code, or account details. In mock mode the Codex sign-in routes answer 404. Claude routes are untouched.

**Blocked by:** 01 (Operator confirms device-code sign-in), 02 (Shared Sign-in passphrase guard)

**Status:** ready-for-agent

- [ ] The existing fake Codex App Server gains scripted device-code login scenarios: returns link and code, completes with success after a delay and writes credentials, and switches the account it reports to ChatGPT
- [ ] Integration tests over real HTTP cover: refused without a passphrase file; wrong and right passphrase; start returns link and code while status never does; approval leads to succeeded and an immediate Codex poll by a freshly started collector App Server
- [ ] The collector publishes no error during a session and recovers afterwards
- [ ] Tests assert that the link, code, passphrase and App Server output are absent from responses and captured logs
- [ ] Mock mode answers 404; Claude sign-in tests still pass
- [ ] The Codex collector's module comment lists the methods the sign-in session adds
