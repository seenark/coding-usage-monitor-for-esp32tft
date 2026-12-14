Status: ready-for-agent

# Claude sign-in from the Admin app

Research: `.scratch/claude-web-login-research.md`. Decision record: `docs/adr/0004-claude-sign-in-from-admin-app-by-driving-official-cli.md`. Terms **Provider sign-in** and **Sign-in passphrase** are defined in `CONTEXT.md`. ADR 0003 (Admin app has no login of its own) applies to everything except the sign-in endpoints.

## Problem Statement

The operator can only perform a Claude Provider sign-in by SSH-ing to the homelab and running `./scripts/auth.sh claude login` in a terminal. That stops the live server, needs an interactive terminal, and must be repeated whenever the Claude login expires or refresh is rejected, which Anthropic says happens on a fixed date even with continuous use. The operator wants to do this from a browser, such as on a phone, without a terminal.

## Solution

The Admin app gets a "Claude sign-in" panel. The operator enters the Sign-in passphrase, presses Start, and the Admin app shows the Claude authorize link. The operator opens it, signs in with their own subscription account, copies the code Anthropic shows, and pastes it into the panel. The server hands the code to the official, unmodified `claude auth login` and, on success, Claude usage starts flowing again with no restart. The panel also shows when the current login ends, so the operator can renew before it expires. The terminal command stays as a fallback.

## User Stories

1. As the operator, I want a "Claude sign-in" panel in the Admin app, so that I can sign in without SSH.
2. As the operator, I want the panel to require a Sign-in passphrase, so that someone who can reach the Admin app cannot take over my Claude account.
3. As the operator, I want the sign-in controls disabled with an explanation when no Sign-in passphrase is configured, so that the feature is never open by accident.
4. As the operator, I want `scripts/setup.sh` to generate the Sign-in passphrase as a private secret file and show it once, so that I do not have to invent or store one insecurely.
5. As the operator, I want to press Start and see the Claude authorize link, so that I can open it on any device.
6. As the operator, I want a clear instruction to copy the code Anthropic shows and paste it into the panel, so that I know what to do on the phone.
7. As the operator, I want to paste the code and submit, so that the server completes the sign-in.
8. As the operator, I want a success message and the Claude card to recover without restarting the server, so that I know it worked.
9. As the operator, I want the panel to show when my Claude login ends and warn me ahead of time, so that I can renew before the card breaks.
10. As the operator, I want the Claude card to show "signing in" during a sign-in instead of an error, so that a normal sign-in does not look like a failure.
11. As the operator, I want to cancel a sign-in in progress, so that I can start over after a mistake.
12. As the operator, I want an abandoned sign-in to expire by itself after ten minutes, so that nothing is left running.
13. As the operator, I want only one sign-in at a time, so that two sessions cannot fight over the credentials.
14. As the operator, I want a wrong or expired code to produce a plain failure message and let me retry, so that a typo is not a dead end.
15. As the operator, I want a sign-in whose account lacks the permission needed to read usage, or is not a claude.ai subscription login, to be rejected and not kept, so that the server never holds credentials it cannot use.
16. As the operator, I want the failure message to not reveal account details, so that nothing sensitive appears in the browser or logs.
17. As the operator, I want a clear message pointing to `./scripts/auth.sh claude login` when the link does not appear within 20 seconds, so that a changed CLI does not leave me stuck.
18. As the operator, I want the terminal fallback to keep working and its documentation to say not to run it during a web sign-in, so that I always have a way in.
19. As the operator, I want the authorize link, code, and CLI output never written to logs or returned by the status endpoint, so that credentials stay out of log aggregation.
20. As the operator, I want a wrong passphrase attempt to be rate-limited, so that it cannot be guessed over the network.
21. As the operator, I want Claude collection to keep working with the same credentials format afterward, so that refresh behaviour is unchanged.
22. As the operator, I want existing Codex behaviour untouched, so that this feature carries no risk to it.
23. As a maintainer, I want the Claude Code version in the image pinned and checksummed, so that the sign-in behaviour I tested is the behaviour deployed.
24. As a maintainer, I want the docs to state that sign-in is a gray area under Anthropic's policy and is for a single operator on a private network, so that nobody exposes it to other users.
25. As a maintainer, I want a deploy procedure recorded locally, so that rolling this out is repeatable.

## Implementation Decisions

- **Approach (ADR 0004):** the server runs the unmodified `claude auth login` as a child process with piped stdio, extracts the authorize URL it prints, accepts the pasted code, writes it to the child's stdin, and waits for exit. No custom OAuth client, no `claude setup-token`, no cookies, no copying credentials from another machine.
- **Sign-in session:** a single in-process state machine: idle, awaiting link, awaiting code, verifying, succeeded, failed, cancelled. Only one session at a time. A session ends after 10 minutes, on cancel, on success, or on failure, and the child process is killed in every case except success. A server restart ends any session.
- **Writer exclusion:** a session holds the existing Claude credential writer lock for its whole lifetime, so a collector poll cannot refresh or write credentials during the CLI's write. The Claude provider reports a distinct "signing in" state during that time. The collector must not turn a held lock into an error.
- **Environment for the child:** runs with the Claude config directory, no API-key or token environment variables, telemetry and auto-update off, a no-op browser command, and no inherited stdin or TTY. It never passes `--console`.
- **Link discovery:** the first line starting with `https://claude.ai/oauth/authorize` on the child's output. If none appears within 20 seconds, the session fails with a message directing the operator to the terminal fallback. No automatic retry.
- **Verification after exit 0:** run `claude auth status` and accept only `authMethod == claude.ai` with a configuration directory equal to the configured one (same rule as the existing status check), then load the credentials through the existing credential reader and require the `user:profile` scope. Any failure deletes the credentials just written (restoring none) and reports a generic failure. Credentials left from before a failed attempt are not restored; the earlier login is replaced by the CLI at the moment it succeeds.
- **After success:** the Claude provider is triggered to poll immediately and the panel reads the login end date from `claude auth status` (`loginExpiresAt`). Enabling Claude collection remains an explicit operator setting, unchanged.
- **Sign-in passphrase:** read from a private secret file in the server's secrets area, created by `scripts/setup.sh` (random, mode 0600, owned by the host user, shown once). If the file is absent, all sign-in endpoints refuse and the panel says so. Comparison is constant-time. Failed attempts are rate-limited per server (not per IP, since the server sits behind a tunnel), with a lockout that lengthens. The passphrase is sent as a request header or body field, never in a URL.
- **Endpoints (JSON, same origin, no CORS):** status (whether sign-in is available, current session state, login end date; never returns the link, code, or any credential field except the end date), start, submit-code, cancel. Start returns the link once. The status endpoint is the only one callable without the passphrase, and it carries no secret. These are the only Admin app routes that require authentication; ADR 0003 otherwise stands.
- **Logging:** the link, code, passphrase, and the child's stdout and stderr are never logged or put in error messages. Only coarse state transitions and an error code are logged.
- **Distribution of `claude`:** the pinned Claude Code binary is added to the `server` image, so the server can spawn it directly. Its version moves from 2.1.293 to 2.1.337 (needed for the login end date, available from 2.1.318). New download URLs and SHA-256 checksums are taken from Anthropic's release channel for amd64 and arm64 and recorded in the Dockerfile. The `auth` image keeps its `claude` binary for the fallback, at the same version. The server's configured path to `claude` is an environment setting with a sensible default, like the Codex binary path.
- **Fallback:** `scripts/auth.sh claude login` and its docs remain. Docs state that it must not run while a web sign-in is active, and that it still stops the server first.
- **Web UI:** a panel on the existing Admin app, matching existing components and validation helpers. It shows: unavailable (no passphrase file), idle with a passphrase field and Start, link plus code field, verifying, success with login end date, failure with the generic message and the fallback command. It is reachable from the Claude card state that signals sign-in is needed.
- **Docs:** `docs/AUTH.md` and the README sign-in step describe the web flow first and the terminal flow as fallback, with the policy caveat from ADR 0004. `CONTEXT.md` terms are already added.
- **Deploy:** release by pushing a version tag so the existing workflow publishes images, then update the homelab as recorded in the local deploy notes. The operator performs the real sign-in themselves; no agent signs in or handles the code.

## Testing Decisions

- **One seam:** the Admin API over real HTTP, exactly like the existing in-process Admin API tests (a real server on loopback, real schedulers, real settings and credential files). The `claude` executable is replaced by a scripted fake binary, selected through the same setting the production code uses. No test reaches into the session state machine, lock, or parser directly.
- **Fake `claude`:** a small script that prints a link line (or not), reads one line from stdin, and writes a `.credentials.json` with chosen scopes and exits 0 or non-zero; a second mode for `auth status` output. Behaviours it can script: normal success, wrong code, no link ever, link only after a delay, hangs forever, success but missing scope, success but wrong auth method.
- **A good test** drives the Admin API as an operator would and asserts only external behaviour: status codes, JSON fields, the resulting credentials on disk, what the Claude provider reports, and that secrets are absent from responses and captured logs. It does not assert internal state names beyond what the status endpoint documents.
- **Cases to cover:** disabled without passphrase file; wrong and right passphrase; rate limiting; start returns link and not the code; submit code success replaces credentials and status shows login end date; wrong code gives failure and allows retry; no link within the timeout gives the fallback message; cancel kills the child; 10-minute expiry (clock controlled or shortened by setting); second start while active is refused; scope or auth-method failure deletes the new credentials; collector does not error while a session holds the writer lock and recovers after success; link, code, and passphrase never appear in any response or log.
- **Prior art:** the Admin API integration tests and the Claude collector tests that use a local scripted upstream. Setup tests in the Python deploy test file cover the new secret file creation (permissions, once-only display, idempotent rerun).
- **Web panel:** unit tests in the existing front-end test style for state-to-UI mapping and passphrase and code validation. No new test seam. Visual check in a real browser against the mock API before release.
- **Not automated:** a real Claude sign-in and the unverified assumption that piping the code to stdin completes login. This is checked once by the operator on the homelab; the fake binary only proves our side.

## Out of Scope

- Any other way to sign in: custom OAuth client, `claude setup-token`, cookie scraping, API keys, Console accounts.
- Codex sign-in via the Admin app.
- Multi-user or multi-account Claude support, per-user logins, or exposing sign-in to anyone but the single operator.
- Giving the Admin app a general login (ADR 0003 stands for everything else).
- Automatically renewing or refreshing the login beyond the existing token refresh.
- Changing how usage is read, the refresh interval, or the private endpoint used.
- Automating the real sign-in or handling the operator's code in any agent or CI step.
- A separate auth sidecar service.

## Further Notes

- Unverified assumption: writing the pasted code to the CLI's stdin completes login. If this fails with 2.1.337 in the container, this spec must be revisited before building the rest; the first piece of work should confirm it with a real sign-in by the operator.
- Policy: Anthropic's policy bars third-party apps from intermediating Claude.ai credentials. This design keeps sign-in inside Anthropic's own flow and binary but still relays a one-time code. Treat as an accepted risk for a single-operator private deployment; do not generalise.
- The Anthropic usage endpoint is private and may change or be rate-limited.
- Deployment target and steps: local `deploy.md` (git-ignored).
- Suggested slicing for later: (1) image + pinned CLI + setup passphrase file, (2) server sign-in endpoints with fake-CLI tests, (3) Admin panel and card state, (4) docs and release.
