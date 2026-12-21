# 06: Docs for Codex sign-in from the Admin app

**What to build:** The auth guide and the README sign-in step describe the Codex web flow first. They cover:
- that device-code login must be enabled in ChatGPT security settings or by the workspace admin, with the official guide link;
- that the Sign-in passphrase is shared with Claude;
- that a failed or cancelled web sign-in keeps the earlier login.

The terminal command stays as the fallback. Its docs warn not to run it during a web sign-in, and that it stops the server and clears the existing Codex login before showing a code.

**Blocked by:** 04 (Codex sign-in failures and lifecycle), 05 (Codex sign-in panel)

**Status:** ready-for-agent

- [ ] Auth guide and README updated in the existing language and style
- [ ] Operations doc mentions the Codex "signing in" card state if it lists card states
- [ ] Docs name ADR 0005
