# 01: Operator confirms device-code sign-in through the Codex App Server

**What to build:** A one-time manual check that the design's central assumptions hold with the pinned Codex 0.161.0 inside the `server` image, run by the operator. No agent signs in or handles the code.

The operator stops the live server and starts `codex app-server` over stdio. It uses the same `CODEX_HOME`, configuration overrides and environment as the Codex collector. The operator then sends initialize, initialized and `account/login/start` with `type: "chatgptDeviceCode"`, opens the returned verification link on a phone, enters the code, and watches for `account/login/completed`. A second run is cancelled mid-way with `account/login/cancel`.

**Blocked by:** None (can start immediately)

**Status:** ready-for-human

- [ ] Start returns a verification link and a one-time code, and needs no localhost callback
- [ ] After approval, `account/login/completed` reports success, `account/read` reports a ChatGPT account, and the restarted Codex collector reads usage with the new credentials
- [ ] A cancelled attempt leaves the earlier login working: the credentials file is unchanged and the collector still reads usage
- [ ] If device-code login is off, the exact error shape returned by start is recorded, so the `not_enabled` mapping can be built from it
- [ ] Result recorded under `## Comments`. If any check fails, work stops and the spec is revisited before ticket 03 starts

## Comments

**Evidence gathered without any account (2026-12-21, real Codex 0.161.0 App Server on macOS, same args and environment as the collector, throwaway `CODEX_HOME`):**
- `account/login/start {"type":"chatgptDeviceCode"}` returned `type`, `loginId`, `verificationUrl` (`https://auth.openai.com/codex/device`) and a `userCode` shaped `XXXX-XXXXX`. No localhost callback was involved.
- `account/login/cancel` returned `{"status":"canceled"}`, followed by `account/login/completed` with `success:false` and `error:"Login was not completed"`.
- A placeholder `auth.json` that was present before start was byte-identical after start and cancel.

This confirms start, the response shape and cancel. It does NOT confirm that a real approval writes credentials the collector can use.

**Exact steps for the operator, once the release is deployed.** Use the Admin app. No terminal or hand-written JSON is needed, and nobody else may handle the code.

1. Open the Admin app and go to the Codex page. Note that the Codex card shows recent usage.
2. Cancel check, criterion 3:
   - Enter the Sign-in passphrase (`deploy/state/secrets/claude-signin/passphrase` on the host, shared with Claude) and press Start sign-in.
   - A link and a code appear. Do not open the link. Press Cancel.
   - Press Refresh on the Codex card, or wait up to 5 minutes. **Pass:** the card shows fresh usage, with no sign-in error.
3. Real sign-in, criteria 1 and 2:
   - Press Start sign-in again.
   - On your phone, open the link, sign in to your own ChatGPT account, and type the code.
   - **Pass:** within about 10 seconds the panel says the sign-in succeeded, and the Codex card shows fresh usage with no server restart.
4. If the panel says device-code login is off (criterion 4), enable "device code login" in ChatGPT Settings > Security, or ask the workspace admin, then repeat step 3.
5. If anything else fails, sign in from the terminal with `ssh local-ubuntu-server`, `cd ~/coding-usage-monitor-for-esp32tft` and `./scripts/auth.sh codex login`. Note that this clears the current Codex login before it shows a code.
6. Record pass or fail for each step here.
