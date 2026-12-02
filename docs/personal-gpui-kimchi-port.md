# Porting the WebKit extension host to the GPUI app

The personal branch `codex/gpui-kimchi` is `codex/webkit-kimchi` merged with upstream's GPUI Mac app. GPUI has its
own Rust WebKit tabs (`crates/ardia-app/src/webkit/`) and no WebKit extension support. This plan ports the
personal host from `packages/ardiacore/ios/WebKitExtension*.swift` to Rust with objc2-web-kit, which already has
every `WKWebExtension*` binding. The behaviour contract is `docs/personal-webkit-extensions.md`.

## Ground facts

- GPUI's minimum macOS is 12.0; `WKWebExtension*` needs 15.4. Gate at runtime with
  `AnyClass::get(c"WKWebExtensionController")`.
- `page::store_identifier(scope, profile)` (`crates/ardia-app/src/webkit/page.rs`) is the old Swift
  `storeIdentifier` formula (`ardia.webkit|<data dir>|<profile>`). Reuse it for the controller identifier so the
  per-profile, per-data-dir namespace holds and old extension data can line up later.
- In objc2-web-kit 0.3.2 every Tab, Window and ControllerDelegate method is optional.
- GPUI gaps the port fills: deleting a profile never removed its WebKit data (`coordinator.rs`
  `Intent::DeleteProfile`), and `shell.rs` has no quit-cancelled signal (only `on_app_quit`), so keeping
  backgrounds awake follows the coordinator's quit attempts.
- WebKit's extension errors are forwarding proxies. Read their text through CoreFoundation (`CFError`):
  objc2's `localizedDescription` panics on them in debug builds.
- Removing session storage fails once an extension is unloaded, so profile deletion removes only local and
  synchronized storage. Session storage lives in memory.

## Fixes the port must keep, each with a test

| Old commit | Behaviour |
| --- | --- |
| 1946f6049 | The popup opens again after it was dismissed: keep the presented `NSPopover` and action, drop both on `popoverDidClose`, call `closePopup` once, never read `popupPopover` again after a close |
| 6f892620e | Loading an extension again, or changing its grants, reloads the open pages its content scripts run on |
| eef5e00d0 | The background stays awake (20 s `loadBackgroundContent` timer) while a page runs its content scripts; nothing wakes it while asleep or quitting |
| package rules | NFC filename hashing with the legacy raw hash accepted on restore; symlink, FIFO and `..` refusal; size limits |
| owner rules | Private windows have no extension host; all-websites access is the explicit `http://*/*` and `https://*/*` patterns, never `<all_urls>`; each profile has its own controller and data store, so availability in another profile never merges accounts or data |

## Mapping

| Personal piece | GPUI home | Existing hooks |
| --- | --- | --- |
| `WebKitExtensions.swift` (hosts per profile, availability, private refusal, counts) | `crates/ardia-app/src/webkit/extensions/mod.rs` | `webkit/mod.rs` |
| `WebKitExtensionHost.swift` | `extensions/host.rs`: controller config (identifier `store_identifier`, default data store `page::data_store(profile)`), contexts (`webkit-extension://<id>/`, `hasAccessToPrivateData=false`), restore, load/grant/unload with rollback, 64 pt PNG icons, `forget` | `page.rs` `data_store()`, `scope()` |
| `WebKitExtensionPackage.swift` | `extensions/package.rs`, pure Rust (`openat(O_NOFOLLOW)`, `icu_normalizer` NFC, `sha2`, 512 MB / 50k files) | — |
| Records, v1 document | `extensions/records.rs`, same folder and layout as the old app: `<data>/Chromium/WebKit Extensions/<store uuid>/extensions.json` and `<id>/<fingerprint>/`, 0700, atomic writes; a document this version can't read is renamed aside before the first save, and unfinished copies are swept at start | — |
| `WebKitExtensionTabs.swift` | `extensions/tabs.rs`: `ExtensionTab {TabId, WindowId, Weak<WKWebView>}`, `ExtensionWindow {WindowId}`, a cached layout the coordinator pushes | `webkit/tabs.rs`: `materialize_webkit`, `close_webkit_page`/`forget_webkit_page`, `reconcile_webkit`, `on_webkit_event`, `adopt_held_tab` |
| `WebKitExtensionDelegate.swift` | `extensions/delegate.rs` (openWindows, focusedWindow, permission prompts approve only recorded grants, openNewTab) and `extensions/popup.rs` | `page.rs` `hold_worker_window(profile, url)` holds an extension's new tab until it is adopted |
| `WebKitExtensionKeepAlive.swift` | `extensions/keep_alive.rs`, which observes `NSWorkspace` sleep itself (`control_signals.rs` observes only once a plugin subscribes) | `coordinator.rs` `claim_quit_attempt`, `end_quit_attempt`, `quit_cancelled_by_engine`, `hold_for_quit` |
| `WebKitHub`/`WebKitTab` edits | — | `page.rs` `configuration()` gives every page that isn't private its profile's controller, including a window a service worker opens, which becomes a tab (as in the old app); only the download resume host (`downloads.rs`) has none. `open()` waits for `extensions::when_ready(profile)`; `held_in_store` compares the controller; retiring a page calls `extensions::closed(web)` |
| Profile deletion | — | `coordinator.rs` `Intent::DeleteProfile` calls `forget_webkit_extensions`, which forgets only data that no remaining profile shares; a removal a quit interrupted finishes at the next launch, from `orphaned_profile_data` |
| Settings and socket entry points | `control_ops/webkit_extensions.rs` | `settings_services.rs`, `control_ops/table.rs`, `control_ops/parity.rs` (`PERSONAL` methods) |
| `webKit.ts` state | `crates/ardia-state/src/webkit_extensions.rs` (the contract below) | `ardia-state/src/lib.rs` |
| `WebKitExtensions.tsx` pane | `crates/ardia-ui/src/settings/webkit_extensions.rs` | `settings/subpages.rs`, `rows.rs`, `panes.rs`, `keyword_phrases.rs`, `engines.rs`, `data.rs` |
| `WebKitToolbarExtensions.tsx` | `extensions/toolbar.rs` | `ardia-app/src/extensions.rs` (`build_extension_list`: a WebKit page gets WebKit items, a private WebKit tab gets none; `run_extension_action`; pin, reorder and remove leave WebKit items alone; `refresh_snapshots`), `ardia-ui` `host_data.rs` (`ExtensionItem.webkit`), `popovers/extension_menus.rs` |
| Telemetry | — | `webkit/telemetry.rs` `WEBKIT_COUNTS` (`webkit_extension_loads`, `_load_failures`, `_grants`, `_actions`, `_action_failures`, `_page_reloads`, `_keep_alives`, `_unloads`), `ardia-ui/src/settings/whats_sent.json`; each count carries the consent of its operation, which `counted/guard.rs` checks |

Tabs and windows: one `ExtensionWindow` per window with tabs of the host's profile, main and Little Ardia alike,
never private ones. `tabs()` lists the window's live WebKit pages in tab order. Active tab: the popup's target, else
the window's active tab. `focusedWindow` follows `BrowserState`'s `focus_order.first()`; `openWindows` puts it first.
Activation, selection and focus notifications come from reconcile diffs; a tab that moves window or profile is
detached and attached again, and a popup closes when its tab stops being the shown one. Adapters read only the cached
layout, never the bridge or the store, because WebKit calls back synchronously.

Toolbar: WebKit items come back pinned, in the host's list order (by id, as in the old app), with a data-URL icon.
Right-click offers "Manage WebKit Extensions…". A click that fails shows an error toast. The first milestone presents `action.popupPopover()` attached to the tab's web view, with a 15 s
readiness timeout, and refuses popups in background instances. Embedding `popupWebView()` in GPUI's card comes later.

State: nothing goes into `session.json`, `BrowserState` or sync. Grants are device-local and live in the host's
`extensions.json`.

## Contract (`crates/ardia-state/src/webkit_extensions.rs`)

```rust
pub const SUPPORTED_PERMISSIONS: [&str; 6] = ["activeTab","contextMenus","scripting","storage","tabs","unlimitedStorage"];
pub const ALL_WEBSITES: [&str; 2] = ["http://*/*", "https://*/*"];
pub struct WebKitGrants { pub permissions: Vec<String>, pub origins: Vec<String> }
pub struct WebKitChoice { pub path: Option<String> }
pub struct WebKitInspection { pub path: String, pub fingerprint: String, pub name: String, pub version: String,
  pub requested_permissions: Vec<String>, pub requested_origins: Vec<String>, pub supported_permissions: Vec<String>, pub errors: Vec<String> }
pub struct WebKitExtensionRow { pub id: String, pub name: String, pub version: String, pub path: String,
  pub fingerprint: String, pub enabled: bool, pub loaded: bool, pub requested_permissions: Vec<String>, pub requested_origins: Vec<String>,
  pub granted_permissions: Vec<String>, pub granted_origins: Vec<String>, pub errors: Vec<String>, pub icon: Option<String> }
pub struct WebKitExtensionList { pub available: bool, pub extensions: Vec<WebKitExtensionRow> }
pub struct WebKitChange { pub row: WebKitExtensionRow, pub pages_reloaded: u32 }
pub fn exact_host(pattern: &str, loopback: bool) -> bool;
pub fn grantable(pattern: &str, requested: &[String], loopback: bool) -> bool;
pub fn typed_host(input: &str, requested: &[String]) -> Option<String>;
pub fn allows(url: &str, origins: &[String], loopback: bool) -> bool;
pub fn carried_grants(installed: Option<&WebKitExtensionRow>, pkg: &WebKitInspection) -> WebKitGrants;
```

Serde uses camelCase. `grantable` accepts an exact `https://host/*` covered by the request, or `ALL_WEBSITES` only
when the request covers every host, never `<all_urls>`; the host re-checks with `WKWebExtensionMatchPattern`.

Settings messages (`ardia-ui/src/settings/data.rs`): `SettingsQuery::WebKitExtensions(ProfileId)`,
`SettingsCall::ChooseWebKitExtension(ProfileId)` (answers `WebKitChoice`), `InspectWebKitExtension{profile, path}`,
`LoadWebKitExtension{profile, path, fingerprint, grants}`, `DisableWebKitExtension{profile, id}`; changes mark
`WebKitExtensions(p)` stale; errors are user text; private profiles are refused.

Socket area `webkitExtensions.*`: `list{profile}`, `disable{profile, id}`, `show{tab, id}` always;
`inspect`, `load`, `grant` and `state{profile}` (keep-awake ids, tabs, focused window) only when test hooks are
allowed, as are loopback http grants.

## Work packages

- **WP-A, core host:** `crates/ardia-app/Cargo.toml` (objc2-web-kit `WKWebExtension*` features, objc2-app-kit
  `NSPopover`, a `[[test]] webkit_extensions` with `harness = false`), `src/webkit/extensions/`,
  `webkit/{mod,page,tabs,telemetry}.rs`, `extensions.rs`, `settings_services.rs`, `coordinator.rs`,
  `control_ops.rs`, `control_ops/`, `counted/guard.rs`, `tests/webkit_extensions.rs`,
  `crates/ardia-telemetry/{old-app-fields,port-fields}.json`, the contract file (written first, then frozen), and its
  fields and messages in `ardia-ui` (`host_data.rs`, `settings/data.rs`).
- **WP-B, UI and verification:** `crates/ardia-ui/src/settings/{webkit_extensions,subpages,panes,rows,keyword_phrases,engines}.rs`,
  `whats_sent.json`, `popovers/extension_menus.rs`, `mock.rs`, `tests/settings_webkit_extensions.rs`,
  `crates/ardia-state/src/engines.rs` copy, `scripts/personal/gpui-webkit-smoke.mjs`,
  `scripts/personal/launch-gpui-kimchi.sh`, and the GPUI section of `docs/personal-webkit-extensions.md`.

## Verification

- Rust unit tests replace the Swift and JS ones: package and records (NFD/NFC Korean names, legacy hash,
  link/FIFO/`..`, limits, corrupt documents), grant and review rules in the contract, the sleep and quit gate on
  keeping backgrounds awake, the window layout, toolbar items and telemetry names. Native
  `tests/webkit_extensions.rs` against a loopback server covers the popup (dismiss, tab switch, `window.close()`,
  second click, navigation), reloads (reload or grant change answers; first approval, restore and disable don't
  reload), tabs a popup opens, private windows, profiles staying apart, all-websites grants, profile deletion with
  shared data, and restore in a second launch (content script once). The 40 s keep-awake case runs only with
  `ARDIA_WEBKIT_EXTENSION_LIFETIME=1`.
- `scripts/personal/gpui-webkit-smoke.mjs` drives a hidden GPUI build over `<data dir>/ArdiaControl.sock` with
  the old smoke's checks plus pages reloaded after a grant change, keep-awake held while the fixture is open, and
  popups refused in the background.
- `scripts/gpui-checks.sh --touched test` while iterating; the full run before any push. The schema step needs
  `scripts/telemetry/old-app-fields.mjs` regenerated and the personal counts listed in `port-fields.json`
  `not_yet` until their Rust literals exist.

## Packaged build contract

Frozen between the app and the pipeline. `<data>` is the app's data folder.

### Info.plist

| Key | Value | Read by the app |
| --- | --- | --- |
| `CFBundleIdentifier` / `CFBundleExecutable` | `com.ardia.browser` / `Ardia` | yes |
| `ACPersonalBuild` | boolean `true` | yes: with the pin, marks a personal build |
| `ACPersonalSigningCertificateSHA256` | 64 lowercase hex digits of the leaf certificate | yes |
| `ACUpdateChannel` | the release config's channel; a saved choice lives in the default `ACPersonalUpdateChannel` | yes |
| `ACReleaseNotesURL` | `https://github.com/<owner>/<repo>/releases/tag/personal-<build>` | yes: About links |
| `SUFeedURL`, `SUPublicEDKey` | the personal https feed and key; the official ones never survive | yes |
| `SUVerifyUpdateBeforeExtraction`, `SURequireSignedFeed`, `SUEnableAutomaticChecks` | boolean `true` | Sparkle |
| `SUSignedFeedFailureExpirationInterval` | integer `0` | Sparkle |
| `SUDefaultsDomain` | `com.ardia.browser.personal.updates` | Sparkle |
| `CFBundleVersion` / `CFBundleShortVersionString` | `<build>` / `<version>-nightly.<build>`, shown as `<version> Personal <build>` | yes |
| `ArdiaMacApp` | `gpui` | pipeline |
| `ArdiaEngineMatch` | `exact` | yes: telemetry |
| `ArdiaEngineKey` | the 40-digit key `engine/engine-key.sh --platform macos` prints | pipeline |

### Launch

| `launch` | Meaning |
| --- | --- |
| `standard` | neither `ACPersonal` key is present |
| `verified` | both are valid, the running code matches the pin, and `ARDIA_DATA_DIR` is unset |
| `isolated` | the same with `ARDIA_DATA_DIR` outside every live Ardia support folder |

A personal build that fails these checks, or finds the preview import lock beside its live data, exits with status
78 before it adopts data or starts the engine. Chromium gets the mock keychain when `ARDIA_DATA_DIR` is set, or
when the build is neither team signed nor `verified`. `ARDIA_UPDATE_FEED` counts in a personal build only when
`ARDIA_DATA_DIR` is set; a staged update must be a personal `com.ardia.browser` build, signed like the running app,
with the same pin, key and feed.

`--data-dir <folder>` is the same as `ARDIA_DATA_DIR=<folder>`: the app exports the flag's folder to the variable before
anything reads it. A personal build also takes the home folder from the user database, not from `HOME`, and exits with
78 when `HOME` is unset or names another folder.

### Test settings

`ARDIA_TEST` entries are honoured only when test hooks are allowed (a scratch data folder, and not a release build
under `com.ardia.browser`):

- `keychain=file` (mock keychain only) reads the stand-in files below instead of the built-in mock.
- `keychainFail=decode|denied|interaction|entitlement|io` fails every stand-in read with that status.
- `importedStores=scratch`, and never under bundle id `com.ardia.browser`, even in a debug build: the instance
  reads its own `<data>/Chromium/WebKit Imported Stores.json` with the checks 1006 applies to an installed copy's
  (a regular file the user owns, not a link, 1 byte to 1 MB; version 1; `destination` equal to `<data>/Chromium`;
  at most 100 entries, no profile or store twice, each with a standardised absolute source folder other than `<data>`
  and a profile name and store id that match their re-derivation). Its source stores are those of the same bundle id.

### Files in `<data>/Chromium`

| File | Contents |
| --- | --- |
| `Test Safe Storage Key` | the stand-in Safe Storage secret, raw bytes; absent means missing, empty means decode failure |
| `Test WebCrypto Master Key` | the stand-in old WebKit keychain item: base64 of 16 bytes |
| `Test App Keychain Log` | appended lines `find safe-storage\|webcrypto found\|missing\|failed <status>` and `resolved <source>` |
| `WebCrypto Master Key` | the sealed key (system keychain or `keychain=file`) |
| `Mock WebCrypto Master Key` | the sealed key with the built-in mock |

A sealed key is `ArdiaWCK`, byte `0x01`, a 12-byte nonce, 16 bytes of ciphertext and a 16-byte tag (53 bytes):
AES-256-GCM over the 16-byte key with the 9-byte header as additional data, keyed by HKDF-SHA256 of the Safe Storage
secret (no salt, info `ardia.webcrypto.master-key.v1`). An unusable file is set aside as
`<name>.unreadable-<milliseconds>`. The built-in mock's secret is `mock_password`.

Only an installed, foreground instance without the mock keychain reads the system keychain. A scratch instance with
the mock keychain reads the mock or the stand-in. Every other instance reads nothing.

### `personal.state`

A socket method answered only when test hooks are allowed. Parameter `profile` (a regular profile id; the default
profile without it).

```json
{
  "launch": "isolated",
  "mockKeychain": true,
  "webCrypto": { "source": "file", "requested": true },
  "importedStores": [{ "profile": "preview-import-<32 hex>", "storeId": "<UUID>" }],
  "storeId": "<UUID>"
}
```

- `webCrypto.source` is `null` until resolved, then `file`, `migrated`, `generated`, `regenerated`, `rewrapped`,
  `legacy` or `unavailable`. `requested` turns `true` once WebKit asks for the key.
- `importedStores` lists what `<data>/Chromium/WebKit Imported Stores.json` maps. As in the old app, a normal launch
  reads it only in an installed copy (no `ARDIA_DATA_DIR`, bundle `com.ardia.browser`); a proof copy reads it with
  `ARDIA_TEST=importedStores=scratch`, and sees `[]` without it even with a file there.
- `storeId` is the uppercase UUID of the website data store that profile's pages use.

### Launch receipt

`<data>/personal-launch.json`, so a proof can read a `verified` launch, where no test hook answers. `<data>` is
`~/Library/Application Support/com.ardia.browser` for a verified launch and `ARDIA_DATA_DIR` for an isolated one.

```json
{
  "version": 1,
  "launch": "verified",
  "mockKeychain": false,
  "webCrypto": { "source": "file", "requested": false },
  "safeStorageReads": 1,
  "build": "1007",
  "pid": 4242,
  "startedAt": 1795000000000
}
```

- Written only by a `verified` or `isolated` launch, once it holds the data folder's instance lock: after the launch
  keychain read and before Chromium starts. A refused launch, a second launch handing off to a running app, a prewarm
  run and a build without `ACPersonal` keys write nothing.
- Written again when `webCrypto.source` changes, when WebKit first asks for the key, and after any further keychain
  read. Each write replaces the whole file atomically, mode `0600`. The app never reads it.
- `safeStorageReads` counts the app's own reads of the `Ardia Safe Storage` item (or its stand-in) in this launch,
  not Chromium's. `build` is `CFBundleVersion`; `startedAt` is the launch time in milliseconds since 1970. A reader
  checks that `pid` is the process it started.
- `webCrypto` is as in `personal.state`.
- It holds no secret material: only these states, counts, the build, the process id and the time.

## App side of the packaged build

| Old piece | GPUI home |
| --- | --- |
| `ArdiaPersonalSigning.mm` | `personal/mod.rs` (launch decision), `personal/signing.rs` (pinned certificate), `personal/scratch.rs` (test data clear of live data). `boot.rs` decides before the prewarm exit |
| Mock keychain rule | `cli.rs` `mock_keychain_for` |
| `AppKeychain.swift`, `LaunchKeychain.swift` | `personal/keychain.rs`; `personal::prepare_launch` runs once the engine loaded and before it starts |
| `WebCryptoKeyFile.swift`, `WebCryptoMasterKey.swift` | `personal/webcrypto.rs` and `webcrypto/key_file.rs`, tested against files the Swift code sealed |
| `WebCryptoStoreKeys.swift` | `webkit/store_keys.rs`; persistent stores answer through `notification_workers.rs`. A test fails when a new website data store lacks the delegate |
| `WebKitImportedStores.swift` | `personal/imported_stores.rs`, used by `page.rs` for pages and extension hosts |
| `PersonalUpdatePolicy.swift`, `StagedSurvey.swift`, `AppBuildIdentity.swift` | `personal/update_policy.rs`, `updater.rs`, `app_commands.rs` |
| Launch receipt, `personal.state` | `personal/receipt.rs`, `control_ops/personal.rs` |

As before, a staged update that doesn't match pauses updates until it is removed, and Check for Updates says one is
pending.

Differences from the old app:

- The app sends no new telemetry. The key's source and WebKit's request go to the log
  (`[webcrypto] master key: …`), as before.
- Records a development build saved in `<data>/WebKit Extensions` aren't moved by the app.

## Stage 1 notes

The branch merges upstream only through `0f0e732db`, the newest commit whose Mac engine, `748fc07d82c0`, is
published. `c1314ced9` moves the engine key to `5f62136af4c9`, which has no row in `prebuilt-engines.tsv` yet, and a
personal build needs the exact engine. These come in with the next merge once upstream publishes it:

- `c1314ced9` Engine replica: newest cookie of a batch wins, sync writes share Chrome's quota, alarms keep persistence, hosts resolve in any case, clears stop carried storage writes (#5609). This commit changes the engine.
- `9e936344c` GPUI security: capture auto-accept switches, sign-in tab closes, notification scoping, trusted PiP events (#5586). **Security fix.**
- `934b9e5eb` AGENTS: a PR waiting on a review round, a real-input check or a decision carries the hold label.
- `151aeb1b0` Land gate: one required check that is green only when a PR can land (#5627).
- `35c9ba319` AGENTS: PRs merge only after their author adds the land label.
- `3767d9ab4` GPUI: native messaging hosts for password-manager apps (#5269).

## Pinned behind upstream

While the branch waits for an engine, origin/main moves on and its `scripts/gpui-checks.sh` and `scripts/agent/run`
change with it. `scripts/lib/current-copy.sh` then refuses the branch's older copies (exit 65: "this is an old copy"),
and no push record can be written. Don't spoof `CI`, and don't merge origin/main to get past it. Refresh the tooling:

1. Name the origin/main commit: `git rev-parse origin/main`.
2. Write origin/main's blob of each refused script over the branch's, as `git show origin/main:<path> > <path>` with
   mode 755, and read what the new `scripts/gpui-checks.sh` sources and calls. Take another script only when it
   differs in more than comments and the new one needs it. Stop and ask when it needs a crate-side file this tree
   lacks.
3. Commit only those blobs, naming the origin/main commit in the message, then run the full checks again.

A run records only with `fmt` and `clippy` among its steps. The default steps now include `lint`, which needs
`ast-grep`. On a pinned tree the default run stops at upstream's newer lint rules, which flag upstream code older than
this branch's base, so recorded runs name their steps (`fmt clippy test schema bundle`) and run `lint` separately over
the areas the branch changed, until the merge that unpins it.

## Later, for the packaged personal build

`contextMenus` items, the embedded popup, sharing across profiles, and switching the nightly to
`scripts/release/gpui-archive.sh`.
