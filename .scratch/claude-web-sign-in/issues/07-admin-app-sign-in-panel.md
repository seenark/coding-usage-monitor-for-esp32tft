# 07: Claude sign-in panel in the Admin app

**What to build:** The operator signs in to Claude from a phone browser. The Admin app shows a Claude sign-in panel with these states: unavailable (no passphrase configured), idle with a passphrase field and Start, link shown with a field for the pasted code and a Cancel button, verifying, success with the login end date, and failure with a generic message and the terminal fallback command. The Claude card shows "signing in" during a session and a clear prompt to sign in when sign-in is needed or renewal is due.

**Blocked by:** 04, 05, 06

**Status:** ready-for-agent

- [ ] Panel covers every state above using existing components and validation helpers
- [ ] Unit tests cover state-to-UI mapping and passphrase and code validation in the existing front-end test style
- [ ] Checked in a real browser at phone width against the mock API (screenshots or description in ticket comments)
- [ ] The passphrase is sent in a header or body, never in a URL; nothing secret is kept in browser storage or logs
