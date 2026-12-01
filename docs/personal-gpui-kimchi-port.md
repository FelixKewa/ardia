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
- GPUI gaps the port fills: deleting a profile never removes its WebKit data (`coordinator.rs`
  `Intent::DeleteProfile`), and there is no quit-cancelled signal (`shell.rs` has only `on_app_quit`).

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
| Records, v1 document | `extensions/records.rs`, same layout: `<data dir>/WebKit Extensions/<store uuid>/extensions.json` and `<id>/<fingerprint>/`, 0700, atomic writes | — |
| `WebKitExtensionTabs.swift` | `extensions/tabs.rs`: `ExtensionTab {TabId, WindowId, Weak<WKWebView>}`, `ExtensionWindow {WindowId}`, a cached layout the coordinator pushes | `webkit/tabs.rs`: `materialize_webkit`, `close_webkit_page`/`forget_webkit_page`, `reconcile_webkit`, `on_webkit_event`, `adopt_held_tab` |
| `WebKitExtensionDelegate.swift` | `extensions/delegate.rs` (openWindows, focusedWindow, permission prompts approve only recorded grants, openNewTab) and `extensions/popup.rs` | `page.rs` new `hold_extension_tab(profile, url)` |
| `WebKitExtensionKeepAlive.swift` | `extensions/keep_alive.rs` | `control_signals.rs` sleep; `shell.rs` quit start, cancel and `on_app_quit` |
| `WebKitHub`/`WebKitTab` edits | — | `page.rs` `configuration(mtm, profile, private, extensions)` sets the controller only for tab pages and popups, never for worker windows or private; `open()` waits for `extensions::when_ready(profile)`; `held_in_store` compares the controller; close and retire call `extensions::closed(web)` |
| Profile deletion | — | `coordinator.rs` `Intent::DeleteProfile` calls `extensions::forget_profile` |
| Settings and socket entry points | `control_ops/webkit_extensions.rs` | `settings_services.rs`, `control_ops/table.rs` |
| `webKit.ts` state | `crates/ardia-state/src/webkit_extensions.rs` (the contract below) | `ardia-state/src/lib.rs` |
| `WebKitExtensions.tsx` pane | `crates/ardia-ui/src/settings/webkit_extensions.rs` | `settings/subpages.rs`, `rows.rs`, `panes.rs`, `keyword_phrases.rs`, `engines.rs`, `data.rs` |
| `WebKitToolbarExtensions.tsx` | — | `ardia-app/src/extensions.rs` (`build_extension_list`: a WebKit page gets WebKit items, a private WebKit tab gets none; `run_extension_action`; popup branches; `refresh_snapshots`), `ardia-ui` `host_data.rs` (`ExtensionItem.webkit`), `popovers/extension_menus.rs` |
| Telemetry | — | `webkit/telemetry.rs` `WEBKIT_COUNTS` (`webkit_extension_loads`, `_load_failures`, `_grants`, `_actions`, `_action_failures`, `_page_reloads`, `_keep_alives`, `_unloads`), `ardia-ui/src/settings/whats_sent.json` |

Tabs and windows: one `ExtensionWindow` per tabbed, non-private window of the host's profile. `tabs()` lists the
window's live WebKit pages in tab order. Active tab: the popup's target, else the window's active tab. `focusedWindow`
follows `focused_window_id`; `openWindows` puts it first. Activation, selection and focus notifications come from
reconcile diffs; a tab that moves window or profile is detached and attached again. Adapters read only the cached
layout, never the bridge or the store, because WebKit calls back synchronously.

Toolbar: WebKit items come back pinned, in load order, with a data-URL icon. Right-click offers "Manage WebKit
Extensions…". The first milestone presents `action.popupPopover()` attached to the tab's web view, with a 15 s
readiness timeout, and refuses popups in background instances. Embedding `popupWebView()` in GPUI's card comes later.

State: nothing goes into `session.json`, `BrowserState` or sync. Grants are device-local and live in the host's
`extensions.json`.

## Contract (`crates/ardia-state/src/webkit_extensions.rs`)

```rust
pub const SUPPORTED_PERMISSIONS: [&str; 6] = ["activeTab","contextMenus","scripting","storage","tabs","unlimitedStorage"];
pub const ALL_WEBSITES: [&str; 2] = ["http://*/*", "https://*/*"];
pub struct WebKitGrants { pub permissions: Vec<String>, pub origins: Vec<String> }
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
`SettingsCall::ChooseWebKitExtension(ProfileId)`, `InspectWebKitExtension{profile, path}`,
`LoadWebKitExtension{profile, path, fingerprint, grants}`, `DisableWebKitExtension{profile, id}`; changes mark
`WebKitExtensions(p)` stale; errors are user text; private profiles are refused.

Socket area `webkitExtensions.*`: `list{profile}`, `disable{profile, id}`, `show{tab, id}` always;
`inspect`, `load`, `grant` and `state{profile}` (keep-awake ids, tabs, focused window) only when test hooks are
allowed, as are loopback http grants.

## Work packages

- **WP-A, core host:** `crates/ardia-app/Cargo.toml` (objc2-web-kit `WKWebExtension*` features, objc2-app-kit
  `NSPopover`, a `[[test]] webkit_extensions` with `harness = false`), `src/webkit/extensions/`,
  `webkit/{mod,page,tabs,telemetry,retiring}.rs`, `extensions.rs`, `settings_services.rs`, `coordinator.rs`,
  `control_ops/`, `shell.rs`, `control_signals.rs`, `tests/webkit_extensions.rs`,
  `crates/ardia-telemetry/{old-app-fields,port-fields}.json`, and the contract file (written first, then frozen).
- **WP-B, UI and verification:** `crates/ardia-ui/src/settings/{webkit_extensions,subpages,panes,rows,keyword_phrases,engines}.rs`,
  `whats_sent.json`, `popovers/extension_menus.rs`, `mock.rs`, `tests/settings_webkit_extensions.rs`,
  `crates/ardia-state/src/engines.rs` copy, `scripts/personal/gpui-webkit-smoke.mjs`,
  `scripts/personal/launch-gpui-kimchi.sh`, and the GPUI section of `docs/personal-webkit-extensions.md`.

## Verification

- Rust unit tests replace the Swift and JS ones: package and records (NFD/NFC Korean names, legacy hash,
  link/FIFO/`..`, limits, corrupt documents), grant and review rules in the contract, keep-awake decisions, telemetry
  names. Native `tests/webkit_extensions.rs` against a loopback server covers the popup (dismiss, tab switch,
  `window.close()`, second click), reloads (reload or grant change answers; first approval, restore and disable
  don't reload) and restore (content script once). The 40 s keep-awake case runs only with
  `ARDIA_WEBKIT_EXTENSION_LIFETIME=1`.
- `scripts/personal/gpui-webkit-smoke.mjs` drives a hidden GPUI build over `<data dir>/ArdiaControl.sock` with
  the old smoke's checks plus pages reloaded after a grant change, keep-awake held while the fixture is open, and
  popups refused in the background.
- `scripts/gpui-checks.sh --touched test` while iterating; the full run before any push. The schema step needs
  `scripts/telemetry/old-app-fields.mjs` regenerated and the personal counts listed in `port-fields.json`
  `not_yet` until their Rust literals exist.

## Later, for the packaged personal build

Personal signing and keychain, the WebCrypto master key file (hooked in `page.rs` `data_store()` for every store),
imported preview stores, adopting the old app's `WebKit Extensions` folder (`ardia-app/src/adopt.rs`; formats and
store ids match), `contextMenus` items, the embedded popup, sharing across profiles, and switching the nightly to
`scripts/release/gpui-archive.sh`.
