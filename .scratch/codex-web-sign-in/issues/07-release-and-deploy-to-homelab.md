# 07: Release and deploy Codex web sign-in to the homelab

**What to build:** The feature is released by pushing a version tag, so the existing workflow publishes images. The homelab is then updated using the steps in the local deploy notes. The operator performs one real Codex sign-in from the Admin app on a phone. No agent signs in or handles the code.

**Blocked by:** 06 (Docs for Codex web sign-in)

**Status:** ready-for-human

- [ ] Images published for the new tag, and the homelab runs them
- [ ] The operator completes a Codex sign-in from the Admin app, and the Codex card shows fresh usage without a restart
- [ ] Claude sign-in and Claude usage still work after the update
- [ ] Outcome recorded under `## Comments`

## Comments

**Deployed 2026-12-21.**
- PR #2 was rebase-merged, and `v0.3.0` was tagged on main.
- Release workflow run 50780904214 succeeded: both images, firmware, and the release.
- On the host, following the local deploy notes:
  - `git pull`, then `./scripts/setup.sh` with stdout discarded.
  - `compose pull quota-server`, then `up -d quota-server`. Mosquitto was not touched.
- Checked on the host without signing in:
  - The container runs image version 0.3.0 with `codex-cli 0.161.0`.
  - `GET /api/codex-sign-in` returns `available:true, state:idle`.
  - A start with no body is refused with 400.
  - The served bundle calls `/api/codex-sign-in`.
  - Claude still reads `ok`, and its sign-in status is unchanged (login ends 2027-01-10).
- Codex was already `reauth_required` / `unauthenticated` before the deploy. It needs the operator's sign-in in ticket 01.
- Open item: criterion 2, the operator's real Codex sign-in from a phone, is ticket 01.
