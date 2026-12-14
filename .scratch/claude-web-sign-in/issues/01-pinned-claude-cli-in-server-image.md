# 01: Pinned Claude Code CLI ships in the server image

**What to build:** The `server` image contains the unmodified Claude Code CLI at the pinned newer version (2.1.337, needed for the login end date, available from 2.1.318), downloaded from Anthropic's release channel with a verified SHA-256 checksum for amd64 and arm64. The `auth` image moves to the same version so the terminal fallback matches. The server has an environment setting for the CLI path, defaulting sensibly, like the Codex binary setting. Existing Codex and Claude collection behaviour is unchanged.

**Blocked by:** None (can start immediately)

**Status:** ready-for-agent

- [ ] Server image runs `claude --version` and reports the pinned version on amd64 (arm64 checksum recorded and verified against the release channel)
- [ ] Auth image reports the same version and `scripts/auth.sh claude status` still works
- [ ] In a container as the host user, `claude auth login` with no TTY and a no-op browser prints the authorize link and the `Paste code here` prompt (no login completed, no account touched)
- [ ] The CLI path setting is read from the environment with a default and covered by the existing configuration tests
- [ ] Existing test suites still pass
- [ ] Image size increase is reported in the ticket comments

## Comments

### Dockerfile (CliImage)
- Pinned Claude Code 2.1.293 -> 2.1.337. `claude-download` stage now sits before `runtime`; `runtime` copies `claude`, so `server` and `auth` both inherit it. The duplicate COPY in `auth` is gone. No new apt packages: `ca-certificates` (already there) is enough, the binary is a native executable. `server` still ends in `USER 1000:1000`. `docker build --target server --check` reports "Check complete, no warnings found" (full Rust build not run).
- Docs: only the `2.1.293` strings in `docs/AUTH.md` and `docs/OPERATIONS.md` (registry link; the 2.1.337 registry URL returns HTTP 200) changed.
- Not done here: the server `CLAUDE_BINARY` setting (another agent), and the `scripts/auth.sh claude status` check against the new image.

### Checksums (manifest and independent download agree)
- linux-x64   e102f5752019657477a0f39f9c8eed2bab7bf99e6adbbe4be10f939a8990e282 (428306920 bytes)
- linux-arm64 1159d8c5981163c3c988f8f543f0314ae2decee19d9c97926bad203ce93fb5ca (411100672 bytes)
Both from `https://downloads.claude.ai/claude-code-releases/2.1.337/manifest.json`; both binaries were also downloaded with curl and hashed with `shasum -a 256`, matching.

### Version
`docker run --user 1000:1000 --entrypoint claude <auth image> --version` -> `2.1.337 (Claude Code)` on linux/arm64 (native) and on linux/amd64 (emulated, works).

### Image size
`auth` image: 810,717,646 bytes (arm64), 843,100,792 bytes (amd64) after this change. The `auth` image already carried claude, so the increase is only in `server`: about +411 MB (arm64) / +428 MB (amd64), the size of the binary. 2.1.293 binary size was not measured, so the version bump delta is unknown.

### Stdin probe (no account, no real login)
Container as 1000:1000, fresh temp `CLAUDE_CONFIG_DIR` and `HOME`, `BROWSER=/bin/true`, no TTY, stdin a FIFO fed `bogus#bogus\n` after 8 s.

`claude auth login`:
- stdout, in order (URL query redacted):
  1. `Opening browser to sign in…` (newline-terminated)
  2. `If the browser didn't open, visit:` (newline-terminated)
  3. `https://claude.ai/oauth/authorize?<REDACTED>` (newline-terminated, on its own line)
  4. `Paste code here if prompted > ` (NO trailing newline; flushed anyway)
- stderr stayed empty until the code was written.
- **Piped stdin accepted the code line**: after `bogus#bogus\n` the CLI read it within about 1 s and exited with code 1 (9 s wall time total, 8 of which were my wait). It wrote to stderr: `Couldn't log in: That code wasn't accepted. It may be incomplete, expired, already used, or from an earlier sign-in attempt. Sign in again to get a new code.` (newline-terminated). Nothing more on stdout.
- Implication: parse the URL from the stdout line starting with `https://claude.ai/`; detect the prompt by the `Paste code here` text (no newline, so do not wait for a line end); a rejected code is exit 1 plus the `That code wasn't accepted` stderr text.

`claude auth status` (empty dir, not logged in): exit code 1, stdout JSON, stderr empty:
```
{"loggedIn": false, "authMethod": "none", "apiProvider": "firstParty",
 "analyticsDisabled": false, "projectsDirectory": "<dir>/projects",
 "configDirectory": "<dir>", "loginExpiresAt": null,
 "consoleProfileSignInOffered": true}
```
(pretty-printed with 2-space indent in reality). Note `loginExpiresAt` is present (null when logged out), and a not-logged-in status exits 1, so callers must read stdout JSON even on non-zero exit.
