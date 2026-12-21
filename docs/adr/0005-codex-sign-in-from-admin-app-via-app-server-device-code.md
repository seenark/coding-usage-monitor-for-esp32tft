# Codex sign-in from the Admin app uses device code through the official App Server

The operator can complete Codex Provider sign-in from the Admin app. The server starts its own `codex app-server` (same pinned binary, `CODEX_HOME` and flags as the Codex collector) and sends `account/login/start` with `type: "chatgptDeviceCode"`. It shows the returned verification link and one-time code, and learns the outcome from `account/login/completed`. The operator types the code on OpenAI's own page, so the server relays no credential. The Sign-in passphrase and its lockout from ADR 0004 guard it.

This widens ADR 0001: the monitor's Codex child was read-only. It now also sends `account/login/start` and `account/login/cancel`, during a sign-in only. While a sign-in runs, the collector's App Server is stopped and polls are deferred, so only one process can refresh or write `auth.json`.

## Considered Options

- **`codex login --device-auth` (CLI, like Claude):** rejected. Before it requests a code, it revokes the stored refresh token and deletes `auth.json`. A cancelled, expired, or mistyped sign-in would leave Codex signed out with nothing to restore. Its output is also ANSI text that must be parsed. The App Server variant replaces the stored login only on success.
- **Browser login (`codex login` or App Server `type: "chatgpt"`):** rejected. The callback must reach `127.0.0.1:1455` inside the container, which a phone cannot reach. Relaying the failed callback URL back to the listener is undocumented.
- **API key or copying `auth.json` from another machine:** rejected. These are excluded by the project and by OpenAI's dev-box guidance.

## Consequences

- Device-code login must be enabled in the operator's ChatGPT security settings or by the workspace admin. If it is not, the panel says so, and the terminal fallback hits the same requirement.
- Codex exposes no login end date. The need to sign in again shows only as an unauthenticated or rejected Codex card.
