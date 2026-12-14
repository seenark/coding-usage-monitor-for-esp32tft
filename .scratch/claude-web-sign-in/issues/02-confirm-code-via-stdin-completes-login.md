# 02: Operator confirms a pasted code on stdin completes a real login

**What to build:** A one-time manual check, run by the operator, that the central assumption of the design holds with the pinned CLI inside the container: starting `claude auth login` with piped stdio, opening the printed link in a browser, signing in, and writing the displayed code to the CLI's stdin completes the sign-in and leaves valid subscription credentials. No agent signs in or handles the code.

**Blocked by:** 01 (Pinned Claude CLI in server image)

**Status:** ready-for-human

- [ ] Operator completes a real sign-in using piped stdin in the pinned container and `claude auth status` reports a claude.ai login in the configured config directory
- [ ] The resulting credentials include the permission needed to read usage and the existing Claude collector can use them
- [ ] Result recorded under `## Comments` (works / does not work, and exact failure if not)
- [ ] If it does not work, work stops and the spec is revisited before tickets 04 onward start

## Comments

Partial evidence, gathered without any account (ticket 01 probe, Claude Code 2.1.337, linux container, no TTY, piped stdin): the CLI prints the authorize URL on its own line, prints the `Paste code here if prompted > ` prompt without a trailing newline, reads a code line from piped stdin within about a second, rejects a bogus code with `Couldn't log in: That code wasn't accepted` on stderr and exits 1. This confirms the CLI reads the code from stdin. It does NOT confirm that a real code completes the login and writes valid credentials.

Status: still requires the operator. Run it once after deploy by using the Admin app Claude sign-in panel; the build was not blocked on it. If the real sign-in fails, stop and revisit the spec before further work.
