pub mod imported_stores;
pub mod keychain;
pub mod signing;
pub mod update_policy;
pub mod webcrypto;

mod receipt;
mod scratch;

use std::collections::BTreeMap;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::{NSData, NSNumber, NSString};
use serde_json::Value;

pub use receipt::{Status, WebCryptoStatus, start_receipt, status, update};
pub use scratch::safe_scratch;

pub const BUNDLE_ID: &str = crate::cli::RELEASE_BUNDLE_ID;
pub const LEGACY_BUNDLE_ID: &str = "com.netnyahoo.browser";
pub const REFUSED_EXIT: i32 = 78;
pub const MARKER_KEY: &str = "ACPersonalBuild";
pub const PIN_KEY: &str = "ACPersonalSigningCertificateSHA256";
const MIGRATION_LOCK: &str = "Library/Application Support/com.ardia.browser.preview-import.lock";
const READ_KEYS: [&str; 9] = [
    MARKER_KEY,
    PIN_KEY,
    "ACReleaseNotesURL",
    "ACUpdateChannel",
    "CFBundleIdentifier",
    "CFBundleShortVersionString",
    "CFBundleVersion",
    "SUFeedURL",
    "SUPublicEDKey",
];

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFGetTypeID(object: *const std::ffi::c_void) -> usize;
    fn CFBooleanGetTypeID() -> usize;
}

fn is_boolean(object: &AnyObject) -> bool {
    unsafe { CFGetTypeID(std::ptr::from_ref(object).cast()) == CFBooleanGetTypeID() }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info(BTreeMap<String, Value>);

impl<K: Into<String>, const N: usize> From<[(K, Value); N]> for Info {
    fn from(entries: [(K, Value); N]) -> Self {
        Self(
            entries
                .into_iter()
                .map(|(key, value)| (key.into(), value))
                .collect(),
        )
    }
}

impl Info {
    pub fn main() -> &'static Info {
        static MAIN: OnceLock<Info> = OnceLock::new();
        MAIN.get_or_init(Info::of_this_app)
    }

    fn of_this_app() -> Info {
        let bundle: Option<Retained<AnyObject>> =
            unsafe { msg_send![class!(NSBundle), mainBundle] };
        let dictionary: Option<Retained<AnyObject>> =
            bundle.and_then(|bundle| unsafe { msg_send![&*bundle, infoDictionary] });
        let Some(dictionary) = dictionary else {
            return Info::default();
        };
        Info::read_with(|key| unsafe { msg_send![&*dictionary, objectForKey: key] })
    }

    pub fn from_plist(bytes: &[u8]) -> Option<Info> {
        let data = NSData::with_bytes(bytes);
        let found: Option<Retained<AnyObject>> = unsafe {
            msg_send![
                class!(NSPropertyListSerialization),
                propertyListWithData: &*data,
                options: 0usize,
                format: std::ptr::null_mut::<usize>(),
                error: std::ptr::null_mut::<*mut AnyObject>()
            ]
        };
        let found = found?;
        let dictionary: bool = unsafe { msg_send![&*found, isKindOfClass: class!(NSDictionary)] };
        dictionary.then(|| Info::read_with(|key| unsafe { msg_send![&*found, objectForKey: key] }))
    }

    fn read_with(find: impl Fn(&NSString) -> Option<Retained<AnyObject>>) -> Info {
        let entries = READ_KEYS.iter().filter_map(|key| {
            let found = find(&NSString::from_str(key))?;
            let value = if let Some(text) = found.downcast_ref::<NSString>() {
                Value::from(text.to_string())
            } else if let Some(number) = found.downcast_ref::<NSNumber>() {
                if is_boolean(&found) {
                    Value::Bool(number.as_bool())
                } else {
                    Value::from(number.as_i64())
                }
            } else {
                Value::Null
            };
            Some(((*key).to_owned(), value))
        });
        Info(entries.collect())
    }

    pub fn text(&self, key: &str) -> Option<&str> {
        self.0.get(key).and_then(Value::as_str)
    }

    pub fn is_personal(&self) -> bool {
        self.0.contains_key(MARKER_KEY) || self.0.contains_key(PIN_KEY)
    }

    pub fn marked(&self) -> bool {
        self.0.get(MARKER_KEY) == Some(&Value::Bool(true))
    }

    pub fn pin(&self) -> Option<&str> {
        self.text(PIN_KEY).filter(|pin| {
            pin.len() == 64
                && pin
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Launch {
    Standard,
    Verified,
    Isolated,
    Refused,
    MigrationPending,
}

impl Launch {
    pub fn name(self) -> &'static str {
        match self {
            Launch::Standard => "standard",
            Launch::Verified => "verified",
            Launch::Isolated => "isolated",
            Launch::Refused => "refused",
            Launch::MigrationPending => "migrationPending",
        }
    }

    pub fn refusal(self) -> Option<&'static str> {
        match self {
            Launch::Refused => Some("The signature or test-data location failed verification."),
            Launch::MigrationPending => Some(
                "A preview import is unfinished. Keep both browsers closed and recover from the verified backup before opening Ardia Personal. Do not remove the import lock by hand.",
            ),
            _ => None,
        }
    }

    pub fn personal(self) -> bool {
        matches!(self, Launch::Verified | Launch::Isolated)
    }
}

pub struct Homes<'a> {
    pub account: &'a Path,
    pub environment: Option<&'a Path>,
}

impl<'a> Homes<'a> {
    pub fn agreeing(home: &'a Path) -> Self {
        Self {
            account: home,
            environment: Some(home),
        }
    }

    fn agree(&self) -> bool {
        self.environment
            .is_some_and(|environment| crate::cli::same_folder(environment, self.account))
    }
}

pub fn account_home() -> Option<PathBuf> {
    let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
    let mut found: *mut libc::passwd = std::ptr::null_mut();
    let mut buffer = vec![0u8; 16 * 1024];
    let status = unsafe {
        libc::getpwuid_r(
            libc::getuid(),
            &mut entry,
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            &mut found,
        )
    };
    if status != 0 || found.is_null() || entry.pw_dir.is_null() {
        return None;
    }
    let home = unsafe { std::ffi::CStr::from_ptr(entry.pw_dir) };
    let home = PathBuf::from(std::ffi::OsStr::from_bytes(home.to_bytes()));
    home.is_absolute().then_some(home)
}

pub fn home() -> Option<&'static Path> {
    static HOME: OnceLock<Option<PathBuf>> = OnceLock::new();
    HOME.get_or_init(account_home).as_deref()
}

pub fn launch_for(
    info: &Info,
    bundle_id: Option<&str>,
    data_dir: Option<&Path>,
    homes: Homes<'_>,
    verify: &dyn Fn(&str) -> bool,
) -> Launch {
    if !info.is_personal() {
        return Launch::Standard;
    }
    let Some(pin) = info
        .pin()
        .filter(|_| info.marked() && bundle_id == Some(BUNDLE_ID))
    else {
        return Launch::Refused;
    };
    if !homes.agree() {
        return Launch::Refused;
    }
    let home = homes.account;
    if data_dir.is_some_and(|dir| !safe_scratch(dir, home)) || !verify(pin) {
        return Launch::Refused;
    }
    if data_dir.is_some() {
        return Launch::Isolated;
    }
    match std::fs::symlink_metadata(home.join(MIGRATION_LOCK)) {
        Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => Launch::Verified,
        _ => Launch::MigrationPending,
    }
}

static LAUNCH: OnceLock<Launch> = OnceLock::new();

pub fn authorize(data_dir: Option<&Path>) -> Launch {
    *LAUNCH.get_or_init(|| {
        let environment = std::env::var_os("HOME").map(PathBuf::from);
        launch_for(
            Info::main(),
            crate::cli::main_bundle_id().as_deref(),
            data_dir,
            Homes {
                account: home().unwrap_or(Path::new("")),
                environment: environment.as_deref(),
            },
            &signing::running_code_matches,
        )
    })
}

pub fn current() -> Launch {
    LAUNCH.get().copied().unwrap_or_else(|| {
        if Info::main().is_personal() {
            Launch::Refused
        } else {
            Launch::Standard
        }
    })
}

fn process_name() -> String {
    let info: Retained<AnyObject> = unsafe { msg_send![class!(NSProcessInfo), processInfo] };
    let name: Retained<NSString> = unsafe { msg_send![&*info, processName] };
    name.to_string()
}

fn webkit_bundle_name(bundle: Option<String>, process: impl FnOnce() -> String) -> String {
    bundle.filter(|id| !id.is_empty()).unwrap_or_else(process)
}

pub fn prepare_launch(config: &crate::cli::LaunchConfig) {
    let folder = config.chromium_data_dir();
    let mock = config.launch_options().mock_keychain;
    let bundle = crate::cli::main_bundle_id();
    let webkit_bundle = webkit_bundle_name(bundle.clone(), process_name);
    let requested = crate::cli::test_hooks_allowed(config.scratch)
        .then(|| std::env::var(crate::control_peer::TEST_ENV).ok())
        .flatten();
    let test = |key: &str| {
        requested
            .as_deref()
            .and_then(|text| crate::control_peer::test_value(text, key))
    };
    update(|status| status.mock_keychain = mock);
    imported_stores::configure(imported_stores::Setup {
        destination: folder.clone(),
        data_dir_named: config.data_dir_named,
        bundle,
        scratch_requested: config.scratch && test("importedStores").as_deref() == Some("scratch"),
    });
    if webcrypto::webkit_asks_for_keys() {
        webcrypto::start(keychain::plan(
            keychain::Circumstances {
                folder: &folder,
                named: config.data_dir_named,
                background: config.background,
                mock,
                bundle: webkit_bundle,
            },
            &test,
        ));
    }
    start_receipt(
        &config.data_dir,
        current(),
        Info::main().text("CFBundleVersion").unwrap_or_default(),
    );
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const PIN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn personal() -> Info {
        Info::from([(MARKER_KEY, json!(true)), (PIN_KEY, json!(PIN))])
    }

    fn home() -> tempfile::TempDir {
        let home = tempfile::tempdir().expect("home");
        std::fs::create_dir_all(home.path().join("Library/Application Support")).expect("support");
        home
    }

    #[test]
    fn only_a_marked_pinned_and_verified_release_bundle_launches_as_personal() {
        let home = home();
        let accept = |pin: &str| pin == PIN;
        let decide = |info: &Info, bundle: &str| {
            launch_for(
                info,
                Some(bundle),
                None,
                Homes::agreeing(home.path()),
                &accept,
            )
        };
        assert_eq!(decide(&Info::default(), BUNDLE_ID), Launch::Standard);
        assert_eq!(decide(&personal(), BUNDLE_ID), Launch::Verified);
        assert_eq!(decide(&personal(), "com.example.copy"), Launch::Refused);
        for broken in [
            Info::from([(MARKER_KEY, json!(true))]),
            Info::from([(PIN_KEY, json!(PIN))]),
            Info::from([(MARKER_KEY, json!(false)), (PIN_KEY, json!(PIN))]),
            Info::from([(MARKER_KEY, json!("YES")), (PIN_KEY, json!(PIN))]),
            Info::from([(MARKER_KEY, json!(1)), (PIN_KEY, json!(PIN))]),
            Info::from([
                (MARKER_KEY, json!(true)),
                (PIN_KEY, json!(PIN.to_uppercase())),
            ]),
            Info::from([(MARKER_KEY, json!(true)), (PIN_KEY, json!(&PIN[1..]))]),
        ] {
            assert_eq!(decide(&broken, BUNDLE_ID), Launch::Refused, "{broken:?}");
        }
        assert_eq!(
            launch_for(
                &personal(),
                Some(BUNDLE_ID),
                None,
                Homes::agreeing(home.path()),
                &|_| false
            ),
            Launch::Refused
        );
    }

    #[test]
    fn an_unfinished_preview_import_holds_back_only_the_live_data() {
        let home = home();
        let scratch = tempfile::tempdir().expect("scratch");
        std::fs::write(home.path().join(MIGRATION_LOCK), "{}").expect("lock");
        let decide = |data: Option<&Path>| {
            launch_for(
                &personal(),
                Some(BUNDLE_ID),
                data,
                Homes::agreeing(home.path()),
                &|_| true,
            )
        };
        assert_eq!(decide(None), Launch::MigrationPending);
        assert_eq!(decide(Some(scratch.path())), Launch::Isolated);
    }

    #[test]
    fn a_home_that_is_unset_or_not_the_account_home_refuses_a_personal_launch() {
        let account = home();
        let elsewhere = tempfile::tempdir().expect("elsewhere");
        let live = account
            .path()
            .join("Library/Application Support/com.ardia.browser");
        std::fs::create_dir_all(&live).expect("live");
        let verified = std::cell::Cell::new(false);
        let decide = |environment: Option<&Path>, data: Option<&Path>| {
            launch_for(
                &personal(),
                Some(BUNDLE_ID),
                data,
                Homes {
                    account: account.path(),
                    environment,
                },
                &|_| {
                    verified.set(true);
                    true
                },
            )
        };
        assert_eq!(
            decide(Some(elsewhere.path()), Some(&live)),
            Launch::Refused,
            "HOME pointing elsewhere while the live folder is named"
        );
        assert_eq!(decide(None, Some(&live)), Launch::Refused);
        assert_eq!(decide(None, None), Launch::Refused);
        assert_eq!(decide(Some(elsewhere.path()), None), Launch::Refused);
        assert!(
            !verified.get(),
            "the signature is read only after the home agrees"
        );
        let alias = elsewhere.path().join("alias");
        std::os::unix::fs::symlink(account.path(), &alias).expect("alias");
        assert_eq!(decide(Some(&alias), None), Launch::Verified);
        assert_eq!(
            launch_for(
                &Info::default(),
                None,
                None,
                Homes {
                    account: Path::new(""),
                    environment: None
                },
                &|_| false
            ),
            Launch::Standard,
            "a standard build never looks at HOME"
        );
    }

    #[test]
    fn the_account_home_comes_from_the_user_database() {
        let home = account_home().expect("an account home");
        assert!(home.is_absolute() && home.is_dir(), "{home:?}");
    }

    #[test]
    fn a_missing_bundle_id_falls_back_to_the_process_name_as_webkit_does() {
        let process = || "ardia".to_owned();
        assert_eq!(
            webkit_bundle_name(Some("com.ardia.browser".into()), process),
            "com.ardia.browser"
        );
        assert_eq!(webkit_bundle_name(Some(String::new()), process), "ardia");
        assert_eq!(webkit_bundle_name(None, process), "ardia");
        assert!(!self::process_name().is_empty());
    }

    #[test]
    fn only_a_real_boolean_true_marks_a_personal_build() {
        let marker = |value: &str| {
            let plist = format!(
                "<plist version=\"1.0\"><dict><key>ACPersonalBuild</key>{value}</dict></plist>"
            );
            Info::from_plist(plist.as_bytes()).expect("plist")
        };
        assert!(marker("<true/>").marked());
        for other in [
            "<false/>",
            "<integer>1</integer>",
            "<real>1</real>",
            "<string>true</string>",
            "<string>1</string>",
        ] {
            let info = marker(other);
            assert!(info.is_personal() && !info.marked(), "{other}");
        }
    }

    #[test]
    fn a_plist_yields_the_keys_the_app_reads() {
        let info = Info::from_plist(
            b"<plist version=\"1.0\"><dict><key>ACPersonalBuild</key><true/><key>CFBundleVersion</key><string>1007</string><key>Ignored</key><string>x</string></dict></plist>",
        )
        .expect("plist");
        assert!(info.is_personal() && info.marked());
        assert_eq!(info.text("CFBundleVersion"), Some("1007"));
        assert_eq!(info.text("Ignored"), None);
        assert_eq!(Info::from_plist(b"<plist><array/></plist>"), None);
        assert_eq!(Info::from_plist(b"not a plist {"), None);
    }

    #[test]
    fn a_data_folder_that_reaches_live_data_is_refused_before_the_signature_is_read() {
        let home = home();
        let live = home
            .path()
            .join("Library/Application Support/com.ardia.browser");
        std::fs::create_dir_all(&live).expect("live");
        let verified = std::cell::Cell::new(false);
        let decision = launch_for(
            &personal(),
            Some(BUNDLE_ID),
            Some(&live.join("nested")),
            Homes::agreeing(home.path()),
            &|_| {
                verified.set(true);
                true
            },
        );
        assert_eq!(decision, Launch::Refused);
        assert!(!verified.get());
    }
}
