# CI runners

`ardia-browser/ardia` is a public repository, so GitHub's standard hosted runners cost nothing and have no minute cap.
Every job runs on one of them unless it is on the short Blacksmith allowlist below, which is for the heavy builds that
still need more cores, Xcode 27 or a sticky disk.

## Free GitHub runners (the default)

| Label | Machine | Used for |
| - | - | - |
| `ubuntu-24.04` | 4 vCPU, 16 GB | the Land gate, vouch, CLA, stale, the PR shepherd, caches, every `gate`, `changes`, `plan`, `identity`, `coverage`, `tables` and verdict job, `checks.yml`, conventions, deploys, symbolication, the engine bots, `rust.yml`'s Linux jobs, the Android app and lab APK, Linux engine fixtures, the Windows source pack, the release's `preflight`, `checks`, `linux-sign`, `linux-rpm-sign`, `windows-sign`, `publish`, `intel-publish` and `aur`, the iPhone release's App Store Connect jobs, `scripts/agent/run --runner ubuntu` |
| `macos-26` | M1, 3 vCPU, 7 GB | `core-rs (macos-latest)`, `scripts/agent/run` on CI (its default `macos` runner) |
| `windows-latest` | 4 vCPU, 16 GB | the Windows GPUI, lint and `core-rs (windows-latest)` jobs, `scripts/agent/run --runner windows` |
| `windows-11-arm` | 4 vCPU, 16 GB | the Windows Arm64 GPUI build, `scripts/agent/run --runner windows-arm` |

Linux jobs pin `ubuntu-24.04`, the release Blacksmith's `ubuntu-2404` image mirrors. `ubuntu-latest` is Ubuntu
26.04 now, whose system binaries link libraries the Linux packaging tests don't map (`libselinux.so.1`,
`libsystemd.so.0`). `ubuntu-latest` and `macos-15` stay allowed for a job that has been checked on them.

Android's Gradle runs take the runner's core count (no fixed `--max-workers`), and the Android jobs free disk first as
the lab APK job always has. Jobs that moved from bigger Blacksmith machines have longer `timeout-minutes` to match.

## Blacksmith allowlist (paid)

| Label | Jobs |
| - | - |
| `blacksmith-32vcpu-ubuntu-2404` | `gpui.yml` `linux`, `linux.yml` `gpui-x64`, `engine-ci.yml` `pr-tree` and `main-tree`, `engine-seed-tree.yml` `chunk` |
| `blacksmith-16vcpu-ubuntu-2404` | `gpui.yml` `lint`, `android-release.yml` `release` |
| `blacksmith-12vcpu-macos-27` | `gpui.yml` `macos` and `bundle`, `ios-release.yml` `release`, `engine-ci.yml` `pr-mac` and `main-mac`, `engine-seed-mac.yml` `chunk`, `release.yml` `build` and `intel-build` |
| `blacksmith-6vcpu-macos-27` | `ios.yml` `app` and `packages` (each only when `ios.yml`'s `changes` job, `scripts/ci/ios-changes.sh`, finds its inputs changed), `release.yml` `checks-macos`, `sign` and `intel-sign` (they mostly wait on `codesign` and `notarytool`) |
| `blacksmith-6vcpu-macos-26` | `release.yml` `gpui-smoke` and `gpui-update-smoke` (an unlocked desktop session for Accessibility and ScreenCaptureKit; Blacksmith's `macos-27` image boots with `CGSSessionScreenIsLocked=1`) |

macOS 27 ships Xcode 27; the Mac and iPhone workflows pin Xcode 27.1 with `DEVELOPER_DIR`. The engine trees live on
Blacksmith sticky disks (`spec/engine/ci.md`). The release jobs move in their own PRs so a release never rides on a
runner change (#8419 moved `checks` and the Linux and Windows feed signing, and dropped `sign` and `intel-sign` to 6 vCPU). Issue #8413 tracks moving the rest.

## The check

`scripts/ci/runners.test.mjs` (run by `node --run test:root`) reads every workflow's jobs and fails when a job runs on
anything but a free GitHub label, unless `BLACKSMITH_ALLOWED` names that workflow, that job and that exact Blacksmith
label. A runner picked by an expression counts as every label it can pick; one it can't read (`${{ inputs.runner }}`, a
matrix with no listed runner, a runner group, `self-hosted`) fails. An allowlist entry whose job is gone or has moved
fails too, so the list only shrinks. Every job that calls `vouch.gate` (one per gated workflow, `engine-ci.yml`'s `vouch` included) must run
on `ubuntu-24.04`, so an unvouched fork PR starts no paid job. Moving a job onto Blacksmith means adding it there with the reason in the commit.

The privileged workflows (`land.yml`, `vouch-*.yml`, `cla.yml`, `stale.yml`, `engine-command.yml`, `engine-store.yml`)
run only on `ubuntu-24.04`: `.github/land/gate.test.cjs` (`REVIEWED_RUNNERS`) flags any other runner as a changed
execution environment.

## Caches that make it fast

- Turborepo's remote cache is on for the org (Blacksmith Settings › Caching) and reaches only Blacksmith jobs; on
  GitHub's runners `pnpm typecheck` and the turbo test tasks run in full.
- The Android job runs Gradle with `--build-cache`. Pushes to `main` save `~/.gradle` under the build files' hash plus
  the commit, and pull requests restore the newest one, so unchanged modules and their unit tests come from the cache.
- Robolectric downloads its `android-all-instrumented` jars at test time, and `repo1.maven.org` answers GitHub-hosted
  runners' shared IPs with HTTP 429. So the Android job points it at Google's Maven Central mirror
  (`JAVA_TOOL_OPTIONS=-Drobolectric.dependency.repo.url=...`; Gradle doesn't pass `-D` to the forked test JVMs, but
  they inherit the environment) and caches `~/.m2/repository/org/robolectric` under `robolectric-android-all-<build
  files hash>`. Only pushes to `main` save it.
- `core-rs` keeps its Cargo registry and `target` in the Actions cache, keyed by the toolchain and lockfiles.
- The GPUI jobs keep their Cargo registry and `target` through `.github/actions/rust-env` and `rust-cache-save`, keyed
  `<prefix>-rust-<toolchain>-{main-<lockfiles hash>-<UTC day or commit> | pr-<N>-<lockfiles hash>}`. A run restores
  main's cache of its own lockfile first and then main's newest cache of the same toolchain (`<prefix>-rust-<toolchain>-main-`,
  never a pull request's), so a `Cargo.lock` bump rebuilds only the crates it changed. `rust-env` picks the save policy
  from `RUNNER_ENVIRONMENT`. Blacksmith runners (Linux and macOS) don't report `github-hosted`, so they save on every
  `main` push (keyed by commit) and on pull requests that change the lockfile. Blacksmith's Linux runners keep those in
  Blacksmith's own cache, and its macOS runners keep them in GitHub's 10 GB one. GitHub-hosted runners (the Windows
  jobs) share that 10 GB cache, so there pull requests only restore, and `main` saves one cache per UTC day and
  lockfile (keyed by day, so concurrent `main` runs race for one entry and the loser skips). The `Caches` workflow keeps only `main`'s newest copy of each, one prefix per architecture
  (`--main-only` and `--newest-only` in `caches.yml`, checked by `scripts/ci/prune-caches.test.mjs`). The job log's
  `Cargo cache:` line says what was restored and why the run saves or not.
- `scripts/agent/run` on CI restores the Cargo cache the GPUI workflow saved on `main` for the same runner. The GPUI
  Linux cache is in Blacksmith's store, and the Mac one is keyed by Xcode build, so on `ubuntu-24.04` and `macos-26`
  a run builds from scratch until those GPUI jobs move too.

## Cost

GitHub's standard runners are free for this public repository. Blacksmith bills the allowlisted jobs by the minute at
half GitHub's paid rate; larger machines use minutes in proportion to their vCPUs, and one 6-vCPU macOS minute counts
as 20. Usage is on the Blacksmith dashboard (app.blacksmith.sh).
