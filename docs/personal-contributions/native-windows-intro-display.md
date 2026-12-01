# Intro window test depends on where macOS puts its window

| Field | Record |
| --- | --- |
| Symptom and trigger | `native_windows` check "the intro covers the screen the browser window is on" fails now and then under the full suite on a Mac with an external display and the Dock on it |
| Scope | Unconfirmed upstream: general (test only, no personal code involved); not yet seen on a clean upstream build |
| Authorized task | Queued as a general upstream candidate; no issue, branch or pull request yet |
| Current owner | Developer #2 recorded it; publication not authorized |
| Rules snapshot | Not attempted |
| Eligibility and claim | Not attempted |
| Baseline | Upstream `4d24365e9`; `crates/ardia-app/tests/native_windows.rs`, `meadow.rs` and `window_frames.rs` are unchanged through `0f0e732db` and on the personal branch |
| Expected and actual | Expected: the test's browser window sits on the second display, so the intro covers that display. Actual: macOS creates that window on the built-in display, so the intro correctly covers the built-in one and the check fails |
| Regression check | `cargo test -p ardia-app --test native_windows`; before: failed in 2 of 4 full check runs and on the first loaded run twice while logging; after: not fixed |
| Contribution branch | Not created |
| Fix and revisions | None. Likely direction: take the expected display from the screen the test's browser window actually landed on, or skip the check when macOS refuses the placement |
| Personal integration | None |
| Issue and PR | Not attempted |
| Evidence | Logged at failure: screens `(0,0,1512,982)` and `(-870,982,3440,1440)`; window asked for at `(-830,1022)` read back `(290,190,500,432)` right after creation, before it was ordered front; intro then covered `(0,0,1512,982)` at the cover level and still did a second later |
| Review and CI | Not applicable |
| Personal delivery | Not applicable |
| Accepted upstream change | None |
| Reconciliation | None |
| Last checked | 2026-12-01: passed 400 times run alone under load, and in 22 alternating loaded full-suite runs each on upstream `4d24365e9` and the personal branch, so the display condition that triggers it was not reproducible then. Next: reproduce on upstream while it happens, noting what is shown on the second display, such as a full-screen app |
