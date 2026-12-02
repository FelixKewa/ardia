use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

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

struct Book {
    status: Status,
    target: Option<Target>,
}

static BOOK: Mutex<Book> = Mutex::new(Book {
    status: Status {
        mock_keychain: false,
        web_crypto: WebCryptoStatus {
            source: None,
            requested: false,
        },
        safe_storage_reads: 0,
    },
    target: None,
});

pub fn status() -> Status {
    BOOK.lock().status
}

pub fn update(change: impl FnOnce(&mut Status)) {
    let mut book = BOOK.lock();
    let before = book.status;
    change(&mut book.status);
    if book.status != before {
        publish(&book);
    }
}

pub fn start_receipt(data_dir: &Path, launch: Launch, build: &str) {
    if !launch.personal() {
        return;
    }
    let mut book = BOOK.lock();
    book.target = Some(Target {
        file: data_dir.join(FILE_NAME),
        launch,
        build: build.to_owned(),
        started_at: ardia_state::store::now_ms(),
    });
    publish(&book);
}

fn publish(book: &Book) {
    let Some(target) = &book.target else {
        return;
    };
    if let Err(problem) = write(target, book.status) {
        log::warn!("the launch receipt wasn't written: {problem}");
    }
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

    use serde_json::json;

    use super::*;

    #[test]
    fn the_receipt_holds_states_and_counts_in_the_agreed_shape() {
        let folder = tempfile::tempdir().expect("data");
        let target = Target {
            file: folder.path().join(FILE_NAME),
            launch: Launch::Verified,
            build: "1007".to_owned(),
            started_at: 1_795_000_000_000,
        };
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
}
