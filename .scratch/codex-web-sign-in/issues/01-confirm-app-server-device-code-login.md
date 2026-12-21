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

**Exact steps for the operator.** v0.3.0 is deployed on the homelab (see ticket 07). Codex there was already signed out (`reauth_required`) before the deploy, so sign in first and run the cancel check afterwards. Use the Admin app. No terminal or hand-written JSON is needed, and nobody else may handle the code.

1. Real sign-in, criteria 1 and 2:
   - Open the Admin app and go to the Codex page.
   - Enter the Sign-in passphrase and press Start sign-in. It is the same one Claude uses, stored at `deploy/state/secrets/claude-signin/passphrase` on the host.
   - On your phone, open the link, sign in to your own ChatGPT account, and type the code.
   - **Pass:** within about 10 seconds the panel says "Signed in to Codex", and the Codex card shows fresh usage with no server restart.
2. If the panel says device-code login is off (criterion 4), enable "device code login" in ChatGPT Settings > Security, or ask the workspace admin, then repeat step 1.
3. Cancel check, criterion 3, once step 1 passed:
   - Press Start sign-in again. A link and a code appear. Do not open the link. Press Cancel sign-in.
   - Press Refresh now on the Codex card. **Pass:** the card still shows fresh usage, with no sign-in error.
4. If anything else fails, sign in from the terminal with `ssh local-ubuntu-server`, `cd ~/coding-usage-monitor-for-esp32tft` and `./scripts/auth.sh codex login`. That command clears the current Codex login before it shows a code.
5. Record pass or fail for each step here.
