# 04: Operator completes a Claude sign-in through the Admin API

**What to build:** The Admin API lets the operator, with the Sign-in passphrase, start a sign-in and receive the Claude authorize link, then submit the code Anthropic shows. The server drives the unmodified CLI behind the scenes, verifies the result (claude.ai subscription login, configured directory, permission to read usage), makes the Claude provider poll immediately, and reports success. While a session runs it holds the Claude credential writer lock and the provider reports "signing in", not an error. Endpoints refuse everything unless a passphrase file exists. The status endpoint never returns the link, code, or any credential. The link, code, passphrase, and CLI output never appear in logs or responses.

**Blocked by:** 02 (Operator confirms code via stdin), 03 (Sign-in passphrase from setup)

**Status:** ready-for-agent

- [ ] Integration tests over real HTTP using a scripted fake `claude` cover: disabled without a passphrase file; wrong and right passphrase; start returns the link and not the code; submit code success replaces credentials and Claude recovers without restart
- [ ] Collector does not error while a session holds the writer lock and recovers afterwards
- [ ] Tests assert the link, code, passphrase, and CLI output are absent from responses and captured logs
- [ ] Verification after exit accepts only a claude.ai login in the configured directory
- [ ] Codex behaviour and existing Admin API routes are unchanged; existing tests still pass
