# Settings › Profiles jumps back to the first profile

| Field | Record |
| --- | --- |
| Symptom and trigger | With two or more profiles, pick a profile other than the window's in Settings › Profiles, visit another Settings pane (or close Settings there and reopen), then return to Profiles: it shows the window's profile again, often the first in the list. |
| Scope | Confirmed upstream on `main` aac043a937f8. Closing Settings while Profiles is on screen and reopening does not reproduce; the loss needs another pane. The report's "nothing worked" is not explained by this bug: picking a profile in Settings never switches the browser window, so an extension installed only in the picked profile is absent from a window on another profile. That part is by design and unchanged. |
| Authorized task | Felix invoked the upstream-fix workflow for this bug on 2026-11-27: diagnose, fix, integrate into the personal source and open an upstream issue and PR. No release, CLA signature or human-review attestation is authorized. |
| Current owner | Head Developer coordinates GitHub and integration; Developer #2 implemented `fix/settings-profile-resets` in a linked worktree. |
| Rules snapshot | Retrieved 2026-11-27 at upstream `main` aac043a937f8: `CONTRIBUTING.md` blob 525dd9f5793c, `.github/ISSUE_TEMPLATE/bug_report.yml` blob 8b668dffd333, `.github/pull_request_template.md` blob d2e7fa6db4b5. |
| Eligibility and claim | Account FelixKewa, not in `.github/VOUCHED.td`: bug fixes only, 3 open PRs and 3 assigned issues at a time. No duplicate issue or PR found. #4593, opened through the API, lost the form's `bug` label and `/take` was refused. Felix re-filed the bug through the web form as #4599, which arrived labelled `bug`; `/take` there assigned FelixKewa. #4593 is closed as a duplicate of #4599. |
| Baseline | 2026-12-01: upstream `main` 4d24365e9, hidden Debug build of the GPUI app with the published engine a9c3bf29340b, test bundle IDs, profiles Personal, Work and Side. The React Native baseline was aac043a937f8. |
| Expected and actual | Expected: Profiles keeps the picked profile. Before: the window's profile after visiting another pane. After: the picked profile. |
| Regression check | `apps/browser/src/state/settings/settingsProfilePick.test.mjs`: 4 pass and 3 fail on the base with only the test, 7 of 7 with the fix. |
| Contribution branch | FelixKewa/ardia `fix/settings-profile-resets` = d7cb9cba7 on upstream `main` 1be496ae1, replaced with a lease over the React Native 9b0d5402d730 on 2026-12-01. |
| Fix and revisions | d7cb9cba7 Mac: Settings keeps your picked profile after it closes. In GPUI the pick already survived a pane switch; closing and reopening Settings lost it. React Native: 9b0d5402d730. |
| Personal integration | `codex/webkit-kimchi`: e85e72c8f, the React Native version. `codex/gpui-kimchi`: not yet picked. |
| Issue and PR | https://github.com/ardia-browser/ardia/issues/4599 (open, `bug`, assigned FelixKewa). https://github.com/ardia-browser/ardia/pull/4594 (open, `ready`, `vouch:unvouched`, closes #4599; title and description rewritten for GPUI on 2026-12-01). |
| Evidence | A four-row grid, before on the left and after on the right: pick Work; visit General and return; close and reopen (before Personal, after Work); pick Side, close and reopen (before Personal, after Side). SHA-256 of the evidence folder's SHA256SUMS 8fcbe5648277. Felix uploaded it on 2026-12-01; it sits under Verification in the PR description. |
| Review and CI | Head d7cb9cba7. Local: `scripts/gpui-checks.sh --touched fmt clippy test schema` passes (ardia-ui 2085 passed, 0 failed, 10 ignored); 2 of the 3 new tests fail on unchanged `main`. GitHub: `bug-fix-only`, `cla`, `linked-issue` and `vouch` pass; the gated builds wait for a maintainer. No review comments. |
| Personal delivery | Integrated in source; not yet published or installed. |
| Accepted upstream change | not applicable yet |
| Reconciliation | not applicable yet |
| Last checked | 2026-12-01: #4594 is `ready` and mergeable. Next: maintainer review and gated CI; answer findings through Developer #1. |
