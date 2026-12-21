# 07: Release and deploy Codex web sign-in to the homelab

**What to build:** The feature is released by pushing a version tag, so the existing workflow publishes images. The homelab is then updated using the steps in the local deploy notes. The operator performs one real Codex sign-in from the Admin app on a phone. No agent signs in or handles the code.

**Blocked by:** 06 (Docs for Codex web sign-in)

**Status:** ready-for-human

- [ ] Images published for the new tag, and the homelab runs them
- [ ] The operator completes a Codex sign-in from the Admin app, and the Codex card shows fresh usage without a restart
- [ ] Claude sign-in and Claude usage still work after the update
- [ ] Outcome recorded under `## Comments`
