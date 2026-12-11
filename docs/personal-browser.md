# Ardia Personal

This is Felix's macOS fork. It replaces `/Applications/Ardia.app` using the existing `com.ardia.browser` identity and Dock shortcut. The installed browser's profiles and credentials remain in their existing locations. The working WebKit preview was imported as an additional profile, preserving its approved Kimchi package, settings and WebKit storage. See [preview migration](personal-preview-migration.md) for that transfer and its recovery procedure.

The browser is upstream's GPUI Mac app (`crates/`) with the [personal changes](personal-gpui-kimchi-port.md). Its first start on an earlier personal profile backs up the React Native documents to `Backups/react-native-<milliseconds>/` and uses everything else in place. It finds the imported profile's WebKit stores through `Chromium/WebKit Imported Stores.json`, reads `Ardia Safe Storage` once per launch, and keeps WebKit's key in `Chromium/WebCrypto Master Key`.

The browser has a persistent personal code-signing certificate and a separate Ed25519 update key. It is locally signed, not Apple-notarized. It cannot inherit the official developer's Apple-team passkey entitlement. macOS may ask the owner to approve access to existing Keychain items after replacing the official app; never delete those items to dismiss a prompt.

## Repository and updates

- `ardia-browser/ardia/main` supplies upstream changes.
- `FelixKewa/ardia/codex/gpui-kimchi` contains the browser and personal compatibility work. `codex/webkit-kimchi` holds the earlier React Native personal builds and no longer changes.
- `FelixKewa/ardia/main` holds the reviewed update controller. Automatic upstream merges do not replace that controller.
- `FelixKewa/ardia/personal-updates` holds the signed appcast and release record consumed by the browser.

After the first manual update succeeds and `PERSONAL_NIGHTLY_ENABLED=true` is set, the controller checks nightly at 23:17 UTC, or 03:17 Dubai time the following day. GitHub may delay scheduled runs. A manual workflow dispatch can check sooner.

Each update freezes the source commits, merges the newest upstream commit whose engine is published (see below), builds the GPUI app with the exact published engine, runs the personal tests on a macOS worker, signs on a separate worker, and proves an actual Sparkle upgrade on another worker. The engine must have its row in the candidate's own `packages/ardiacore/prebuilt-engines.tsv`. Invalid update-feed and archive signatures must be rejected, and the installed update must be the GPUI app with every entitlement of the previous build and the engine its release records. The same worker then runs the signed app's WebKit extension, upgrade, WebCrypto, carryover and keychain proofs on synthetic data. Only then may the source branch and release advance; the signed feed is published last. Conflicts and failed checks leave the previous working feed in place. Unchanged source and an unavailable exact engine produce a skip summary.

The upstream commit to merge is the newest one on upstream's main, not yet in the source, whose macOS engine key has a published row in that commit's own `prebuilt-engines.tsv`; newer commits without a published engine are left out, and when no such commit is missing from the source nothing is merged. A merge that conflicts, or whose workflow-file changes GitHub's built-in token cannot push, stops the run with a summary and changes nothing; the owner then merges that commit into the source branch by hand.

A manual dispatch takes four inputs. `force=true` builds even when the source is unchanged. `dry_run=true` builds, signs and proves a candidate and publishes nothing; its signed archive stays in the run's `signed-candidate` artifact. `min_build` sets the lowest build number to use. `upstream` caps the merge: a full upstream commit means nothing newer is merged, and `none` merges nothing.

Use Ardia's **Check for Updates…** command for published personal builds. The personal build pins its own feed and keeps updater preferences separate from the official channel. It refuses a staged update that is not a personal build signed like the running app. The old **Personal Mac preview** workflow remains disabled. The fork's inherited **Checks**, **Deploy** and **Windows engine inputs** workflows are also disabled; the personal nightly controller runs its own checks and does not deploy upstream services.

## Signing material

The private local signing material is in `~/Library/Application Support/Ardia Personal Signing`, readable only by the owner. Keep a private backup of that directory: rotating the identity without an update transition can break trust or prompt for Keychain access again. Never commit or publish it.

GitHub's `personal-signing` environment contains the personal certificate, its import password and update seed. Its deployment policy permits only the trusted `main` branch. The candidate build never receives these secrets. Signing uses independently pinned Sparkle tools, and the signing worker never executes candidate code. Public identities and the personal feed are in `scripts/personal/release-config.json`.

## Compatibility and rollback

The Kimchi changes are reproducible preparation steps for the reviewed extension version, not a redistributed extension package. A later Kimchi release must pass the preparation guards and compatibility checks before adoption. Text mining is supported by the compatibility path; protected-video audio/image capture is not enabled by this fork.

Before the first replacement, quit official Ardia and the preview. Keep an offline, verified backup of both profiles, the WebKit stores, app preferences and the original signed application. Retire the old preview launcher after the import because the imported profile adopts its WebKit store identifiers. Never open the retired preview against those same stores.

Sparkle never installs an older build. To go back from the GPUI app, quit Ardia and reinstall the verified React Native personal 1006 archive by hand, checked against its release record; the profile stays readable by it, and the feed can return to its 1006 commit.

If the preview import itself must be rolled back, quit Ardia first. Restore the original application together with the matching pre-import profile metadata; do not run the official app against a partly completed import. The migration receipt and backup journal identify the original data. `migrate-preview.mjs --recover --backup ...` verifies its inputs before undoing an interrupted transfer. It does not overwrite browser data changed after the transfer.

## Validation record

The initial candidate was checked with isolated synthetic profiles: WebKit extension grants, messaging, page script injection, disable/re-enable, restart persistence and package updates; Chromium bookmark/history import and extension local storage; and both valid preference-MAC recovery and rejection of altered registration. No live-account requests, screen capture or protected-media recording are part of these checks.

At upstream commit `724e4589f`, the complete browser suite had three unrelated failures in the upstream consent baselines and plugin-disclosure count. The personal settings-order and naming checks were corrected and passed separately. Browser and desktop typechecks, the shared desktop module graph, the boundary inventory and focused migration/signing checks passed. Nightlies run the focused checks and real build/update proof; they do not silently treat the unrelated full-suite failures as passing.

## Controller deployment

Deploy only the paths listed in `scripts/personal/controller-files.json` onto the existing fork `main`. Edit them on the source branch first, then copy them path by path. Do not fast-forward that branch to the browser source: doing so could enable upstream workflows on the fork. The controller uses built-in Node/Python tools, pinned official actions and a pinned Rust installer. The build, test and proof jobs run candidate source without secrets; only the build job restores a cargo cache. The signing and publishing jobs never execute candidate source.

Before enabling it, configure the `personal-signing` GitHub Environment with exactly one custom branch policy, `main`, and disable administrator bypass. Set these three environment secrets, never repository-wide secrets: `PERSONAL_CERTIFICATE_P12` (base64 PKCS#12), `PERSONAL_CERTIFICATE_PASSWORD`, and `PERSONAL_SPARKLE_SEED` (base64 Ed25519 seed). Protect edits to the default branch and this environment. The public certificate and update key must match `release-config.json`.

Keep `PERSONAL_NIGHTLY_ENABLED` unset while bootstrapping. First prove the local older-to-newer signed update with both browsers closed and old Sparkle helpers retired. Publish that verified initial `personal-N` prerelease, its archive and release record, then place the signed appcast and record on `personal-updates`. Dispatch the controller on `main` with `force=true`. Enable the nightly variable only after that complete run has passed its actual installer and both engine fixtures and advanced the feed. The old preview workflow stays disabled.

The update proof runs only on a hosted runner. Never run it on Felix's Mac while the personal browser is in use: its Sparkle install uses the live app's `com.ardia.browser-sparkle-*` services. The update proof launches a headless Sparkle host, never the supplied browser copy. It uses a fresh preferences directory, a local feed, an app copy and a synthetic sentinel. It rejects an already running Ardia process or registered Ardia Sparkle service because service names share the production bundle ID. It proves invalid feed and archive signatures are rejected, a newer archive installs, the configured personal signer remains valid, and the synthetic sentinel survives. The subsequent proofs exercise the signed application using throwaway data. The keychain proof signs copies with a throwaway certificate in a throwaway keychain on the runner and must never run against a login keychain. None of these tests reads saved accounts or records protected media.

A finished run's proofs can be repeated without a new build: dispatch `personal-proof.yml` on `main` with the run id of a `personal-nightly` run whose `signed-candidate` and `frozen-plan` artifacts are still kept (14 days) and the full commit of the source branch whose proof scripts to run. It checks out that source, downloads those two artifacts with the workflow's own read-only token, and runs the same update proof and proofs as the nightly's proof job, with no secrets, no environment and nothing published. The proofs the source holds at that commit are the ones that run, so a fixed proof script is tried against an already signed candidate. The nightly's own proof job and this workflow share one proof step, and `pipeline.test.mjs` fails if they differ.

Run the personal tests on a Mac that stays awake. A Mac that sleeps mid-run wakes with every deadline already past, so a 16-minute `pipeline.test.mjs` run on 2026-12-10 was the Mac in maintenance sleep from 10:18 to 10:35, not slow code (the whole file takes about 16 s awake). `pipeline.test.mjs` and the smokes hold a `caffeinate` assertion for as long as they run, and a failed child process in `pipeline.test.mjs` reports its signal and wall time.

Sparkle authenticates the downloaded ZIP using the old Ed25519 update key. Sparkle itself permits that key to authorize a change in code identity; this pipeline separately pins and verifies the personal certificate and designated requirement. A failed sign, proof, source-branch lease, or publication leaves the previous feed in place. The `personal-updates` branch moves only after release assets are uploaded and the signed build has passed its proof.

A publish that fails before its release is public takes back what it created: it deletes the draft release and the `personal-N` tag, so the build number is free again, using a lease on the candidate commit so it never deletes a tag someone moved, and never a tag that has a published release. It leaves the source branch where the atomic push moved it, a fast-forward to a commit that was already pushed. The error and the run summary say what was undone and what could not be, and then name the tag and release to check by hand. Rerunning the publish job works when the plan merged no upstream commit; after a merge the source branch already holds the candidate, so start a new run, which plans the same build number again. A release that is already public stays when only the feed push fails; retry with a new build number.

GitHub's built-in publishing token deliberately has only `contents:write`. If upstream changes workflow files that it cannot push, the atomic source update stops and the run asks for an owner-reviewed source merge followed by a retry. Do not broaden signing secrets or add a long-lived workflow token to bypass that boundary.

These archives are not notarized. A manually downloaded archive can require macOS's normal Open Anyway approval. Never disable Gatekeeper globally or delete existing Keychain items as part of installation. The initial replacement retains the official bundle and credential namespace by the owner's explicit choice; it is not a second isolated everyday browser.
