use std::os::unix::fs::{PermissionsExt, symlink};

use serde_json::json;

use super::*;
use crate::personal::MARKER_KEY;

const PIN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const FEED: &str = "https://updates.example/personal/appcast.xml";
const KEY: &str = "synthetic-public-key";

fn own() -> Info {
    Info::from([
        (MARKER_KEY, json!(true)),
        (PIN_KEY, json!(PIN)),
        ("SUFeedURL", json!(FEED)),
        ("SUPublicEDKey", json!(KEY)),
    ])
}

fn staged_info(changed: &[(&str, serde_json::Value)]) -> Info {
    let mut entries = std::collections::BTreeMap::from([
        (MARKER_KEY.to_owned(), json!(true)),
        (PIN_KEY.to_owned(), json!(PIN)),
        ("SUFeedURL".to_owned(), json!(FEED)),
        ("SUPublicEDKey".to_owned(), json!(KEY)),
        ("CFBundleIdentifier".to_owned(), json!(BUNDLE_ID)),
        ("CFBundleVersion".to_owned(), json!("1008")),
    ]);
    for (key, value) in changed {
        if value.is_null() {
            entries.remove(*key);
        } else {
            entries.insert((*key).to_owned(), value.clone());
        }
    }
    Info(entries)
}

#[test]
fn a_personal_build_keeps_its_own_channel_choice() {
    assert_eq!(
        channel_defaults_key(&Info::default(), "ACUpdateChannel"),
        "ACUpdateChannel"
    );
    assert_eq!(
        channel_defaults_key(&own(), "ACUpdateChannel"),
        "ACPersonalUpdateChannel"
    );
}

#[test]
fn a_personal_build_takes_a_feed_override_only_with_isolated_data() {
    let asked = || Some("http://127.0.0.1:1/appcast.xml".to_owned());
    let standard = Info::default();
    assert_eq!(feed_override(&standard, Launch::Standard, asked()), asked());
    assert_eq!(
        feed_override(&standard, Launch::Standard, Some(String::new())),
        None
    );
    assert_eq!(feed_override(&own(), Launch::Isolated, asked()), asked());
    for launch in [
        Launch::Verified,
        Launch::Refused,
        Launch::MigrationPending,
        Launch::Standard,
    ] {
        assert_eq!(feed_override(&own(), launch, asked()), None, "{launch:?}");
        assert_eq!(
            delegate_feed(&own(), launch, asked()).as_deref(),
            Some(FEED)
        );
    }
    assert_eq!(delegate_feed(&standard, Launch::Standard, None), None);
    assert_eq!(delegate_feed(&own(), Launch::Isolated, asked()), asked());
}

#[test]
fn only_a_plain_https_feed_is_pinned() {
    assert_eq!(pinned_feed(&own()), Some(FEED));
    for feed in [
        "",
        "not a url",
        "http://updates.example/appcast.xml",
        "https://",
        "https://user@updates.example/appcast.xml",
        "https://user:secret@updates.example/appcast.xml",
        "file:///tmp/appcast.xml",
    ] {
        let info = Info::from([(MARKER_KEY, json!(true)), ("SUFeedURL", json!(feed))]);
        assert_eq!(pinned_feed(&info), None, "{feed}");
        assert_eq!(
            delegate_feed(&info, Launch::Verified, None).as_deref(),
            Some("")
        );
    }
}

#[test]
fn a_staged_copy_must_match_this_personal_build_in_every_pin() {
    assert!(accepts_staged(&own(), &staged_info(&[]), &|| true));
    assert!(!accepts_staged(&own(), &staged_info(&[]), &|| false));
    for changed in [
        (MARKER_KEY, json!(false)),
        (MARKER_KEY, serde_json::Value::Null),
        ("CFBundleIdentifier", json!("com.example.other")),
        (PIN_KEY, json!("f".repeat(64))),
        ("SUPublicEDKey", json!("another-key")),
        ("SUFeedURL", json!("https://elsewhere.example/appcast.xml")),
        ("SUFeedURL", serde_json::Value::Null),
    ] {
        assert!(
            !accepts_staged(
                &own(),
                &staged_info(std::slice::from_ref(&changed)),
                &|| true
            ),
            "{changed:?}"
        );
    }
    let unpinned = Info::from([(MARKER_KEY, json!(true))]);
    assert!(!accepts_staged(&unpinned, &staged_info(&[]), &|| true));
    assert!(accepts_staged(&Info::default(), &Info::default(), &|| {
        false
    }));
}

#[test]
fn the_signature_is_checked_only_after_the_cheap_checks_pass() {
    let checked = std::cell::Cell::new(0);
    let signature = || {
        checked.set(checked.get() + 1);
        true
    };
    for changed in [
        (MARKER_KEY, json!(false)),
        ("CFBundleIdentifier", json!("com.example.other")),
        (PIN_KEY, json!("f".repeat(64))),
        ("SUPublicEDKey", json!("another-key")),
        ("SUFeedURL", serde_json::Value::Null),
    ] {
        assert!(!accepts_staged(
            &own(),
            &staged_info(std::slice::from_ref(&changed)),
            &signature
        ));
    }
    assert_eq!(checked.get(), 0);
    assert!(accepts_staged(&own(), &staged_info(&[]), &signature));
    assert_eq!(checked.get(), 1);
}

struct Caches {
    folder: tempfile::TempDir,
}

impl Caches {
    fn new() -> Self {
        Self {
            folder: tempfile::tempdir().expect("caches"),
        }
    }

    fn installation(&self) -> PathBuf {
        self.folder
            .path()
            .join(BUNDLE_ID)
            .join("org.sparkle-project.Sparkle/Installation")
    }

    fn app(&self, below: &str, keys: &[(&str, &str)]) -> PathBuf {
        let app = self.installation().join(below);
        std::fs::create_dir_all(app.join("Contents")).expect("app");
        let entries: String = keys
            .iter()
            .map(|(key, value)| match *value {
                "true" => format!("<key>{key}</key><true/>"),
                value => format!("<key>{key}</key><string>{value}</string>"),
            })
            .collect();
        std::fs::write(
            app.join("Contents/Info.plist"),
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>{entries}</dict></plist>"
            ),
        )
        .expect("plist");
        app
    }

    fn good(&self, below: &str) -> PathBuf {
        self.app(below, &GOOD)
    }

    fn accepted(&self) -> bool {
        staged_copies_accepted(
            &own(),
            Some(self.folder.path()),
            Some(BUNDLE_ID),
            &|bundle| !bundle.to_string_lossy().contains("unsigned"),
        )
    }

    fn found(&self) -> Result<usize, Unreadable> {
        survey(self.folder.path(), BUNDLE_ID).map(|found| found.len())
    }
}

const GOOD: [(&str, &str); 6] = [
    (MARKER_KEY, "true"),
    (PIN_KEY, PIN),
    ("SUFeedURL", FEED),
    ("SUPublicEDKey", KEY),
    ("CFBundleIdentifier", BUNDLE_ID),
    ("CFBundleVersion", "1008"),
];

#[test]
fn no_staged_copy_or_a_matching_one_lets_updates_run() {
    let caches = Caches::new();
    assert_eq!(caches.found().ok(), Some(0));
    assert!(caches.accepted());
    caches.good("Ab12/Cd34/Ardia.app");
    assert_eq!(caches.found().ok(), Some(1));
    assert!(caches.accepted());
}

#[test]
fn an_unsigned_or_foreign_staged_copy_pauses_updates() {
    let unsigned = Caches::new();
    unsigned.good("a/unsigned/Ardia.app");
    assert!(!unsigned.accepted());
    let official = Caches::new();
    official.good("a/b/Ardia.app");
    official.app(
        "c/d/Ardia.app",
        &[
            ("CFBundleIdentifier", BUNDLE_ID),
            ("CFBundleVersion", "9999"),
        ],
    );
    assert_eq!(official.found().ok(), Some(2));
    assert!(!official.accepted());
}

#[test]
fn nested_helpers_and_links_are_not_judged_but_a_foreign_app_or_a_deep_folder_is() {
    let caches = Caches::new();
    let app = caches.good("c/d/Ardia.app");
    std::fs::create_dir_all(app.join("Contents/Helpers/Broken.app")).expect("helper");
    let linked = caches.installation().join("e");
    std::fs::create_dir_all(&linked).expect("folder");
    symlink(&app, linked.join("Linked.app")).expect("link");
    assert_eq!(caches.found().ok(), Some(1));
    assert!(caches.accepted());

    caches.app(
        "a/b/Other.app",
        &[
            ("CFBundleIdentifier", "com.example.other"),
            ("CFBundleVersion", "1"),
        ],
    );
    assert_eq!(caches.found().ok(), Some(2));
    assert!(
        !caches.accepted(),
        "a copy of another app can't be judged ours"
    );
    std::fs::remove_dir_all(caches.installation().join("a")).expect("remove");
    assert!(caches.accepted());

    std::fs::create_dir_all(caches.installation().join("1/2/3/4/Deep.app")).expect("deep");
    assert!(caches.found().is_err());
    assert!(
        !caches.accepted(),
        "a folder too deep to be read is not accepted"
    );
}

#[test]
fn a_copy_that_is_not_signed_like_this_app_isnt_checked_when_a_cheaper_check_fails() {
    let caches = Caches::new();
    caches.good("a/unsigned/Ardia.app");
    caches.app(
        "b/c/Foreign.app",
        &[
            ("CFBundleIdentifier", "com.example.other"),
            ("CFBundleVersion", "1"),
        ],
    );
    let seen = std::cell::RefCell::new(Vec::new());
    let accepted = staged_copies_accepted(
        &own(),
        Some(caches.folder.path()),
        Some(BUNDLE_ID),
        &|bundle| {
            seen.borrow_mut().push(bundle.to_path_buf());
            true
        },
    );
    assert!(!accepted);
    assert!(
        seen.borrow()
            .iter()
            .all(|bundle| !bundle.ends_with("Foreign.app")),
        "{:?}",
        seen.borrow()
    );
}

#[test]
fn anything_that_cannot_be_judged_pauses_updates() {
    for case in [
        "no plist",
        "no version",
        "bad plist",
        "linked plist",
        "huge plist",
        "locked folder",
        "file in the way",
    ] {
        let caches = Caches::new();
        let app = caches.good("a/b/Ardia.app");
        let plist = app.join("Contents/Info.plist");
        let locked = caches.installation().join("a");
        match case {
            "no plist" => std::fs::remove_file(&plist).expect("remove"),
            "no version" => {
                caches.app("a/b/Ardia.app", &[("CFBundleIdentifier", BUNDLE_ID)]);
            }
            "bad plist" => std::fs::write(&plist, "<plist><dict><key>").expect("write"),
            "linked plist" => {
                let kept = app.join("Contents/Kept.plist");
                std::fs::rename(&plist, &kept).expect("move");
                symlink(&kept, &plist).expect("link");
            }
            "huge plist" => {
                std::fs::write(&plist, vec![b' '; LARGEST_PLIST as usize + 1]).expect("write")
            }
            "locked folder" => {
                std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000))
                    .expect("lock")
            }
            _ => {
                std::fs::remove_dir_all(caches.installation()).expect("remove");
                std::fs::write(caches.installation(), "x").expect("file");
            }
        }
        let accepted = caches.accepted();
        if case == "locked folder" {
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700))
                .expect("unlock");
        }
        assert!(!accepted, "{case}");
    }
}

#[test]
fn a_personal_build_that_cannot_look_pauses_updates() {
    assert!(!staged_copies_accepted(
        &own(),
        None,
        Some(BUNDLE_ID),
        &|_| true
    ));
    assert!(!staged_copies_accepted(
        &own(),
        Some(Path::new("/nowhere")),
        None,
        &|_| true
    ));
    assert!(staged_copies_accepted(
        &Info::default(),
        None,
        None,
        &|_| false
    ));
}

#[test]
fn about_links_need_the_release_tag_of_this_build() {
    let info = |build: &str, notes: &str| {
        Info::from([
            ("CFBundleVersion", json!(build)),
            ("ACReleaseNotesURL", json!(notes)),
        ])
    };
    let notes = "https://github.com/someone/ardia/releases/tag/personal-1007";
    assert_eq!(
        release_source(&info("1007", notes)),
        Some((
            "https://github.com/someone/ardia".to_owned(),
            "personal-1007".to_owned()
        ))
    );
    for (build, notes) in [
        ("1008", notes),
        ("", notes),
        (
            "1007a",
            "https://github.com/someone/ardia/releases/tag/personal-1007a",
        ),
        (
            "1007",
            "http://github.com/someone/ardia/releases/tag/personal-1007",
        ),
        (
            "1007",
            "https://example.com/someone/ardia/releases/tag/personal-1007",
        ),
        (
            "1007",
            "https://user@github.com/someone/ardia/releases/tag/personal-1007",
        ),
        (
            "1007",
            "https://github.com:8443/someone/ardia/releases/tag/personal-1007",
        ),
        (
            "1007",
            "https://github.com/someone/ardia/releases/tag/personal-1007?x=1",
        ),
        (
            "1007",
            "https://github.com/someone/ardia/releases/tag/personal-1007#x",
        ),
        (
            "1007",
            "https://github.com/someone/releases/tag/personal-1007",
        ),
        (
            "1007",
            "https://github.com/someone/ardia/releases/download/personal-1007",
        ),
    ] {
        assert_eq!(release_source(&info(build, notes)), None, "{notes}");
    }
}
