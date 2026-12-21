# 02: Prefactor: one Sign-in passphrase guard shared by every provider

**What to build:** A behaviour-preserving refactor. The Sign-in passphrase check moves out of the Claude sign-in session into a guard the server owns once, so that a later Codex session can use the same guard. The check covers the unavailable state when no passphrase file exists, the constant-time compare, and the lengthening lockout. The passphrase file location, its creation by setup, and every Claude endpoint response stay exactly as they are.

**Blocked by:** None (can start immediately)

**Status:** ready-for-agent

- [ ] Claude sign-in endpoints behave identically; the existing Claude sign-in integration tests pass unchanged
- [ ] One lockout state exists per server, ready to be counted across providers
- [ ] No change to the setup script, compose file, or passphrase file location
