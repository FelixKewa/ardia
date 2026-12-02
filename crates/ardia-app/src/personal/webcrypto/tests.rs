use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::key_file::{self, SEALED_LENGTH, SetAside, Stored};
use super::*;
use crate::personal::keychain::{ClosedKeychain, KEY_FILE};

const SECRET: &[u8] = b"synthetic safe storage secret";
const LOST: &[u8] = b"a lost secret";
const ORIGINAL: [u8; 16] = [
    1, 8, 15, 22, 29, 36, 43, 50, 57, 64, 71, 78, 85, 92, 99, 106,
];
const FRESH: [u8; 16] = [0x5a; 16];
const DENIED: i32 = -25293;
const CANCELLED: i32 = -128;
const MOCK_FILE: &[u8] = include_bytes!("fixtures/sealed-by-swift-mock");
const BASE64_FILE: &[u8] = include_bytes!("fixtures/sealed-by-swift-base64");

fn found(bytes: &[u8]) -> KeychainRead {
    KeychainRead::Found(Zeroizing::new(bytes.to_vec()))
}

fn old_item(key: &[u8]) -> KeychainRead {
    found(STANDARD.encode(key).as_bytes())
}

type Meanwhile = Box<dyn Fn() + Send + Sync>;

struct Script {
    secrets: Mutex<Vec<KeychainRead>>,
    item: KeychainRead,
    before_item: Mutex<Option<Meanwhile>>,
    secret_reads: AtomicUsize,
    item_reads: AtomicUsize,
    notes: Mutex<Vec<String>>,
}

impl Script {
    fn new(secret: KeychainRead, item: KeychainRead) -> Arc<Self> {
        Arc::new(Self {
            secrets: Mutex::new(vec![secret]),
            item,
            before_item: Mutex::default(),
            secret_reads: AtomicUsize::new(0),
            item_reads: AtomicUsize::new(0),
            notes: Mutex::default(),
        })
    }

    fn then(&self, secrets: &[KeychainRead]) {
        *self.secrets.lock() = secrets.to_vec();
    }

    fn secret_reads(&self) -> usize {
        self.secret_reads.load(Ordering::SeqCst)
    }

    fn item_reads(&self) -> usize {
        self.item_reads.load(Ordering::SeqCst)
    }
}

struct Scripted(Arc<Script>);

impl AppKeychain for Scripted {
    fn kind(&self) -> &'static str {
        "scripted"
    }

    fn safe_storage_secret(&self) -> KeychainRead {
        self.0.secret_reads.fetch_add(1, Ordering::SeqCst);
        let mut secrets = self.0.secrets.lock();
        if secrets.len() > 1 {
            secrets.remove(0)
        } else {
            secrets[0].clone()
        }
    }

    fn webcrypto_item(&self) -> KeychainRead {
        if let Some(meanwhile) = self.0.before_item.lock().as_ref() {
            meanwhile();
        }
        self.0.item_reads.fetch_add(1, Ordering::SeqCst);
        self.0.item.clone()
    }

    fn note(&self, line: &str) {
        self.0.notes.lock().push(line.to_owned());
    }
}

#[derive(Clone, Default)]
struct Seen {
    sources: Arc<Mutex<Vec<Source>>>,
    reads: Arc<AtomicUsize>,
}

impl Observer for Seen {
    fn safe_storage_read(&self) {
        self.reads.fetch_add(1, Ordering::SeqCst);
    }

    fn resolved(&self, source: Source) {
        self.sources.lock().push(source);
    }
}

fn fresh_random() -> Random {
    Box::new(|| Some(Zeroizing::new(FRESH.to_vec())))
}

fn launch_with(keychain: &Arc<Script>, folder: &Path, seen: &Seen, random: Random) -> MasterKey {
    let master = MasterKey::new(
        Box::new(Scripted(keychain.clone())),
        folder.join(KEY_FILE),
        random,
        Box::new(seen.clone()),
    );
    master.prepare();
    master
}

fn launch(keychain: &Arc<Script>, folder: &Path, seen: &Seen) -> MasterKey {
    launch_with(keychain, folder, seen, fresh_random())
}

fn answer(master: &MasterKey) -> Vec<u8> {
    let (send, receive) = std::sync::mpsc::channel();
    if master.answer(Box::new(move |key| {
        let _ = send.send(key.to_vec());
    })) {
        master.resolve_waiting();
    }
    receive.try_recv().expect("answered")
}

fn once(secret: KeychainRead, item: KeychainRead, folder: &Path) -> Vec<u8> {
    answer(&launch(
        &Script::new(secret, item),
        folder,
        &Seen::default(),
    ))
}

fn folder() -> tempfile::TempDir {
    tempfile::tempdir().expect("folder")
}

fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .expect("list")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .into_string()
                .expect("name")
        })
        .collect();
    names.sort();
    names
}

fn contents(folder: &Path) -> Option<Vec<u8>> {
    std::fs::read(folder.join(KEY_FILE)).ok()
}

fn sealed(key: &[u8], secret: &[u8]) -> Vec<u8> {
    key_file::seal(key, secret).expect("sealed")
}

fn seed(folder: &Path, bytes: &[u8]) {
    assert!(key_file::create(bytes, &folder.join(KEY_FILE)));
}

fn mode(path: &Path) -> u32 {
    std::fs::symlink_metadata(path)
        .expect("metadata")
        .permissions()
        .mode()
        & 0o7777
}

fn set_aside_copy(folder: &Path) -> Vec<u8> {
    let kept: Vec<String> = names(folder)
        .into_iter()
        .filter(|name| name.starts_with("WebCrypto Master Key.unreadable-"))
        .collect();
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert!(
        kept[0]
            .rsplit('-')
            .next()
            .expect("stamp")
            .parse::<u128>()
            .is_ok()
    );
    std::fs::read(folder.join(&kept[0])).expect("kept")
}

#[test]
fn webkit_asks_apps_for_keys_from_macos_15() {
    assert!(!asks_on(Some("14.6.1")));
    assert!(asks_on(Some("15.0")));
    assert!(asks_on(Some("27.2.0")));
    assert!(asks_on(None));
}

#[test]
fn files_sealed_by_the_swift_app_open_here() {
    let key: Vec<u8> = (0..16).collect();
    assert_eq!(
        key_file::open(MOCK_FILE, b"mock_password").as_deref(),
        Some(&key)
    );
    let key = [
        0xf0, 0xe1, 0xd2, 0xc3, 0xb4, 0xa5, 0x96, 0x87, 0x78, 0x69, 0x5a, 0x4b, 0x3c, 0x2d, 0x1e,
        0x0f,
    ];
    assert_eq!(
        key_file::open(BASE64_FILE, b"c3ludGhldGljLXNlY3JldA==")
            .as_deref()
            .map(Vec::as_slice),
        Some(&key[..])
    );
    assert!(key_file::open(MOCK_FILE, b"c3ludGhldGljLXNlY3JldA==").is_none());
    let folder = folder();
    seed(folder.path(), BASE64_FILE);
    let keychain = Script::new(found(b"c3ludGhldGljLXNlY3JldA=="), KeychainRead::Missing);
    let seen = Seen::default();
    assert_eq!(answer(&launch(&keychain, folder.path(), &seen)), key);
    assert_eq!(contents(folder.path()).as_deref(), Some(BASE64_FILE));
    assert_eq!(*seen.sources.lock(), [Source::File]);
    assert_eq!(keychain.item_reads(), 0);
}

#[test]
fn the_key_file_opens_only_with_its_secret_and_refuses_any_altered_byte() {
    let contents = sealed(&ORIGINAL, SECRET);
    assert_eq!(contents.len(), SEALED_LENGTH);
    assert_eq!(SEALED_LENGTH, 53);
    assert_eq!(&contents[..9], b"ArdiaWCK\x01");
    assert!(!contents.windows(16).any(|window| window == ORIGINAL));
    assert_eq!(
        key_file::open(&contents, SECRET)
            .as_deref()
            .map(Vec::as_slice),
        Some(&ORIGINAL[..])
    );
    assert_ne!(sealed(&ORIGINAL, SECRET), contents);
    assert!(key_file::open(&contents, b"another secret").is_none());
    assert!(key_file::open(&contents, b"").is_none());
    for index in 0..contents.len() {
        let mut altered = contents.clone();
        altered[index] ^= 1;
        assert!(key_file::open(&altered, SECRET).is_none(), "{index}");
    }
    for length in [0, 1, 8, 9, 21, 52] {
        assert!(key_file::open(&contents[..length], SECRET).is_none());
    }
    assert!(key_file::open(&[contents.as_slice(), &[0]].concat(), SECRET).is_none());
    assert!(key_file::seal(&[1; 32], SECRET).is_none());
    assert!(key_file::seal(&[], SECRET).is_none());
    assert!(key_file::seal(&ORIGINAL, b"").is_none());
}

#[test]
fn setting_a_file_aside_keeps_one_that_does_not_open_and_puts_back_one_that_does() {
    let folder = folder();
    let file = folder.path().join(KEY_FILE);
    let good = sealed(&ORIGINAL, SECRET);
    std::fs::write(&file, &good).expect("write");
    assert_eq!(
        key_file::set_aside(&file, SECRET),
        SetAside::Opened(Zeroizing::new(ORIGINAL.to_vec()))
    );
    assert_eq!(contents(folder.path()), Some(good.clone()));
    assert_eq!(names(folder.path()), [KEY_FILE]);
    assert_eq!(key_file::set_aside(&file, LOST), SetAside::Moved);
    assert_eq!(contents(folder.path()), None);
    assert_eq!(set_aside_copy(folder.path()), good);
    assert_eq!(names(folder.path()).len(), 1);
    assert_eq!(key_file::set_aside(&file, SECRET), SetAside::Failed);
}

#[test]
fn a_new_key_file_is_private_and_complete_and_never_replaces_another() {
    let folder = folder();
    let file = folder.path().join(KEY_FILE);
    assert!(key_file::create(b"first", &file));
    assert_eq!(mode(&file), 0o600);
    assert!(!key_file::create(b"second", &file));
    assert_eq!(contents(folder.path()).as_deref(), Some(&b"first"[..]));
    assert_eq!(names(folder.path()), [KEY_FILE]);
    assert!(!key_file::create(b"x", &folder.path().join("absent/key")));
}

#[test]
fn an_existing_profile_migrates_its_own_key_once_and_never_reads_the_old_item_again() {
    let folder = folder();
    let seen = Seen::default();
    let first = Script::new(found(SECRET), old_item(&ORIGINAL));
    let migrating = launch(&first, folder.path(), &seen);
    assert_eq!((first.secret_reads(), first.item_reads()), (1, 1));
    assert_eq!(answer(&migrating), ORIGINAL);
    assert_eq!(answer(&migrating), ORIGINAL);
    assert_eq!((first.secret_reads(), first.item_reads()), (1, 1));
    assert_eq!(*first.notes.lock(), ["resolved migrated"]);
    assert_eq!(mode(&folder.path().join(KEY_FILE)), 0o600);
    assert_eq!(names(folder.path()), [KEY_FILE]);
    let written = contents(folder.path()).expect("written");
    for _ in 0..2 {
        let later = Script::new(found(SECRET), KeychainRead::Failed(DENIED));
        assert_eq!(answer(&launch(&later, folder.path(), &seen)), ORIGINAL);
        assert_eq!((later.secret_reads(), later.item_reads()), (1, 0));
    }
    assert_eq!(contents(folder.path()), Some(written));
    assert_eq!(
        *seen.sources.lock(),
        [Source::Migrated, Source::File, Source::File]
    );
    assert_eq!(seen.reads.load(Ordering::SeqCst), 3);
}

#[test]
fn a_fresh_profile_makes_its_own_key_once() {
    let folder = folder();
    let seen = Seen::default();
    let first = Script::new(found(SECRET), KeychainRead::Missing);
    assert_eq!(answer(&launch(&first, folder.path(), &seen)), FRESH);
    let later = Script::new(found(SECRET), KeychainRead::Missing);
    let other: Random = Box::new(|| Some(Zeroizing::new(vec![1; 16])));
    assert_eq!(
        answer(&launch_with(&later, folder.path(), &seen, other)),
        FRESH
    );
    assert_eq!((first.item_reads(), later.item_reads()), (1, 0));
    assert_eq!(mode(&folder.path().join(KEY_FILE)), 0o600);
    assert_eq!(*seen.sources.lock(), [Source::Generated, Source::File]);
}

#[test]
fn system_randomness_gives_distinct_sixteen_byte_keys() {
    let first = system_random().expect("random");
    let second = system_random().expect("random");
    assert_eq!(first.len(), KEY_LENGTH);
    assert_ne!(first, second);
}

#[test]
fn a_secret_the_engine_creates_after_launch_is_read_once_at_the_first_request() {
    for (item, expected) in [
        (old_item(&ORIGINAL), ORIGINAL),
        (KeychainRead::Missing, FRESH),
    ] {
        let folder = folder();
        let keychain = Script::new(KeychainRead::Missing, item);
        keychain.then(&[KeychainRead::Missing, found(SECRET)]);
        let master = launch(&keychain, folder.path(), &Seen::default());
        assert_eq!((keychain.secret_reads(), keychain.item_reads()), (1, 0));
        assert!(names(folder.path()).is_empty());
        assert_eq!(answer(&master), expected);
        assert_eq!(answer(&master), expected);
        assert_eq!((keychain.secret_reads(), keychain.item_reads()), (2, 1));
        let written = contents(folder.path()).expect("written");
        assert_eq!(
            key_file::open(&written, SECRET)
                .as_deref()
                .map(Vec::as_slice),
            Some(&expected[..])
        );
    }
}

#[test]
fn while_the_secret_is_only_missing_nothing_is_cached_or_created() {
    let folder = folder();
    let seen = Seen::default();
    let keychain = Script::new(KeychainRead::Missing, KeychainRead::Missing);
    let master = launch(&keychain, folder.path(), &seen);
    assert!(answer(&master).is_empty());
    assert!(answer(&master).is_empty());
    assert_eq!(keychain.secret_reads(), 3);
    assert!(names(folder.path()).is_empty());
    keychain.then(&[found(SECRET)]);
    assert_eq!(answer(&master), FRESH);
    assert_eq!(answer(&master), FRESH);
    assert_eq!(keychain.secret_reads(), 4);
    assert_eq!(
        *seen.sources.lock(),
        [Source::Unavailable, Source::Unavailable, Source::Generated]
    );
}

#[test]
fn requests_that_arrive_while_one_resolves_share_its_answer() {
    let folder = folder();
    let keychain = Script::new(KeychainRead::Missing, old_item(&ORIGINAL));
    let master = launch(&keychain, folder.path(), &Seen::default());
    keychain.then(&[found(SECRET)]);
    let (send, receive) = std::sync::mpsc::channel();
    let reply = || {
        let send = send.clone();
        Box::new(move |key: Key| {
            let _ = send.send(key.to_vec());
        }) as Reply
    };
    assert!(master.answer(reply()));
    assert!(!master.answer(reply()));
    assert!(!master.answer(reply()));
    assert!(receive.try_recv().is_err());
    master.resolve_waiting();
    assert_eq!(receive.try_iter().collect::<Vec<_>>(), vec![ORIGINAL; 3]);
    assert!(!master.answer(reply()));
    assert_eq!(receive.try_recv().expect("cached"), ORIGINAL);
    assert_eq!(keychain.item_reads(), 1);
}

#[test]
fn a_refused_secret_is_asked_for_once_more_and_then_never_again() {
    let folder = folder();
    let seen = Seen::default();
    let keychain = Script::new(KeychainRead::Failed(CANCELLED), KeychainRead::Missing);
    let master = launch(&keychain, folder.path(), &seen);
    assert_eq!(keychain.item_reads(), 0);
    assert!(answer(&master).is_empty());
    assert!(answer(&master).is_empty());
    assert_eq!((keychain.secret_reads(), keychain.item_reads()), (2, 1));
    assert!(names(folder.path()).is_empty());
    assert_eq!(*seen.sources.lock(), [Source::Unavailable]);
}

#[test]
fn a_secret_allowed_after_launch_opens_the_key_file_without_the_old_item() {
    let folder = folder();
    seed(folder.path(), &sealed(&ORIGINAL, SECRET));
    let seen = Seen::default();
    let keychain = Script::new(KeychainRead::Failed(DENIED), old_item(&FRESH));
    keychain.then(&[KeychainRead::Failed(DENIED), found(SECRET)]);
    assert_eq!(answer(&launch(&keychain, folder.path(), &seen)), ORIGINAL);
    assert_eq!((keychain.secret_reads(), keychain.item_reads()), (2, 0));
    assert_eq!(*seen.sources.lock(), [Source::File]);
}

#[test]
fn a_secret_refused_twice_without_a_key_file_serves_the_old_item_and_writes_nothing() {
    let folder = folder();
    let seen = Seen::default();
    let keychain = Script::new(KeychainRead::Failed(CANCELLED), old_item(&ORIGINAL));
    let master = launch(&keychain, folder.path(), &seen);
    assert_eq!(keychain.item_reads(), 0);
    assert_eq!(answer(&master), ORIGINAL);
    assert_eq!(answer(&master), ORIGINAL);
    assert_eq!((keychain.secret_reads(), keychain.item_reads()), (2, 1));
    assert!(names(folder.path()).is_empty());
    assert_eq!(*seen.sources.lock(), [Source::Legacy]);
}

#[test]
fn with_a_key_file_and_no_secret_the_old_item_is_never_read() {
    for (read, afterwards) in [
        (KeychainRead::Missing, FRESH.to_vec()),
        (KeychainRead::Failed(DENIED), Vec::new()),
    ] {
        let folder = folder();
        let file = sealed(&FRESH, SECRET);
        seed(folder.path(), &file);
        let keychain = Script::new(read, old_item(&ORIGINAL));
        let master = launch(&keychain, folder.path(), &Seen::default());
        assert!(answer(&master).is_empty());
        assert_eq!(keychain.item_reads(), 0);
        assert_eq!(contents(folder.path()), Some(file));
        keychain.then(&[found(SECRET)]);
        assert_eq!(answer(&master), afterwards);
        assert_eq!(keychain.item_reads(), 0);
    }
}

#[test]
fn a_closed_keychain_reads_and_writes_nothing() {
    let folder = folder();
    let file = sealed(&ORIGINAL, SECRET);
    seed(folder.path(), &file);
    for name in [KEY_FILE, "absent"] {
        let seen = Seen::default();
        let master = MasterKey::new(
            Box::new(ClosedKeychain),
            folder.path().join(name),
            fresh_random(),
            Box::new(seen.clone()),
        );
        master.prepare();
        assert!(answer(&master).is_empty());
        assert_eq!(seen.reads.load(Ordering::SeqCst), 0);
    }
    assert_eq!(contents(folder.path()), Some(file));
    assert_eq!(names(folder.path()), [KEY_FILE]);
}

#[test]
fn a_key_file_from_another_version_is_left_alone() {
    let folder = folder();
    let mut newer = sealed(&FRESH, SECRET);
    newer[8] = 2;
    newer.extend([7; 40]);
    seed(folder.path(), &newer);
    assert_eq!(
        key_file::read(&folder.path().join(KEY_FILE)),
        Stored::Unreadable
    );
    assert_eq!(
        once(found(SECRET), old_item(&ORIGINAL), folder.path()),
        ORIGINAL
    );
    assert!(once(found(SECRET), KeychainRead::Missing, folder.path()).is_empty());
    assert_eq!(contents(folder.path()), Some(newer));
    assert_eq!(names(folder.path()), [KEY_FILE]);
}

#[test]
fn a_good_file_written_by_another_instance_meanwhile_is_used_and_kept() {
    for path in ["migration", "repair", "regeneration"] {
        let folder = folder();
        if path != "migration" {
            seed(folder.path(), &sealed(&FRESH, LOST));
        }
        let other = [3; 16];
        let winner = sealed(&other, SECRET);
        let item = if path == "regeneration" {
            KeychainRead::Missing
        } else {
            old_item(&ORIGINAL)
        };
        let keychain = Script::new(found(SECRET), item);
        let (file, written) = (folder.path().join(KEY_FILE), winner.clone());
        *keychain.before_item.lock() = Some(Box::new(move || {
            let _ = std::fs::remove_file(&file);
            assert!(key_file::create(&written, &file));
        }));
        let seen = Seen::default();
        assert_eq!(
            answer(&launch(&keychain, folder.path(), &seen)),
            other,
            "{path}"
        );
        assert_eq!(contents(folder.path()), Some(winner));
        assert_eq!(names(folder.path()), [KEY_FILE]);
        assert_eq!(*seen.sources.lock(), [Source::File]);
    }
}

#[test]
fn a_key_written_by_another_instance_during_creation_wins() {
    let folder = folder();
    let other = [9; 16];
    let winner = sealed(&other, SECRET);
    let (file, written) = (folder.path().join(KEY_FILE), winner.clone());
    let random: Random = Box::new(move || {
        assert!(key_file::create(&written, &file));
        Some(Zeroizing::new(FRESH.to_vec()))
    });
    let seen = Seen::default();
    let keychain = Script::new(found(SECRET), KeychainRead::Missing);
    assert_eq!(
        answer(&launch_with(&keychain, folder.path(), &seen, random)),
        other
    );
    assert_eq!(contents(folder.path()), Some(winner));
    assert_eq!(*seen.sources.lock(), [Source::File]);
}

#[test]
fn an_old_item_that_cannot_be_used_is_never_replaced() {
    for item in [
        KeychainRead::Failed(DENIED),
        KeychainRead::Failed(-36),
        found(b"not base64!"),
        old_item(&[1; 32]),
        old_item(&[1; 15]),
    ] {
        let empty = folder();
        let keychain = Script::new(found(SECRET), item.clone());
        let master = launch(&keychain, empty.path(), &Seen::default());
        assert!(answer(&master).is_empty());
        assert!(answer(&master).is_empty());
        assert_eq!(keychain.item_reads(), 1);
        assert!(names(empty.path()).is_empty());
        let kept = folder();
        let lost = sealed(&ORIGINAL, LOST);
        seed(kept.path(), &lost);
        assert!(once(found(SECRET), item, kept.path()).is_empty());
        assert_eq!(contents(kept.path()), Some(lost));
        assert_eq!(names(kept.path()), [KEY_FILE]);
    }
}

#[test]
fn a_file_that_does_not_open_is_kept_aside_and_rebuilt_from_the_old_item() {
    let folder = folder();
    let damaged = sealed(&FRESH, LOST);
    seed(folder.path(), &damaged);
    let seen = Seen::default();
    let keychain = Script::new(found(SECRET), old_item(&ORIGINAL));
    assert_eq!(answer(&launch(&keychain, folder.path(), &seen)), ORIGINAL);
    assert_eq!(set_aside_copy(folder.path()), damaged);
    assert_eq!(names(folder.path()).len(), 2);
    let rebuilt = contents(folder.path()).expect("rebuilt");
    assert_eq!(
        key_file::open(&rebuilt, SECRET)
            .as_deref()
            .map(Vec::as_slice),
        Some(&ORIGINAL[..])
    );
    assert_eq!(*seen.sources.lock(), [Source::Rewrapped]);
}

#[test]
fn a_file_sealed_under_a_lost_secret_is_replaced_when_there_is_no_old_item() {
    let folder = folder();
    let lost = sealed(&ORIGINAL, LOST);
    seed(folder.path(), &lost);
    let seen = Seen::default();
    let first = Script::new(found(SECRET), KeychainRead::Missing);
    assert_eq!(answer(&launch(&first, folder.path(), &seen)), FRESH);
    assert_eq!(set_aside_copy(folder.path()), lost);
    assert_eq!(names(folder.path()).len(), 2);
    assert_eq!(mode(&folder.path().join(KEY_FILE)), 0o600);
    let later = Script::new(found(SECRET), KeychainRead::Missing);
    assert_eq!(answer(&launch(&later, folder.path(), &seen)), FRESH);
    assert_eq!((first.item_reads(), later.item_reads()), (1, 0));
    assert_eq!(*seen.sources.lock(), [Source::Regenerated, Source::File]);
}

#[test]
fn an_incomplete_or_foreign_file_is_never_replaced() {
    let whole = sealed(&ORIGINAL, LOST);
    for contents_before in [
        Vec::new(),
        whole[..52].to_vec(),
        [whole.as_slice(), &[0]].concat(),
        vec![0x41; 53],
        [b"ArdiaWCX".as_slice(), &whole[8..]].concat(),
    ] {
        let folder = folder();
        std::fs::write(folder.path().join(KEY_FILE), &contents_before).expect("write");
        assert!(!key_file::is_sealed(&contents_before));
        assert!(once(found(SECRET), KeychainRead::Missing, folder.path()).is_empty());
        assert_eq!(contents(folder.path()), Some(contents_before));
        assert_eq!(names(folder.path()), [KEY_FILE]);
    }
}

#[test]
fn a_file_that_does_not_open_stays_while_the_secret_cannot_be_read() {
    for read in [KeychainRead::Missing, KeychainRead::Failed(DENIED)] {
        let folder = folder();
        let lost = sealed(&ORIGINAL, LOST);
        seed(folder.path(), &lost);
        let keychain = Script::new(read, KeychainRead::Missing);
        assert!(answer(&launch(&keychain, folder.path(), &Seen::default())).is_empty());
        assert_eq!(keychain.item_reads(), 0);
        assert_eq!(contents(folder.path()), Some(lost));
        assert_eq!(names(folder.path()), [KEY_FILE]);
    }
}

#[test]
fn a_file_stays_when_its_replacement_cannot_be_made_or_it_cannot_be_moved() {
    for failure in ["random", "folder"] {
        let folder = folder();
        let lost = sealed(&ORIGINAL, LOST);
        seed(folder.path(), &lost);
        let random: Random = if failure == "random" {
            Box::new(|| None)
        } else {
            std::fs::set_permissions(folder.path(), std::fs::Permissions::from_mode(0o500))
                .expect("locked");
            fresh_random()
        };
        let seen = Seen::default();
        let keychain = Script::new(found(SECRET), KeychainRead::Missing);
        let key = answer(&launch_with(&keychain, folder.path(), &seen, random));
        std::fs::set_permissions(folder.path(), std::fs::Permissions::from_mode(0o700))
            .expect("unlocked");
        assert!(key.is_empty(), "{failure}");
        assert_eq!(*seen.sources.lock(), [Source::Unavailable]);
        assert_eq!(contents(folder.path()), Some(lost));
        assert_eq!(names(folder.path()), [KEY_FILE]);
    }
}

#[test]
fn something_unreadable_at_the_key_path_is_left_alone() {
    for kind in ["directory", "link", "pipe", "locked"] {
        let folder = folder();
        let file = folder.path().join(KEY_FILE);
        let target = folder.path().join("target");
        let elsewhere = sealed(&FRESH, SECRET);
        std::fs::write(&target, &elsewhere).expect("target");
        match kind {
            "directory" => std::fs::create_dir(&file).expect("directory"),
            "link" => symlink(&target, &file).expect("link"),
            "pipe" => {
                let path = std::ffi::CString::new(file.to_str().expect("path")).expect("path");
                assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
            }
            _ => {
                std::fs::write(&file, &elsewhere).expect("write");
                std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000))
                    .expect("locked");
            }
        }
        let before = names(folder.path());
        assert_eq!(key_file::read(&file), Stored::Unreadable, "{kind}");
        assert_eq!(
            once(found(SECRET), old_item(&ORIGINAL), folder.path()),
            ORIGINAL
        );
        assert!(once(found(SECRET), KeychainRead::Missing, folder.path()).is_empty());
        assert_eq!(names(folder.path()), before);
        assert_eq!(std::fs::read(&target).expect("target"), elsewhere);
    }
}

#[test]
fn a_first_key_makes_a_private_engine_folder() {
    let data = folder();
    let engine = data.path().join("Chromium");
    let keychain = Script::new(found(SECRET), KeychainRead::Missing);
    assert_eq!(answer(&launch(&keychain, &engine, &Seen::default())), FRESH);
    assert_eq!(mode(&engine), 0o700);
    assert_eq!(names(&engine), [KEY_FILE]);
}

#[test]
fn a_launch_without_a_secret_leaves_no_folder_behind() {
    let data = folder();
    let engine = data.path().join("Chromium");
    let keychain = Script::new(KeychainRead::Missing, KeychainRead::Missing);
    assert!(answer(&launch(&keychain, &engine, &Seen::default())).is_empty());
    assert!(!engine.exists());
}

#[test]
fn a_key_never_reaches_a_debug_line() {
    let key = Zeroizing::new(vec![0x7e; KEY_LENGTH]);
    let shown = format!(
        "{:?} {:?} {:?}",
        Resolution::new(key.clone(), Source::File),
        SetAside::Opened(key),
        found(b"synthetic-secret"),
    );
    assert!(
        !shown.contains("126") && !shown.contains("synthetic"),
        "{shown}"
    );
    assert!(shown.contains("16 bytes withheld"), "{shown}");
}

#[test]
fn the_safe_storage_secret_is_dropped_once_an_answer_is_settled() {
    let folder = folder();
    let keychain = Script::new(found(SECRET), old_item(&ORIGINAL));
    let master = launch(&keychain, folder.path(), &Seen::default());
    assert!(matches!(*master.safe_storage.lock(), SafeStorage::Absent));
    assert_eq!(answer(&master), ORIGINAL);
    assert_eq!(keychain.secret_reads(), 1);

    let waiting = Script::new(KeychainRead::Missing, KeychainRead::Missing);
    let master = launch(&waiting, folder.path(), &Seen::default());
    waiting.then(&[found(SECRET)]);
    assert_eq!(answer(&master), ORIGINAL);
    assert!(matches!(*master.safe_storage.lock(), SafeStorage::Absent));
}
