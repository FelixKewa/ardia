use std::collections::HashSet;
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use objc2::msg_send;
use objc2::rc::Retained;
use objc2_foundation::NSString;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::webkit::page::store_identifier;

pub const FILE_NAME: &str = "WebKit Imported Stores.json";
const PROFILE_PREFIX: &str = "preview-import-";
const LARGEST: u64 = 1024 * 1024;
const MOST_ENTRIES: usize = 100;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    profile: String,
    source_scope: String,
    source_profile: String,
    identifier: String,
}

#[derive(Deserialize)]
struct Document {
    version: i64,
    destination: String,
    entries: Vec<Entry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Imported {
    pub profile: String,
    pub store: [u8; 16],
}

pub struct Setup {
    pub destination: PathBuf,
    pub data_dir_named: bool,
    pub bundle: Option<String>,
    pub scratch_requested: bool,
}

impl Setup {
    fn reads_the_file(&self) -> bool {
        if self.bundle.as_deref() == Some(super::BUNDLE_ID) {
            !self.data_dir_named
        } else {
            self.scratch_requested
        }
    }

    fn load(&self) -> Vec<Imported> {
        if !self.reads_the_file() {
            return Vec::new();
        }
        read(&self.destination.join(FILE_NAME))
            .and_then(|data| parse(&data, &self.destination))
            .unwrap_or_default()
    }
}

pub fn imported_profile(scope: &str, profile: &str) -> String {
    let digest = Sha256::digest(format!("ardia.preview-import|{scope}|{profile}").as_bytes());
    let hex: String = digest[..16].iter().map(|b| format!("{b:02x}")).collect();
    format!("{PROFILE_PREFIX}{hex}")
}

fn standardized(path: &str) -> String {
    let standardized: Retained<NSString> =
        unsafe { msg_send![&*NSString::from_str(path), stringByStandardizingPath] };
    standardized.to_string()
}

fn acceptable(entry: &Entry, destination: &Path) -> Option<Imported> {
    let scope = entry.source_scope.as_str();
    let profile = entry.source_profile.as_str();
    let plain_profile = profile.len() <= 200
        && profile
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        && !profile.starts_with("incognito");
    let plain_scope = scope.starts_with('/')
        && scope != "/"
        && !scope.contains('\0')
        && standardized(scope) == scope
        && destination.parent() != Some(Path::new(scope));
    if !plain_profile || !plain_scope || entry.profile != imported_profile(scope, profile) {
        return None;
    }
    let store = store_identifier(scope, profile);
    let named = (entry.identifier.len() == 36)
        .then(|| uuid::Uuid::parse_str(&entry.identifier).ok())
        .flatten()?;
    (named.into_bytes() == store).then(|| Imported {
        profile: entry.profile.clone(),
        store,
    })
}

pub fn parse(data: &[u8], destination: &Path) -> Option<Vec<Imported>> {
    if data.len() as u64 > LARGEST {
        return None;
    }
    let document: Document = serde_json::from_slice(data).ok()?;
    if document.version != 1
        || destination.to_str() != Some(document.destination.as_str())
        || document.entries.len() > MOST_ENTRIES
    {
        return None;
    }
    let mut profiles = HashSet::new();
    let mut stores = HashSet::new();
    document
        .entries
        .iter()
        .map(|entry| {
            acceptable(entry, destination).filter(|found| {
                profiles.insert(found.profile.clone()) && stores.insert(found.store)
            })
        })
        .collect()
}

fn read(file: &Path) -> Option<Vec<u8>> {
    let opened = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(file)
        .ok()?;
    let found = opened.metadata().ok()?;
    let owner = unsafe { libc::getuid() };
    if !found.is_file() || found.uid() != owner || found.len() == 0 || found.len() > LARGEST {
        return None;
    }
    let mut data = Vec::new();
    opened.take(LARGEST + 1).read_to_end(&mut data).ok()?;
    (data.len() as u64 <= LARGEST).then_some(data)
}

static SETUP: OnceLock<Setup> = OnceLock::new();
static MAPPED: OnceLock<Vec<Imported>> = OnceLock::new();

pub fn configure(setup: Setup) {
    let _ = SETUP.set(setup);
}

pub fn mapped() -> &'static [Imported] {
    match SETUP.get() {
        Some(setup) => MAPPED.get_or_init(|| setup.load()),
        None => &[],
    }
}

pub fn store_for(profile: &str) -> Option<[u8; 16]> {
    if !profile.starts_with(PROFILE_PREFIX) {
        return None;
    }
    mapped()
        .iter()
        .find(|found| found.profile == profile)
        .map(|found| found.store)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use serde_json::{Value, json};

    use super::*;
    use crate::webkit::page::uuid_string;

    const SOURCE: &str = "/Users/someone/Library/Application Support/Ardia Preview";

    fn entry(scope: &str, profile: &str) -> Value {
        json!({
            "profile": imported_profile(scope, profile),
            "sourceScope": scope,
            "sourceProfile": profile,
            "identifier": uuid_string(&store_identifier(scope, profile)),
        })
    }

    fn document(destination: &Path, entries: Vec<Value>) -> Value {
        json!({ "version": 1, "destination": destination, "entries": entries })
    }

    fn parsed(destination: &Path, document: &Value) -> Option<Vec<Imported>> {
        parse(
            &serde_json::to_vec(document).expect("document"),
            destination,
        )
    }

    #[test]
    fn the_names_and_store_ids_match_the_old_import() {
        assert_eq!(
            imported_profile("/synthetic/source", "Default"),
            "preview-import-af566300b41a2a0c94b6ee7ab90d0214"
        );
        assert_eq!(
            imported_profile("/synthetic/source", ""),
            "preview-import-a1ee56854b9e51e4df4655162a0e9ad7"
        );
        let preview =
            "/var/folders/yc/hhlx_7z502gf9rs3szbtrbsr0000gn/T/ardia-webkit-preview-profile";
        assert_eq!(
            uuid_string(&store_identifier(preview, "")),
            "AF4FA80E-706A-5BD0-9BE1-AD8F105197FC"
        );
        assert_eq!(
            uuid_string(&store_identifier("", "")),
            "E759FBD0-715C-5C5C-BD62-F9C96B18996D"
        );
    }

    #[test]
    fn a_well_formed_document_maps_each_profile_to_its_source_store() {
        let destination = Path::new("/Users/someone/data/Chromium");
        let found = parsed(
            destination,
            &document(destination, vec![entry(SOURCE, ""), entry(SOURCE, "work")]),
        )
        .expect("accepted");
        assert_eq!(found.len(), 2);
        assert_eq!(found[1].profile, imported_profile(SOURCE, "work"));
        assert_eq!(found[1].store, store_identifier(SOURCE, "work"));
        let mut lower = entry(SOURCE, "work");
        lower["identifier"] = json!(
            lower["identifier"]
                .as_str()
                .expect("id")
                .to_ascii_lowercase()
        );
        assert!(parsed(destination, &document(destination, vec![lower])).is_some());
    }

    #[test]
    fn one_bad_entry_refuses_the_whole_document() {
        let destination = Path::new("/Users/someone/data/Chromium");
        let good = || entry(SOURCE, "work");
        let changed = |key: &str, value: Value| {
            let mut entry = entry(SOURCE, "other");
            entry[key] = value;
            entry
        };
        for bad in [
            good(),
            entry("relative/source", ""),
            entry("/", ""),
            entry("/Users/someone/data", ""),
            entry("/Users/someone/data/", ""),
            entry("/Users/someone/./source", ""),
            entry("/Users/someone/source/../source", ""),
            entry(SOURCE, "with space"),
            entry(SOURCE, "incognito:w1"),
            entry(SOURCE, &"x".repeat(201)),
            changed("profile", json!(imported_profile(SOURCE, "work"))),
            changed(
                "identifier",
                json!(uuid_string(&store_identifier(SOURCE, "work"))),
            ),
            changed(
                "identifier",
                json!(uuid_string(&store_identifier(SOURCE, "other")).replace('-', "")),
            ),
            changed("sourceProfile", json!(7)),
        ] {
            assert_eq!(
                parsed(
                    destination,
                    &document(destination, vec![good(), bad.clone()])
                ),
                None,
                "{bad}"
            );
        }
        let many = (0..101)
            .map(|index| entry(SOURCE, &format!("p{index}")))
            .collect();
        assert_eq!(parsed(destination, &document(destination, many)), None);
        let mut newer = document(destination, vec![good()]);
        newer["version"] = json!(2);
        assert_eq!(parsed(destination, &newer), None);
        let elsewhere = document(Path::new("/elsewhere/Chromium"), vec![good()]);
        assert_eq!(parsed(destination, &elsewhere), None);
        assert_eq!(parse(b"not json", destination), None);
    }

    #[test]
    fn only_an_installed_copy_or_a_requested_proof_copy_reads_the_file() {
        let reads = |bundle: &str, named: bool, scratch: bool| {
            Setup {
                destination: PathBuf::from("/nowhere"),
                data_dir_named: named,
                bundle: Some(bundle.to_owned()),
                scratch_requested: scratch,
            }
            .reads_the_file()
        };
        for scratch in [false, true] {
            assert!(reads(crate::personal::BUNDLE_ID, false, scratch));
            assert!(!reads(crate::personal::BUNDLE_ID, true, scratch));
        }
        for named in [false, true] {
            assert!(reads("com.example.proof", named, true));
            assert!(!reads("com.example.proof", named, false));
        }
    }

    #[test]
    fn only_a_small_regular_file_of_this_user_is_read() {
        let folder = tempfile::tempdir().expect("folder");
        let destination = folder.path().join("Chromium");
        std::fs::create_dir(&destination).expect("destination");
        let file = destination.join(FILE_NAME);
        let text =
            serde_json::to_vec(&document(&destination, vec![entry(SOURCE, "")])).expect("document");
        let load = || {
            Setup {
                destination: destination.clone(),
                data_dir_named: true,
                bundle: Some("com.example.proof".to_owned()),
                scratch_requested: true,
            }
            .load()
        };
        assert!(load().is_empty());
        std::fs::write(&file, &text).expect("write");
        assert_eq!(load().len(), 1);
        std::fs::write(&file, b"").expect("write");
        assert!(load().is_empty());
        let mut padded = text.clone();
        padded.resize(LARGEST as usize + 1, b' ');
        std::fs::write(&file, &padded).expect("write");
        assert!(load().is_empty());
        padded.truncate(LARGEST as usize);
        std::fs::write(&file, &padded).expect("write");
        assert_eq!(load().len(), 1);
        let target = folder.path().join("target.json");
        std::fs::write(&target, &text).expect("write");
        std::fs::remove_file(&file).expect("remove");
        symlink(&target, &file).expect("link");
        assert!(load().is_empty());
    }
}
