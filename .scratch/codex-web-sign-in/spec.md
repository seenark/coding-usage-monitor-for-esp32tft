Status: ready-for-agent

# Codex sign-in from the Admin app

Decision record: `docs/adr/0005-codex-sign-in-from-admin-app-via-app-server-device-code.md`. It widens ADR 0001 and reuses the Sign-in passphrase from ADR 0004. ADR 0003 applies to everything except the sign-in endpoints. **Provider sign-in**, **Sign-in passphrase**, **Last-known usage** and **Admin app** are defined in `CONTEXT.md`. The prior art is the Claude sign-in feature (`.scratch/claude-web-sign-in/spec.md`).

## Problem Statement

Today the operator can only perform a Codex Provider sign-in by SSH-ing to the homelab and running `./scripts/auth.sh codex login` in a terminal.

That command has three problems:
- It stops the live server.
- It needs an interactive terminal.
- It runs `codex login --device-auth`. Before that command even shows a code, it revokes and deletes the existing Codex login. A cancelled or expired attempt therefore leaves Codex signed out.

The operator must sign in again whenever OpenAI rejects the login's renewal. They want to do this from a browser, such as on a phone, without a terminal. Claude already offers this.

## Solution

The Admin app gets a "Codex sign-in" panel, next to the existing Claude one. The steps are:

1. The operator enters the Sign-in passphrase and presses Start.
2. The panel shows OpenAI's device verification link and a one-time code.
3. The operator opens the link on any device, signs in with their own ChatGPT account, and enters the code on OpenAI's page.
4. The panel notices approval by itself and reports success. Codex usage then refreshes with no restart.

The server drives the sign-in through its own instance of the official, unmodified Codex App Server, using its device-code login. As a result:
- No callback to the server is needed.
- The server relays no credential.
- A cancelled, expired, or failed attempt leaves the earlier Codex login working.

The terminal command stays as a fallback.

## User Stories

1. As the operator, I want a "Codex sign-in" panel in the Admin app, so that I can sign in to Codex without SSH.
2. As the operator, I want the Codex panel to require the same Sign-in passphrase as Claude, so that I keep only one secret and nobody who can reach the Admin app can take over my ChatGPT account.
3. As the operator, I want the Codex sign-in controls disabled with an explanation when no Sign-in passphrase is configured, so that the feature is never open by accident.
4. As the operator, I want wrong passphrase attempts on either panel to count toward one shared lockout, so that the passphrase cannot be guessed by alternating panels.
5. As the operator, I want to press Start and see the verification link and the one-time code, so that I can complete sign-in on any device.
6. As the operator, I want copy buttons for the link and the code, so that I can move them to my phone easily.
7. As the operator, I want a clear instruction to open the link, sign in to my own ChatGPT account, and enter the code there, so that I know what to do.
8. As the operator, I want the panel to show "waiting for approval" and then report success by itself, so that I never paste anything back.
9. As the operator, I want the Codex card to recover after success without restarting the server, so that I know it worked.
10. As the operator, I want the Codex card to show "signing in" during a sign-in, with Last-known usage, instead of an error, so that a normal sign-in does not look like a failure.
11. As the operator, I want to cancel a Codex sign-in in progress, so that I can start over after a mistake.
12. As the operator, I want an unapproved sign-in to end by itself after 15 minutes, matching the code's own lifetime, so that nothing is left running.
13. As the operator, I want only one Codex sign-in at a time, so that two sessions cannot fight over the credentials.
14. As the operator, I want a Codex sign-in and a Claude sign-in to be able to run at the same time, so that renewing one never blocks the other.
15. As the operator, I want a cancelled, expired, or failed sign-in to leave my earlier Codex login working, so that a mistake never signs me out.
16. As the operator, I want every failure message to say that my earlier login still works, so that I know whether usage will keep flowing.
17. As the operator, I want a specific message when device-code login is not enabled for my account or workspace, saying where to enable it, so that I can fix it myself.
18. As the operator, I want a specific message when 15 minutes pass without approval, so that I know to start again.
19. As the operator, I want any other failure to show a plain message with the terminal fallback command, so that a changed CLI does not leave me stuck.
20. As the operator, I want a sign-in that does not end in a ChatGPT subscription login to be treated as a failure, so that the server never reports success for a login it cannot use.
21. As the operator, I want the code to be shown once, at start, and never returned by the status endpoint, so that the code stays out of polled responses.
22. As the operator, I want a page reload during a sign-in to let me cancel and start again, so that a lost code is not a dead end.
23. As the operator, I want the link, the code, the passphrase, and the App Server's output never written to logs, so that credentials stay out of log aggregation.
24. As the operator, I want to sign in with a different ChatGPT account than before and have it simply replace the old one, so that switching accounts needs no extra step.
25. As the operator, I want Codex usage polled immediately after a successful sign-in, so that the card shows the new account's usage at once.
26. As the operator, I want Codex sign-in to work even when the Codex collector is disabled, without enabling it, so that collection stays my explicit choice.
27. As the operator, I want the Codex card to link to the panel when it reports it is not signed in or its renewal was rejected, so that I know when to sign in again.
28. As the operator, I want the panel to show no login end date for Codex, so that I am not shown a date the provider does not give.
29. As the operator, I want the terminal fallback `./scripts/auth.sh codex login` to keep working and its docs to say not to run it during a web sign-in, so that I always have a way in.
30. As the operator, I want existing Claude sign-in behaviour and routes untouched, so that this feature carries no risk to it.
31. As the operator, I want Codex collection to read the same credential store afterward, so that renewal by the Codex App Server is unchanged.
32. As a front-end developer, I want the mock API to serve the Codex sign-in endpoints, so that I can build the panel without a live server.
33. As a maintainer, I want mock mode to answer 404 for the Codex sign-in routes, so that mock mode never touches real credentials.
34. As a maintainer, I want the docs to describe the web flow first, the device-code requirement, and the terminal flow as fallback, so that the operator knows what to expect.
35. As a maintainer, I want the first ticket to be a real sign-in by the operator on the homelab, so that the unverified App Server behaviour is confirmed before the rest is built.

## Implementation Decisions

- **Approach (ADR 0005):** a Codex sign-in session spawns its own `codex app-server`. It uses the same pinned binary, the same `CODEX_HOME`, the same configuration overrides (file credential store, ChatGPT-only login, the same SQLite home) and the same cleaned environment as the Codex collector. It speaks the same JSONL protocol: initialize, then initialized, then `account/login/start` with `type: "chatgptDeviceCode"`. The response's `verificationUrl` and `userCode` are returned once to the caller of start. The session never uses `codex login`, browser login, API keys, or copied credentials.
- **Protocol scope:** besides the collector's methods, only `account/login/start` (device-code variant only), `account/login/cancel`, and `account/read` (to verify) are sent, and only by the sign-in session. The collector's own protocol use is unchanged. The sign-in session reads `account/login/completed` notifications and ignores others. Like the collector, it refuses to answer any server-to-client request.
- **Session state machine:** it is per provider and independent from Claude's. The states are idle, starting, awaiting approval, succeeded, failed, and cancelled.
  - There is no separate verifying phase that the operator acts on. Verification happens inside the transition from awaiting approval.
  - Only one Codex session runs at a time. A second start while one is active is refused as busy.
  - A session ends after 15 minutes, on cancel, on success, or on failure. In every case the sign-in App Server is stopped.
  - A server restart ends any session.
- **Outcome:** success requires `account/login/completed` with `success: true`, followed by `account/read` on the same App Server returning an account of type `chatgpt`. Anything else is a failure.
- **Failure codes:** these are exposed by the status endpoint.
  - `not_enabled`: the start request was rejected with `invalid_request`, meaning device-code login is off for the account or workspace.
  - `expired`: no approval within 15 minutes.
  - `failed`: everything else, including a non-ChatGPT account, a broken protocol, or the App Server failing to start or to return a code within the start timeout.

  Every failure leaves the earlier login in place. The server deletes no credentials, because the App Server writes only on success.
- **Cancel:** sends `account/login/cancel` with the session's login id, then stops the sign-in App Server. It is allowed while awaiting approval.
- **Collector exclusion:**
  - On start, the Codex collector's App Server is stopped. If a poll is in flight, start waits a bounded time and is refused as busy if the poll does not finish.
  - While a session is active, Codex polls are deferred, using the same "deferred, not a failure" result Claude uses. The Codex card shows a distinct "signing in" state with Last-known usage.
  - When the session ends for any reason, the collector spawns a fresh App Server. After success it polls immediately, so the new tokens or new account are read from disk. This is required: a running App Server does not adopt another process's change of account.
  - With the Codex collector disabled, sign-in still works, and no poll is triggered.
- **Account change:** signing in to a different ChatGPT account replaces the old one without confirmation. No cache is cleared; the immediate poll replaces Last-known usage.
- **Sign-in passphrase:** this is the existing secret file, unchanged in location and creation. One lockout state is shared by both providers' sign-in endpoints. The existing constant-time compare is reused, and the passphrase is never sent in a URL.
- **Endpoints (JSON, same origin, no CORS):** they mirror Claude's under a Codex prefix.
  - **Status:** callable without the passphrase. It returns whether sign-in is available, the session state, and the failure code. It never returns the link, the code, or account details, and it has no login end date.
  - **Start:** requires the passphrase. It returns the verification link and the code, once.
  - **Cancel:** requires the passphrase.

  There is no code-submit endpoint. Claude routes are untouched. In mock mode every Codex sign-in route answers 404.
- **Logging:** the link, code, passphrase, login id, and the sign-in App Server's stdout and stderr are never logged or put in error values. The App Server's stderr is discarded, as in the collector. Only coarse state transitions and failure codes are logged.
- **Web UI:**
  - A "Codex sign-in" panel on the Codex provider page reuses the Claude panel's structure, components and validation helpers. Shared parts are extracted only where both panels then use them.
  - Panel states: unavailable (no passphrase file), idle with a passphrase field and Start, link plus code with copy buttons and a waiting message, success, failure with the specific or generic message and the fallback command, and lockout.
  - The panel learns the outcome by polling the status endpoint on the existing 10-second cadence.
  - It shows no login end date.
  - The Codex card shows "signing in" during a session and links to the panel when Codex reports unauthenticated or a rejected renewal.
  - The mock API serves the three Codex endpoints.
- **Distribution:** no image change. The `server` image already carries the pinned Codex 0.161.0, which has the device-code login variant. The version stays pinned.
- **Fallback:** `scripts/auth.sh codex login` and its docs remain. The docs state that it must not run while a web sign-in is active, that it still stops the server first, and that it clears the existing login before showing a code.
- **Docs:** `docs/AUTH.md` and the README sign-in step describe the Codex web flow first:
  - that device-code login must be enabled in ChatGPT security settings or by the workspace admin, with the official guide link;
  - that the passphrase is shared with Claude;
  - the terminal flow as fallback.

  `CONTEXT.md` is already updated, and the Codex collector's module comment lists the added methods.
- **Deploy:** release by pushing a version tag so that the existing workflow publishes images, then update the homelab as recorded in the local deploy notes. The operator performs every real sign-in; no agent signs in or handles the code.

## Testing Decisions

- **One seam:** the Admin API over real HTTP, like the existing Claude sign-in integration tests. Those tests use a real server on loopback, real schedulers and settings, and a real credentials directory.
  - The `codex` executable is the existing scripted fake App Server binary used by the Codex protocol tests, extended with scenarios for the login methods.
  - It is selected through the same Codex binary setting the production code uses.
  - No test reaches into the session state machine or protocol code directly.
- **Fake App Server additions:** answers `account/login/start` with a link and code, or with an `invalid_request` error. It can emit `account/login/completed` success or failure after a delay, or never. It honours `account/login/cancel`. On success it writes a credentials file and switches `account/read` to a ChatGPT account, or a non-ChatGPT account for that failure case. It records launches, received methods, and its pid for kill checks, as the existing audit files do.
- **A good test** drives the Admin API as an operator would, and asserts only external behaviour:
  - status codes and documented JSON fields;
  - credentials on disk;
  - what the Codex provider reports;
  - that the sign-in App Server process is gone;
  - that secrets are absent from responses and captured logs.

  It does not assert internal state names beyond what the status endpoint documents.
- **Cases to cover:**
  - disabled without a passphrase file;
  - wrong and right passphrase, and a lockout shared with Claude endpoints;
  - start returns link and code, and status never does;
  - approval leads to succeeded, a fresh collector App Server, and an immediate poll;
  - `not_enabled` on start;
  - 15-minute expiry (shortened through timings);
  - cancel sends cancel and kills the process;
  - a second start while active is refused;
  - Codex and Claude sessions run at the same time;
  - a non-ChatGPT account counts as failure;
  - a failure leaves the pre-existing credentials file byte-identical;
  - the collector defers during a session (no error published, card state "signing in") and recovers after it;
  - sign-in works with the collector disabled and triggers no poll;
  - mock mode answers 404;
  - link, code, and passphrase never appear in any response or log.
- **Prior art:** the Claude sign-in integration tests (harness, log capture, process checks) and the Codex protocol tests (fake App Server, scenario file, audit log).
- **Web panel:** unit tests in the existing front-end test style for state-to-UI mapping and passphrase validation, mirroring the Claude sign-in tests. There is no new test seam. Check the panel visually in a real browser against the mock API before release.
- **Not automated:** a real device-code sign-in through App Server 0.161.0, and the claim that a cancelled attempt leaves the earlier login intact. Both are checked once by the operator on the homelab in the first ticket.

## Out of Scope

- Any other Codex sign-in method: `codex login` (with or without `--device-auth`) driven from the web, browser login with a localhost callback, relaying callback URLs, API keys, access tokens, or copying `auth.json`.
- Upgrading Codex from 0.161.0 or changing the collector's protocol pin.
- A Codex login end date, renewal warnings, or predicting refresh-token expiry.
- Merging Claude and Codex sign-in routes, or moving the passphrase file.
- Multi-user or multi-account Codex, or exposing sign-in to anyone but the single operator.
- A general Admin app login (ADR 0003 stands for everything else).
- Changing how Codex usage is read or refreshed, or the refresh interval.
- Automating the real sign-in, or handling the operator's code in any agent or CI step.

## Further Notes

- **Unverified assumptions, from reading `openai/codex` `rust-v0.161.0`:**
  - App Server device-code login works for this account.
  - It writes credentials the collector reads.
  - It does not clear the earlier login before success.

  The first ticket is a real sign-in by the operator on the homelab that confirms all three, plus a cancel mid-way. If any fails, revisit this spec before building the rest.
- **Rotation risk:** refresh tokens are single-use. Two processes renewing the same login invalidate it, which is why the collector's App Server is stopped for the whole session.
- **Device-code login** is labelled beta by OpenAI, must be enabled per account or workspace, and may change.
- **Deployment target and steps:** local `deploy.md` (git-ignored).
- **Suggested slicing:**
  1. Operator check on the homelab.
  2. Fake App Server login scenarios and the server sign-in endpoints, with collector exclusion and tests.
  3. Admin panel, card state, and mock API.
  4. Docs and release.
