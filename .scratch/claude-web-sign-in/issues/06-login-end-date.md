# 06: Admin app knows when the Claude login ends

**What to build:** The sign-in status reports when the current Claude login ends (earliest and latest expected date from the CLI's `loginExpiresAt`), and whether renewal is due soon, so the operator can renew before the Claude card breaks. Absent when unknown or when the credential is not a subscription login.

**Blocked by:** 04 (Sign-in happy path via Admin API)

**Status:** ready-for-agent

- [ ] Status endpoint returns the end date range when available and nothing sensitive besides it
- [ ] "Renewal due" turns on when the later date is under 10 days away (threshold matches the CLI's own warning)
- [ ] Missing or null value, an older CLI without the field, and a non-subscription login are handled without error
- [ ] Tested through the Admin API with the fake `claude`
