pub mod key_file;

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use parking_lot::Mutex;
use serde::Serialize;
use zeroize::Zeroizing;

use super::keychain::{AppKeychain, KeychainRead, Plan};
use key_file::{SetAside, Stored};

pub const KEY_LENGTH: usize = 16;

pub fn webkit_asks_for_keys() -> bool {
    static ASKS: OnceLock<bool> = OnceLock::new();
    *ASKS.get_or_init(|| asks_on(crate::telemetry::os_version().as_deref()))
}

fn asks_on(os_version: Option<&str>) -> bool {
    os_version
        .and_then(|version| version.split('.').next()?.parse::<u32>().ok())
        .is_none_or(|major| major >= 15)
}

pub type Key = Zeroizing<Vec<u8>>;
pub type Reply = Box<dyn FnOnce(Key) + Send>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    File,
    Migrated,
    Generated,
    Regenerated,
    Rewrapped,
    Legacy,
    Unavailable,
}

impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Source::File => "file",
            Source::Migrated => "migrated",
            Source::Generated => "generated",
            Source::Regenerated => "regenerated",
            Source::Rewrapped => "rewrapped",
            Source::Legacy => "legacy",
            Source::Unavailable => "unavailable",
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Resolution {
    pub key: Key,
    pub source: Source,
}

impl std::fmt::Debug for Resolution {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            out,
            "Resolution {{ key: <{} bytes withheld>, source: {:?} }}",
            self.key.len(),
            self.source
        )
    }
}

impl Resolution {
    fn new(key: Key, source: Source) -> Self {
        Self { key, source }
    }

    fn unavailable() -> Self {
        Self::new(Key::default(), Source::Unavailable)
    }
}

struct Attempt {
    outcome: Resolution,
    may_change: bool,
}

#[must_use]
struct Settled {
    key: Key,
    replies: Vec<Reply>,
    cached: bool,
}

impl Settled {
    fn reply(self) {
        for reply in self.replies {
            reply(self.key.clone());
        }
    }
}

impl Attempt {
    fn settled(outcome: Resolution) -> Self {
        Self {
            outcome,
            may_change: false,
        }
    }
}

enum SafeStorage {
    Unread,
    Held(Key),
    Absent,
    Refused,
}

enum OldKey {
    Usable(Key),
    Missing,
    Unusable,
}

#[derive(Default)]
struct Answers {
    resolution: Option<Resolution>,
    waiting: Vec<Reply>,
}

pub trait Observer: Send + Sync {
    fn safe_storage_read(&self);
    fn resolved(&self, source: Source);
}

pub type Random = Box<dyn Fn() -> Option<Key> + Send + Sync>;

pub struct MasterKey {
    file: PathBuf,
    keychain: Box<dyn AppKeychain>,
    random: Random,
    observer: Box<dyn Observer>,
    safe_storage: Mutex<SafeStorage>,
    answers: Mutex<Answers>,
}

pub fn system_random() -> Option<Key> {
    let mut bytes = Zeroizing::new(vec![0; KEY_LENGTH]);
    security_framework::random::SecRandom::default()
        .copy_bytes(&mut bytes)
        .ok()
        .map(|()| bytes)
}

impl MasterKey {
    pub fn new(
        keychain: Box<dyn AppKeychain>,
        file: PathBuf,
        random: Random,
        observer: Box<dyn Observer>,
    ) -> Self {
        Self {
            file,
            keychain,
            random,
            observer,
            safe_storage: Mutex::new(SafeStorage::Unread),
            answers: Mutex::default(),
        }
    }

    pub fn prepare(&self) {
        let mut safe_storage = self.safe_storage.lock();
        self.read_safe_storage(&mut safe_storage);
        if !matches!(*safe_storage, SafeStorage::Held(_)) {
            return;
        }
        let attempt = self.resolve(&safe_storage);
        let settled = self.settle(attempt);
        self.forget_secret_once_answered(&mut safe_storage, &settled);
        drop(safe_storage);
        settled.reply();
    }

    #[must_use]
    pub fn answer(&self, reply: Reply) -> bool {
        let mut answers = self.answers.lock();
        if let Some(key) = answers.resolution.as_ref().map(|found| found.key.clone()) {
            drop(answers);
            reply(key);
            return false;
        }
        answers.waiting.push(reply);
        answers.waiting.len() == 1
    }

    pub fn resolve_waiting(&self) {
        let mut safe_storage = self.safe_storage.lock();
        if !matches!(*safe_storage, SafeStorage::Held(_)) {
            self.read_safe_storage(&mut safe_storage);
        }
        let attempt = self.resolve(&safe_storage);
        let settled = self.settle(attempt);
        self.forget_secret_once_answered(&mut safe_storage, &settled);
        drop(safe_storage);
        settled.reply();
    }

    fn forget_secret_once_answered(&self, safe_storage: &mut SafeStorage, settled: &Settled) {
        if settled.cached {
            *safe_storage = SafeStorage::Absent;
        }
    }

    fn settle(&self, attempt: Attempt) -> Settled {
        let source = attempt.outcome.source;
        self.keychain.note(&format!("resolved {}", source.name()));
        log::info!("[webcrypto] master key: {}", source.name());
        self.observer.resolved(source);
        let key = attempt.outcome.key.clone();
        let cached = !attempt.may_change;
        let replies = {
            let mut answers = self.answers.lock();
            answers.resolution = cached.then_some(attempt.outcome);
            std::mem::take(&mut answers.waiting)
        };
        Settled {
            key,
            replies,
            cached,
        }
    }

    fn read_safe_storage(&self, safe_storage: &mut SafeStorage) {
        let read = self.keychain.safe_storage_secret();
        if !self.keychain.is_closed() {
            self.observer.safe_storage_read();
        }
        *safe_storage = match read {
            KeychainRead::Found(secret) => SafeStorage::Held(secret),
            KeychainRead::Missing => SafeStorage::Absent,
            KeychainRead::Failed(_) => SafeStorage::Refused,
        };
    }

    fn resolve(&self, safe_storage: &SafeStorage) -> Attempt {
        let stored = key_file::read(&self.file);
        let SafeStorage::Held(secret) = safe_storage else {
            return self.without_secret(safe_storage, &stored);
        };
        if let Stored::Contents(contents) = &stored
            && let Some(key) = key_file::open(contents, secret)
        {
            return Attempt::settled(Resolution::new(key, Source::File));
        }
        let outcome = match self.old_key() {
            OldKey::Usable(key) => {
                let saved = match stored {
                    Stored::Absent => self.save(key.clone(), secret, Source::Migrated),
                    Stored::Contents(_) => self.replace(key.clone(), secret, Source::Rewrapped),
                    Stored::Unreadable => None,
                };
                saved.unwrap_or_else(|| Resolution::new(key, Source::Legacy))
            }
            OldKey::Missing => {
                let saved = match &stored {
                    Stored::Absent => self
                        .new_key()
                        .and_then(|fresh| self.save(fresh, secret, Source::Generated)),
                    Stored::Contents(contents) if key_file::is_sealed(contents) => self
                        .new_key()
                        .and_then(|fresh| self.replace(fresh, secret, Source::Regenerated)),
                    Stored::Contents(_) | Stored::Unreadable => None,
                };
                saved.unwrap_or_else(Resolution::unavailable)
            }
            OldKey::Unusable => Resolution::unavailable(),
        };
        Attempt::settled(outcome)
    }

    fn without_secret(&self, safe_storage: &SafeStorage, stored: &Stored) -> Attempt {
        let until_the_secret_appears = Attempt {
            outcome: Resolution::unavailable(),
            may_change: matches!(safe_storage, SafeStorage::Absent),
        };
        if *stored != Stored::Absent {
            return until_the_secret_appears;
        }
        match self.old_key() {
            OldKey::Usable(key) => Attempt::settled(Resolution::new(key, Source::Legacy)),
            OldKey::Missing => until_the_secret_appears,
            OldKey::Unusable => Attempt::settled(Resolution::unavailable()),
        }
    }

    fn old_key(&self) -> OldKey {
        match self.keychain.webcrypto_item() {
            KeychainRead::Found(value) => match STANDARD.decode(value.as_slice()) {
                Ok(key) => {
                    let key = Zeroizing::new(key);
                    if key.len() == KEY_LENGTH {
                        OldKey::Usable(key)
                    } else {
                        OldKey::Unusable
                    }
                }
                Err(_) => OldKey::Unusable,
            },
            KeychainRead::Missing => OldKey::Missing,
            KeychainRead::Failed(_) => OldKey::Unusable,
        }
    }

    fn new_key(&self) -> Option<Key> {
        (self.random)().filter(|key| key.len() == KEY_LENGTH)
    }

    fn current(&self, secret: &[u8]) -> Option<Resolution> {
        let Stored::Contents(contents) = key_file::read(&self.file) else {
            return None;
        };
        key_file::open(&contents, secret).map(|key| Resolution::new(key, Source::File))
    }

    fn replace(&self, key: Key, secret: &[u8], source: Source) -> Option<Resolution> {
        match key_file::set_aside(&self.file, secret) {
            SetAside::Moved => self.save(key, secret, source),
            SetAside::Opened(winner) => Some(Resolution::new(winner, Source::File)),
            SetAside::Failed => None,
        }
    }

    fn save(&self, key: Key, secret: &[u8], source: Source) -> Option<Resolution> {
        match key_file::seal(&key, secret) {
            Some(sealed) if key_file::create_in_private_folder(&sealed, &self.file) => {
                Some(Resolution::new(key, source))
            }
            _ => self.current(secret),
        }
    }
}

struct Published;

impl Observer for Published {
    fn safe_storage_read(&self) {
        super::update(|status| status.safe_storage_reads += 1);
    }

    fn resolved(&self, source: Source) {
        super::update(|status| status.web_crypto.source = Some(source));
    }
}

static SHARED: OnceLock<Arc<MasterKey>> = OnceLock::new();

pub fn shared() -> Option<&'static Arc<MasterKey>> {
    SHARED.get()
}

pub fn start(plan: Plan) {
    log::info!("[webcrypto] keychain: {}", plan.keychain.kind());
    let master = SHARED.get_or_init(|| {
        Arc::new(MasterKey::new(
            plan.keychain,
            plan.key_file,
            Box::new(system_random),
            Box::new(Published),
        ))
    });
    master.prepare();
}

#[cfg(test)]
mod tests;
