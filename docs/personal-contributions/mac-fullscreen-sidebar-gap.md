# Mac full screen keeps the traffic lights' empty band

| Field | Record |
| --- | --- |
| Symptom and trigger | In full screen on the Mac, the sidebar keeps the empty band that holds the traffic lights in a window, so pinned tabs sit as low as in a window and a download button stays alone in that band. |
| Scope | Confirmed upstream (ardia-browser/ardia#4541, filed by a maintainer) on `main` aac043a937f8. |
| Authorized task | On 2026-11-27 Felix asked for another easy free upstream bug: claim, fix, integrate into the personal source and open the PR. No release. Standing CLA authorization. |
| Current owner | Head Developer coordinates GitHub and integration; Developer #2 implemented `fix/mac-fullscreen-sidebar-gap` in a linked worktree. |
| Rules snapshot | Retrieved 2026-11-27 at upstream `main` aac043a937f8: `CONTRIBUTING.md` blob 525dd9f5793c, `.github/pull_request_template.md` blob d2e7fa6db4b5. |
| Eligibility and claim | FelixKewa, not vouched. Before the claim: open PRs #4594 and #4601, assigned issues #4599 and #2727; this is the third of each, the outsider limit. #4541 carried `bug` and `todo`; prshv1's `/take` was released by `/drop` the same morning, with no open PR or branch for it. `/take` on 2026-11-27 assigned FelixKewa. |
| Baseline | 2026-12-01: upstream `main` 1be496ae1, hidden Debug build of the GPUI app with the published engine a9c3bf29340b and a test bundle ID; full screen through `windows.setFullScreen` on the control socket. The React Native baseline was aac043a937f8. |
| Expected and actual | Expected: no room kept for the traffic lights in full screen. Before: first pinned icon at 66.5 pt in a window and in full screen. After: 29.5 pt in full screen, 66.5 pt in a window; the download button moves to the sidebar footer. |
| Regression check | `apps/browser/src/state/windows/fullScreenSidebarHeader.test.mjs`: 2 pass and 2 fail on the base with only the test, 4 of 4 with the fix. |
| Contribution branch | FelixKewa/ardia `fix/mac-fullscreen-sidebar-gap` = 57e89337d on upstream `main` 1be496ae1. On 2026-11-30 the maintainer said the React Native change no longer applies, because the Mac app is now GPUI; the branch was replaced with a lease over 6476c7a71aa9. |
| Fix and revisions | 57e89337d GPUI full screen: pinned tiles move up when the sidebar's header would be empty. Downloads and a waiting update's button move to the footer; the profile or incognito indicator keeps the band. React Native: 6476c7a71aa9. |
| Personal integration | `codex/webkit-kimchi`: 2bd6b5a04, the React Native version. `codex/gpui-kimchi`: not yet picked. |
| Issue and PR | https://github.com/ardia-browser/ardia/issues/4541 (open, `bug`, assigned FelixKewa; the maintainer's GPUI findings and Felix's reply of 2026-12-01). https://github.com/ardia-browser/ardia/pull/4605 (open, `ready`, `vouch:unvouched`, closes #4541; description rewritten for GPUI). |
| Evidence | Two side-by-side frames from the app's frame tap, before on the left and after on the right: full screen ab2d0f734ad3a0900a7049f39b0df8b16fa9e7d88ba0038caa82f4c8534b6295, full screen with downloads open c768d56aadd592dd382117f9d91384bc521081f0fde025d186898b33fda5fb3d. Felix uploaded both on 2026-12-01; they sit under Verification in the PR description. |
| Review and CI | Head 57e89337d. Local: `scripts/gpui-checks.sh --touched fmt clippy test schema` passes (ardia-ui 2088 passed, 0 failed, 10 ignored); 2 of the 3 new window tests fail on unchanged `main`. GitHub: `bug-fix-only`, `cla`, `linked-issue` and `vouch` pass; the gated builds wait for a maintainer. No review comments. |
| Personal delivery | Integrated in source; not yet published or installed. |
| Accepted upstream change | not applicable yet |
| Reconciliation | not applicable yet |
| Last checked | 2026-12-01: #4605 is `ready` and mergeable. Next: maintainer review and gated CI; answer findings through Developer #2. |
