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
