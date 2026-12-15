# A failed process lookup counts as the test app exiting

| Field | Record |
| --- | --- |
| Symptom and trigger | The test harness's `Instance.alive` answers false when its `ps` lookup fails or passes the 5 second timeout, although the app still runs, so a check can report that the app exited. |
| Scope | Confirmed in upstream's `scripts/lib/instance.mjs` at `main` 621679fe803b with a test that substitutes a failing `ps`. No upstream file calls `Instance.alive`; only the personal fork's proof smokes do, so no upstream run is known to be affected, and upstream's definition of a bug (something that shipped and behaves wrong) may not cover it. In the same file a failed lookup also makes `quit()` answer `gone` and leave the process running (observed with a substitute process); this branch does not change that. |
| Authorized task | Head Developer asked on 2026-11-29 for its own branch under Felix's rule of 2026-11-27 that each general fix gets one. Scope: the lookup change and its test, pushed to the fork. No upstream issue, claim or PR. No release. |
| Current owner | Head Developer coordinates GitHub; Developer #2 implemented `fix/harness-process-lookup` in a linked worktree. |
| Rules snapshot | Retrieved 2026-11-29 at upstream `main` 621679fe803b: `CONTRIBUTING.md` blob 525dd9f5793c, `.github/pull_request_template.md` blob d2e7fa6db4b5. |
| Eligibility and claim | Not attempted: FelixKewa is at the limit of 3 open PRs for an outside contributor (#4594, #4601, #4605). Issue and PR searches on 2026-11-29 found no report of this. |
| Baseline | Upstream `main` 621679fe803b on macOS, Node 24. Fixture: `/bin/sleep` as the app process and a substitute `ps` first on `PATH`. |
| Expected and actual | Expected: a lookup that cannot answer is not an exit. Before: `alive` was false. After: true, while a missing process or a reused pid is still not alive, and `stillOwned()` stays false so nothing unconfirmed is signalled. |
| Regression check | `node --test scripts/lib/instance-alive.test.mjs`: before the change 1 of 2 fails, after it 2 of 2 pass. `node scripts/lib/instance.mjs --self-test` passes. `node --run test:root` on the branch: 704 pass, 0 fail, 1 skipped. |
| Contribution branch | FelixKewa/ardia `fix/harness-process-lookup` on upstream `main` 621679fe803b. |
| Fix and revisions | 8168203428ea Test harness: a failed process lookup isn't an exit. |
| Personal integration | `codex/webkit-kimchi`: bbf17fd2d6de already holds the same lookup change, written there first together with the failure report, so nothing was cherry-picked. Its two lookup tests are in `scripts/lib/instance-failure.test.mjs`; if upstream accepts this branch, remove the duplicates there. |
| Issue and PR | dropped from the queue on 2026-12-15 |
| Evidence | Kept outside Git, nothing uploaded. Test output before the change SHA-256 f3cd6323b848c03aeeabf1c55b9bd15cc99e5156428969646c3de3b42f09a6c0; after it cfa0aa20a33cb698abf3a486664459ffb7b4453b21c009de4754c49e444fc93f. |
| Review and CI | No independent review. No hosted CI yet. Not run on Linux, where upstream's repository tests run. |
| Personal delivery | Integrated in source; not yet published or installed. |
| Accepted upstream change | not applicable yet |
| Reconciliation | not applicable yet |
| Last checked | 2026-12-15: the fork branch `fix/harness-process-lookup` was deleted with Felix's OK; its tip 8168203428ea is kept on his Mac at `refs/archive/fork-branches/fix/harness-process-lookup`. Dropped from the upstream queue: the personal smokes that called `Instance.alive` are gone. 2026-11-29: branch pushed to the fork. Next: Head Developer decides whether to submit it as it is or widen it to `quit()`; either way the issue and PR wait for a free slot. |
