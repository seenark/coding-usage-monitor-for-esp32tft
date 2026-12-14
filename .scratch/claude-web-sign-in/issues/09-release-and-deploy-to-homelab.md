# 09: Release and deploy to the homelab

**What to build:** The change is released and running on the homelab, and the operator has used the new panel once. Follow the local deploy notes (git-ignored, at the repo root): push a version tag so the release workflow publishes images, update the homelab, check health, and be ready to roll back. The agent does not sign in and does not handle the operator's code; it hands over to the operator for the real sign-in and then confirms Claude usage flows.

**Blocked by:** 01, 07, 08

**Status:** ready-for-agent

- [ ] Release workflow succeeds for the new tag and images are pullable
- [ ] Homelab `quota-server` runs the new image, Mosquitto untouched, device keeps receiving usage; setup created the passphrase secret and the operator was given it once
- [ ] Rollback path (previous version tag) confirmed in the deploy notes
- [ ] Operator performs a real sign-in from the Admin app; afterwards the Claude card shows usage and a login end date
- [ ] `CLAUDE_PRIVATE_USAGE_ENABLED` is changed only if the operator asks
- [ ] Other Docker projects on the host are not touched
