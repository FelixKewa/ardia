use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use parking_lot::Mutex;
use serde::Serialize;

use super::Launch;
use super::webcrypto::Source;

pub const FILE_NAME: &str = "personal-launch.json";
const VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebCryptoStatus {
    pub source: Option<Source>,
    pub requested: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub mock_keychain: bool,
    pub web_crypto: WebCryptoStatus,
    pub safe_storage_reads: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Document<'a> {
    version: u32,
    launch: &'static str,
    mock_keychain: bool,
    web_crypto: WebCryptoStatus,
    safe_storage_reads: u32,
    build: &'a str,
    pid: u32,
    started_at: i64,
}

#[derive(Clone)]
struct Target {
    file: PathBuf,
    launch: Launch,
    build: String,
    started_at: i64,
}

#[derive(Default)]
struct Book {
    status: Status,
    target: Option<Target>,
}

type Writer = dyn Fn(&Target, Status) -> std::io::Result<()> + Send + Sync;

struct Receipt {
    book: Mutex<Book>,
    writing: Mutex<()>,
    writer: Box<Writer>,
}

impl Receipt {
    fn new(writer: Box<Writer>) -> Arc<Self> {
        Arc::new(Self {
            book: Mutex::default(),
            writing: Mutex::new(()),
            writer,
        })
    }

    fn status(&self) -> Status {
        self.book.lock().status
    }

    fn start(&self, target: Target) {
        self.book.lock().target = Some(target);
        self.write_latest();
    }

    fn update(self: &Arc<Self>, change: impl FnOnce(&mut Status)) {
        let changed = {
            let mut book = self.book.lock();
            let before = book.status;
            change(&mut book.status);
            book.status != before && book.target.is_some()
        };
        if !changed {
            return;
        }
        let me = Arc::clone(self);
        let started =
            crate::counted::thread_under("personal-receipt", crate::counted::token(), move || {
                me.write_latest()
            });
        if let Err(problem) = started {
            log::warn!("the launch receipt is written on this thread: {problem}");
            self.write_latest();
        }
    }

    fn write_latest(&self) {
        let _one_at_a_time = self.writing.lock();
        let (target, status) = {
            let book = self.book.lock();
            (book.target.clone(), book.status)
        };
        if let Some(target) = target
            && let Err(problem) = (self.writer)(&target, status)
        {
            log::warn!("the launch receipt wasn't written: {problem}");
        }
    }
}

fn shared() -> &'static Arc<Receipt> {
    static RECEIPT: OnceLock<Arc<Receipt>> = OnceLock::new();
    RECEIPT.get_or_init(|| Receipt::new(Box::new(write)))
}

pub fn status() -> Status {
    shared().status()
}

pub fn update(change: impl FnOnce(&mut Status)) {
    shared().update(change);
}

pub fn start_receipt(data_dir: &Path, launch: Launch, build: &str) {
    if !launch.personal() {
        return;
    }
    shared().start(Target {
        file: data_dir.join(FILE_NAME),
        launch,
        build: build.to_owned(),
        started_at: ardia_state::store::now_ms(),
    });
}

fn write(target: &Target, status: Status) -> std::io::Result<()> {
    let document = Document {
        version: VERSION,
        launch: target.launch.name(),
        mock_keychain: status.mock_keychain,
        web_crypto: status.web_crypto,
        safe_storage_reads: status.safe_storage_reads,
        build: &target.build,
        pid: std::process::id(),
        started_at: target.started_at,
    };
    let bytes = serde_json::to_vec_pretty(&document).map_err(std::io::Error::other)?;
    let staged = target
        .file
        .with_extension(format!("json.{}", uuid::Uuid::new_v4()));
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&staged)
        .and_then(|mut file| file.write_all(&bytes))
        .and_then(|()| std::fs::rename(&staged, &target.file));
    if written.is_err() {
        let _ = std::fs::remove_file(&staged);
    }
    written
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::sync::mpsc;
    use std::time::Duration;

    use serde_json::json;

    use super::*;

    fn target(folder: &Path) -> Target {
        Target {
            file: folder.join(FILE_NAME),
            launch: Launch::Verified,
            build: "1007".to_owned(),
            started_at: 1_795_000_000_000,
        }
    }

    #[test]
    fn the_receipt_holds_states_and_counts_in_the_agreed_shape() {
        let folder = tempfile::tempdir().expect("data");
        let target = target(folder.path());
        let status = Status {
            mock_keychain: false,
            web_crypto: WebCryptoStatus {
                source: Some(Source::File),
                requested: false,
            },
            safe_storage_reads: 1,
        };
        write(&target, status).expect("written");
        let found: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&target.file).expect("receipt")).expect("json");
        assert_eq!(
            found,
            json!({
                "version": 1,
                "launch": "verified",
                "mockKeychain": false,
                "webCrypto": { "source": "file", "requested": false },
                "safeStorageReads": 1,
                "build": "1007",
                "pid": std::process::id(),
                "startedAt": 1_795_000_000_000_i64,
            })
        );
        write(&target, Status::default()).expect("rewritten");
        let mode = std::fs::metadata(&target.file)
            .expect("receipt")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(
            std::fs::read_dir(folder.path()).expect("list").count(),
            1,
            "no staged copy stays behind"
        );
        assert!(
            std::fs::read_to_string(&target.file)
                .expect("receipt")
                .contains("\"source\": null")
        );
    }

    #[test]
    fn a_change_is_written_by_another_thread_and_the_last_state_wins() {
        let folder = tempfile::tempdir().expect("data");
        let (wrote, written) = mpsc::channel();
        let (release, gate) = mpsc::channel::<()>();
        let gate = Mutex::new(gate);
        let caller = std::thread::current().id();
        let receipt = Receipt::new(Box::new(move |_, status| {
            let _ = wrote.send((std::thread::current().id(), status));
            if status.safe_storage_reads == 1 {
                gate.lock().recv_timeout(Duration::from_secs(20)).ok();
            }
            Ok(())
        }));
        receipt.start(target(folder.path()));
        let (first, initial) = written
            .recv_timeout(Duration::from_secs(20))
            .expect("start");
        assert_eq!((first, initial), (caller, Status::default()));
        receipt.update(|status| status.safe_storage_reads = 1);
        let (second, blocked) = written
            .recv_timeout(Duration::from_secs(20))
            .expect("first change");
        assert_ne!(second, caller, "a change is written off the calling thread");
        assert_eq!(blocked.safe_storage_reads, 1);
        for reads in [2, 3, 4] {
            receipt.update(|status| status.safe_storage_reads = reads);
        }
        release.send(()).expect("release");
        let last = std::iter::from_fn(|| written.recv_timeout(Duration::from_secs(2)).ok())
            .last()
            .expect("later writes");
        assert_eq!(
            last.1.safe_storage_reads, 4,
            "the latest state is the one left"
        );
        assert_eq!(receipt.status().safe_storage_reads, 4);
    }

    #[test]
    fn nothing_is_written_before_a_launch_receipt_is_started_or_when_nothing_changed() {
        let writes = Arc::new(Mutex::new(0u32));
        let counted = Arc::clone(&writes);
        let receipt = Receipt::new(Box::new(move |_, _| {
            *counted.lock() += 1;
            Ok(())
        }));
        receipt.update(|status| status.safe_storage_reads = 1);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(*writes.lock(), 0);
        let folder = tempfile::tempdir().expect("data");
        receipt.start(target(folder.path()));
        assert_eq!(*writes.lock(), 1);
        receipt.update(|status| status.safe_storage_reads = 1);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(*writes.lock(), 1);
    }
}
