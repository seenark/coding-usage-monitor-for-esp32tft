# 03: Setup creates the Sign-in passphrase

**What to build:** Running the setup script creates a random **Sign-in passphrase** as a private secret file next to the other server secrets, shows it once to the operator, and leaves an existing one untouched on rerun. The server can read it (owner is the host user, mode private). Without the file the sign-in feature stays off; nothing else changes.

**Blocked by:** None (can start immediately)

**Status:** ready-for-agent

- [ ] First setup run creates the secret with private permissions owned by the host user and prints the passphrase exactly once
- [ ] Rerunning setup does not change or reprint the passphrase
- [ ] The passphrase is not placed in `.env`, logs, or compose output
- [ ] Setup tests cover creation, permissions, idempotence, and a missing-file state
- [ ] The server container can read the file through the existing secrets mount
