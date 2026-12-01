use std::collections::BTreeMap;
use std::fs::{DirBuilder, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use ardia_state::webkit_extensions::WebKitExtensionRow;
use serde::{Deserialize, Serialize};

use super::package::is_fingerprint;

pub const FOLDER: &str = "WebKit Extensions";
pub const DOCUMENT: &str = "extensions.json";
const VERSION: u64 = 1;
const STAGING: &str = "staging-";
const ASIDE: &str = "extensions.unreadable-";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    pub id: String,
    pub path: String,
    pub fingerprint: String,
    pub name: String,
    pub version: String,
    pub enabled: bool,
    pub requested_permissions: Vec<String>,
    pub requested_origins: Vec<String>,
    pub permissions: Vec<String>,
    pub origins: Vec<String>,
}

impl Record {
    pub fn row(
        &self,
        loaded: bool,
        errors: Vec<String>,
        icon: Option<String>,
    ) -> WebKitExtensionRow {
        WebKitExtensionRow {
            id: self.id.clone(),
            name: self.name.clone(),
            version: self.version.clone(),
            path: self.path.clone(),
            fingerprint: self.fingerprint.clone(),
            enabled: self.enabled,
            loaded,
            requested_permissions: self.requested_permissions.clone(),
            requested_origins: self.requested_origins.clone(),
            granted_permissions: self.permissions.clone(),
            granted_origins: self.origins.clone(),
            errors,
            icon,
        }
    }

    fn valid(&self) -> bool {
        self.id.len() == 36
            && uuid::Uuid::try_parse(&self.id).is_ok()
            && is_fingerprint(&self.fingerprint)
    }
}

pub type Records = BTreeMap<String, Record>;

#[derive(Serialize, Deserialize)]
struct Document {
    version: u64,
    extensions: Vec<Record>,
}

pub fn parse(bytes: &[u8]) -> Option<Records> {
    let document: Document = serde_json::from_slice(bytes).ok()?;
    (document.version == VERSION).then(|| {
        document
            .extensions
            .into_iter()
            .filter(Record::valid)
            .map(|record| (record.id.clone(), record))
            .collect()
    })
}

#[derive(Debug)]
pub struct Store {
    directory: PathBuf,
    unreadable: bool,
}

impl Store {
    pub fn open(data_dir: &Path, store: &str) -> (Store, Records) {
        let directory = data_dir.join(FOLDER).join(store);
        let (records, unreadable) = match std::fs::read(directory.join(DOCUMENT)) {
            Ok(bytes) => match parse(&bytes) {
                Some(records) => (records, false),
                None => (Records::new(), true),
            },
            Err(problem) => (
                Records::new(),
                problem.kind() != std::io::ErrorKind::NotFound,
            ),
        };
        (
            Store {
                directory,
                unreadable,
            },
            records,
        )
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    pub fn package(&self, id: &str, fingerprint: &str) -> PathBuf {
        self.directory.join(id).join(fingerprint)
    }

    pub fn staging(&self, token: &str) -> PathBuf {
        self.directory.join(format!("{STAGING}{token}"))
    }

    pub fn sweep_staging(&self) {
        let Ok(entries) = std::fs::read_dir(&self.directory) else {
            return;
        };
        for entry in entries.flatten() {
            let left_over = entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with(STAGING))
                && entry.file_type().is_ok_and(|kind| kind.is_dir());
            if left_over && let Err(problem) = std::fs::remove_dir_all(entry.path()) {
                log::warn!("an unfinished extension copy stayed on disk: {problem}");
            }
        }
    }

    pub fn save(&mut self, records: &Records) -> std::io::Result<()> {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.directory)?;
        let document = Document {
            version: VERSION,
            extensions: records.values().cloned().collect(),
        };
        let bytes = serde_json::to_vec(&document).map_err(std::io::Error::other)?;
        let target = self.directory.join(DOCUMENT);
        if self.unreadable {
            let aside = format!("{ASIDE}{}.json", uuid::Uuid::new_v4());
            match std::fs::rename(&target, self.directory.join(aside)) {
                Err(problem) if problem.kind() != std::io::ErrorKind::NotFound => {
                    return Err(problem);
                }
                _ => self.unreadable = false,
            }
        }
        let temporary = self
            .directory
            .join(format!(".{DOCUMENT}.{}", uuid::Uuid::new_v4()));
        let written = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temporary)
            .and_then(|mut file| {
                file.write_all(&bytes)?;
                file.sync_all()
            })
            .and_then(|()| std::fs::rename(&temporary, &target));
        if written.is_err() {
            let _ = std::fs::remove_file(&temporary);
        }
        written
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    const ID: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";

    fn record() -> Record {
        Record {
            id: ID.into(),
            path: "/tmp/fixture".into(),
            fingerprint: "a".repeat(64),
            name: "Fixture".into(),
            version: "1".into(),
            enabled: true,
            requested_permissions: vec!["storage".into()],
            requested_origins: vec!["https://example.com/*".into()],
            permissions: vec!["storage".into()],
            origins: vec!["https://example.com/*".into()],
        }
    }

    fn saved_by_the_old_app() -> String {
        format!(
            r#"{{"version":1,"extensions":[{{"id":"{ID}","path":"\/tmp\/source","fingerprint":"{}","name":"Fixture","version":"1.2","enabled":true,
            "requestedPermissions":["storage","tabs"],"requestedOrigins":["https:\/\/example.com\/*"],"permissions":["storage","tabs"],"origins":["https:\/\/example.com\/*"]}}]}}"#,
            "b".repeat(64)
        )
    }

    fn entries(directory: &Path) -> Vec<String> {
        let mut found: Vec<String> = std::fs::read_dir(directory)
            .expect("listed")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        found.sort();
        found
    }

    #[test]
    fn the_old_apps_saved_approvals_read_back_unchanged() {
        let records = parse(saved_by_the_old_app().as_bytes()).expect("readable");
        let record = &records[ID];
        assert_eq!(record.path, "/tmp/source");
        assert_eq!(record.permissions, ["storage", "tabs"]);
        assert_eq!(record.origins, ["https://example.com/*"]);
        assert!(record.enabled);
    }

    #[test]
    fn unknown_unversioned_or_corrupt_documents_never_load() {
        for source in [
            "[]",
            "{}",
            r#"{"version":0,"extensions":[]}"#,
            r#"{"version":2,"extensions":[]}"#,
            r#"{"version":-1,"extensions":[]}"#,
            r#"{"version":true,"extensions":[]}"#,
            r#"{"version":"1","extensions":[]}"#,
            r#"{"version":1.5,"extensions":[]}"#,
            r#"{"version":1,"extensions":[{}]}"#,
            r#"{"version":1,"extensions":null}"#,
            r#"{"version":1}"#,
            r#"{"version":1"#,
        ] {
            assert_eq!(parse(source.as_bytes()), None, "{source}");
        }
    }

    #[test]
    fn records_that_could_leave_the_folder_are_dropped() {
        let outside = [
            Record {
                id: "../../escape".into(),
                ..record()
            },
            Record {
                id: ID.replace('-', ""),
                ..record()
            },
            Record {
                id: format!("{{{ID}}}"),
                ..record()
            },
            Record {
                fingerprint: "../".into(),
                ..record()
            },
        ];
        for refused in outside {
            let document = serde_json::json!({ "version": 1, "extensions": [refused] });
            let bytes = serde_json::to_vec(&document).expect("json");
            assert_eq!(parse(&bytes), Some(Records::new()), "{refused:?}");
        }
    }

    #[test]
    fn saving_replaces_the_document_in_a_private_folder() {
        let root = tempfile::tempdir().expect("scratch");
        let (mut store, records) = Store::open(root.path(), "STORE");
        assert!(records.is_empty());
        assert_eq!(
            store.directory(),
            root.path().join("WebKit Extensions/STORE")
        );
        let saved = Records::from([(ID.to_owned(), record())]);
        store.save(&saved).expect("saved");
        store.save(&saved).expect("saved again");
        assert_eq!(entries(store.directory()), [DOCUMENT]);
        let mode = |path: &Path| {
            std::fs::metadata(path)
                .expect("metadata")
                .permissions()
                .mode()
                & 0o777
        };
        assert_eq!(mode(store.directory()), 0o700);
        assert_eq!(mode(&store.directory().join(DOCUMENT)), 0o600);
        assert_eq!(Store::open(root.path(), "STORE").1, saved);
        assert!(Store::open(root.path(), "OTHER").1.is_empty());
    }

    #[test]
    fn a_document_this_version_cannot_read_is_kept_aside_not_overwritten() {
        let root = tempfile::tempdir().expect("scratch");
        let folder = root.path().join(FOLDER).join("STORE");
        std::fs::create_dir_all(&folder).expect("folder");
        let newer = r#"{"version":2,"extensions":[{"id":"later"}]}"#;
        std::fs::write(folder.join(DOCUMENT), newer).expect("newer");
        let (mut store, records) = Store::open(root.path(), "STORE");
        assert!(records.is_empty());
        let saved = Records::from([(ID.to_owned(), record())]);
        store.save(&saved).expect("saved");
        store.save(&saved).expect("saved again");
        let names = entries(&folder);
        assert_eq!(names.len(), 2, "{names:?}");
        let aside = names
            .iter()
            .find(|name| name.starts_with(ASIDE))
            .expect("kept aside");
        assert_eq!(
            std::fs::read_to_string(folder.join(aside)).expect("original"),
            newer
        );
        assert_eq!(Store::open(root.path(), "STORE").1, saved);
    }

    #[test]
    fn only_unfinished_copies_are_swept() {
        let root = tempfile::tempdir().expect("scratch");
        let (mut store, _) = Store::open(root.path(), "STORE");
        store.sweep_staging();
        store
            .save(&Records::from([(ID.to_owned(), record())]))
            .expect("saved");
        let installed = store.package(ID, &"a".repeat(64));
        for folder in [&installed, &store.staging("one"), &store.staging("two")] {
            std::fs::create_dir_all(folder.join("inner")).expect("folder");
        }
        std::fs::write(store.directory().join("staging-file"), "").expect("file");
        store.sweep_staging();
        assert_eq!(entries(store.directory()), [ID, DOCUMENT, "staging-file"]);
        assert!(installed.join("inner").is_dir());
    }

    #[test]
    fn a_row_carries_the_saved_grants() {
        let row = record().row(
            true,
            vec!["note".into()],
            Some("data:image/png;base64,AA==".into()),
        );
        assert!(row.loaded && row.enabled);
        assert_eq!(row.granted_permissions, ["storage"]);
        assert_eq!(row.granted_origins, ["https://example.com/*"]);
        assert_eq!(row.errors, ["note"]);
        assert_eq!(row.icon.as_deref(), Some("data:image/png;base64,AA=="));
    }
}
