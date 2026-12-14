# 08: Docs describe web sign-in first, terminal as fallback

**What to build:** The authentication guide and README sign-in step describe the Admin app flow first, then the terminal flow as a fallback, including the Anthropic policy caveat from the decision record (single operator, private network, never offer sign-in to others), the Sign-in passphrase, the login end date, and the rule not to run the terminal command during a web sign-in.

**Blocked by:** 07 (Admin app sign-in panel)

**Status:** ready-for-agent

- [ ] Auth guide and README updated, consistent with the glossary terms (**Provider sign-in**, **Sign-in passphrase**)
- [ ] Fallback instructions still correct for the pinned CLI version
- [ ] No claims beyond what was verified in ticket 02
