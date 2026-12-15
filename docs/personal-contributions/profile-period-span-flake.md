# The profiler's crossing span test fails when the clock doesn't move

| Field | Record |
| --- | --- |
| Symptom and trigger | `tests::a_span_that_began_before_a_period_change_is_not_counted_in_the_new_period` in `crates/ardia-profile/src/lib.rs` sometimes fails with "a span that started under the earlier period landed in the new one". Running the test is enough. |
| Scope | Confirmed in upstream at `main` 3767d9ab4b87, in test code only. The test starts a span and changes the telemetry period straight after; both can read the same clock instant, and a span that starts at the period's start counts in it. In an instrumented copy of the crate every failure had equal timestamps and every pass an earlier start. Measured on macOS only. Upstream's definition of a bug (something that shipped and behaves wrong) may not cover a flaky test. |
| Authorized task | Head Developer asked on 2026-12-01 for its own branch under Felix's rule of 2026-11-27 that each general fix gets one. Scope: the one-line test change, pushed to the fork. No upstream issue, claim or PR. No release. |
| Current owner | Head Developer coordinates GitHub; Developer #1 implemented `fix/profile-period-span-flake` in a linked worktree. |
| Rules snapshot | Retrieved 2026-12-01 at upstream `main` 3767d9ab4b87: `CONTRIBUTING.md` blob 525dd9f5793c, `.github/pull_request_template.md` blob d2e7fa6db4b5. |
| Eligibility and claim | Not attempted: FelixKewa is at the limit of 3 open PRs for an outside contributor (#4594, #4605, #5782). An issue and PR search for the test name on 2026-12-01 found no report. |
| Baseline | Upstream `main` 3767d9ab4b87 on macOS 27.2.1, Rust 1.100.0, the dev-profile `ardia-profile` test binary. No fixture. |
| Expected and actual | Expected: the test passes every time. Before: 191 of 3000 runs failed. After: 0 of 3000 failed. |
| Regression check | The `ardia-profile` test binary with `--exact` and the test name, 3000 runs: before the change 191 fail, after it none. `scripts/gpui-checks.sh --touched fmt clippy test schema` on the branch passes: 38 tests passed, 0 failed, 1 ignored. |
| Contribution branch | FelixKewa/ardia `fix/profile-period-span-flake` on upstream `main` 3767d9ab4b87. |
| Fix and revisions | 1faf07e8cca8 Let the clock move before the period change in the crossing span test (cherry-pick of e947f471ed4f). The test sleeps 2 ms between the two, as the neighbouring period tests do. |
| Personal integration | `codex/gpui-kimchi`: e947f471ed4f holds the same change; its full recorded run passed with 5302 tests, 0 failed. `codex/webkit-kimchi`: not applicable, it has no `crates/ardia-profile`. |
| Issue and PR | queued: waiting for a free PR slot |
| Evidence | Kept outside Git, nothing uploaded. Test output before the change SHA-256 587e56cfabd483d9201d1a8f9fb434292ca60911927d0180b949196f8127052f; after it 442c7a04676d052e969e899ec25e1642c8b2bacdaeda63eb7161b03aa834a66f. |
| Review and CI | No independent review. No hosted CI: pushing the branch starts no workflow. Not run on Linux or Windows. |
| Personal delivery | Test code only, integrated in source; nothing to publish or install. |
| Accepted upstream change | not applicable yet |
| Reconciliation | not applicable yet |
| Last checked | 2026-12-01: branch pushed to the fork. Next: Head Developer commits this record; the issue and PR wait for a free slot. |
