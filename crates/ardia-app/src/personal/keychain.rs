use std::io::Write;
use std::path::{Path, PathBuf};

use zeroize::Zeroizing;

pub const SAFE_STORAGE_SERVICE: &str = "Ardia Safe Storage";
pub const SAFE_STORAGE_ACCOUNT: &str = "Ardia";
pub const WEBCRYPTO_ACCOUNT_PREFIX: &str = "com.apple.WebKit.WebCrypto.master+";
pub const MOCK_SECRET: &[u8] = b"mock_password";
pub const TEST_SAFE_STORAGE_FILE: &str = "Test Safe Storage Key";
pub const TEST_WEBCRYPTO_FILE: &str = "Test WebCrypto Master Key";
pub const TEST_LOG_FILE: &str = "Test App Keychain Log";
pub const KEY_FILE: &str = "WebCrypto Master Key";
pub const MOCK_KEY_FILE: &str = "Mock WebCrypto Master Key";

const ITEM_NOT_FOUND: i32 = -25300;
const INTERACTION_NOT_ALLOWED: i32 = -25308;
const DECODE: i32 = -26275;

pub fn failure_named(name: &str) -> Option<i32> {
    match name {
        "decode" => Some(DECODE),
        "denied" => Some(-25293),
        "interaction" => Some(-25315),
        "entitlement" => Some(-34018),
        "io" => Some(-36),
        _ => None,
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum KeychainRead {
    Found(Zeroizing<Vec<u8>>),
    Missing,
    Failed(i32),
}

impl std::fmt::Debug for KeychainRead {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            KeychainRead::Found(data) => write!(out, "Found(<{} bytes withheld>)", data.len()),
            KeychainRead::Missing => out.write_str("Missing"),
            KeychainRead::Failed(status) => write!(out, "Failed({status})"),
        }
    }
}

impl KeychainRead {
    fn found(data: Vec<u8>) -> Self {
        if data.is_empty() {
            KeychainRead::Failed(DECODE)
        } else {
            KeychainRead::Found(Zeroizing::new(data))
        }
    }

    pub fn outcome(&self) -> String {
        match self {
            KeychainRead::Found(_) => "found".to_owned(),
            KeychainRead::Missing => "missing".to_owned(),
            KeychainRead::Failed(status) => format!("failed {status}"),
        }
    }
}

pub trait AppKeychain: Send + Sync {
    fn safe_storage_secret(&self) -> KeychainRead;
    fn webcrypto_item(&self) -> KeychainRead;
    fn note(&self, _line: &str) {}
    fn kind(&self) -> &'static str;
    fn is_closed(&self) -> bool {
        false
    }
}

pub struct SystemKeychain {
    bundle: String,
}

impl SystemKeychain {
    pub fn webcrypto_account(&self) -> String {
        format!("{WEBCRYPTO_ACCOUNT_PREFIX}{}", self.bundle)
    }
}

fn read_result(found: security_framework::base::Result<Vec<u8>>) -> KeychainRead {
    match found {
        Ok(data) => KeychainRead::found(data),
        Err(problem) if problem.code() == ITEM_NOT_FOUND => KeychainRead::Missing,
        Err(problem) => KeychainRead::Failed(problem.code()),
    }
}

impl AppKeychain for SystemKeychain {
    fn kind(&self) -> &'static str {
        "system"
    }

    fn safe_storage_secret(&self) -> KeychainRead {
        read_result(security_framework::passwords::get_generic_password(
            SAFE_STORAGE_SERVICE,
            SAFE_STORAGE_ACCOUNT,
        ))
    }

    fn webcrypto_item(&self) -> KeychainRead {
        use security_framework::item::{ItemClass, ItemSearchOptions, SearchResult};
        let found = ItemSearchOptions::new()
            .class(ItemClass::generic_password())
            .account(&self.webcrypto_account())
            .load_data(true)
            .search();
        read_result(found.map(|results| {
            results
                .into_iter()
                .find_map(|result| match result {
                    SearchResult::Data(data) => Some(data),
                    _ => None,
                })
                .unwrap_or_default()
        }))
    }
}

pub struct ClosedKeychain;

impl AppKeychain for ClosedKeychain {
    fn kind(&self) -> &'static str {
        "closed"
    }

    fn safe_storage_secret(&self) -> KeychainRead {
        KeychainRead::Failed(INTERACTION_NOT_ALLOWED)
    }

    fn webcrypto_item(&self) -> KeychainRead {
        KeychainRead::Failed(INTERACTION_NOT_ALLOWED)
    }

    fn is_closed(&self) -> bool {
        true
    }
}

pub struct MockKeychain;

impl AppKeychain for MockKeychain {
    fn kind(&self) -> &'static str {
        "mock"
    }

    fn safe_storage_secret(&self) -> KeychainRead {
        KeychainRead::found(MOCK_SECRET.to_vec())
    }

    fn webcrypto_item(&self) -> KeychainRead {
        KeychainRead::Missing
    }
}

pub struct FileKeychain {
    directory: PathBuf,
    failure: Option<i32>,
}

impl FileKeychain {
    fn find(&self, name: &str, item: &str) -> KeychainRead {
        let read = match self.failure {
            Some(status) => KeychainRead::Failed(status),
            None => match std::fs::read(self.directory.join(name)) {
                Ok(data) => KeychainRead::found(data),
                Err(_) => KeychainRead::Missing,
            },
        };
        self.note(&format!("find {item} {}", read.outcome()));
        read
    }
}

impl AppKeychain for FileKeychain {
    fn kind(&self) -> &'static str {
        "file"
    }

    fn safe_storage_secret(&self) -> KeychainRead {
        self.find(TEST_SAFE_STORAGE_FILE, "safe-storage")
    }

    fn webcrypto_item(&self) -> KeychainRead {
        self.find(TEST_WEBCRYPTO_FILE, "webcrypto")
    }

    fn note(&self, line: &str) {
        let written = std::fs::create_dir_all(&self.directory)
            .and_then(|()| {
                std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(self.directory.join(TEST_LOG_FILE))
            })
            .and_then(|mut log| writeln!(log, "{line}"));
        if let Err(problem) = written {
            log::warn!("the test keychain log wasn't written: {problem}");
        }
    }
}

pub struct Circumstances<'a> {
    pub folder: &'a Path,
    pub named: bool,
    pub background: bool,
    pub mock: bool,
    pub bundle: String,
}

pub struct Plan {
    pub keychain: Box<dyn AppKeychain>,
    pub key_file: PathBuf,
}

pub fn plan(circumstances: Circumstances<'_>, test: &dyn Fn(&str) -> Option<String>) -> Plan {
    let Circumstances {
        folder,
        named,
        background,
        mock,
        bundle,
    } = circumstances;
    let mut name = KEY_FILE;
    let keychain: Box<dyn AppKeychain> = if !named && !mock && !background {
        Box::new(SystemKeychain { bundle })
    } else if !named || !mock {
        Box::new(ClosedKeychain)
    } else if test("keychain").as_deref() == Some("file") {
        Box::new(FileKeychain {
            directory: folder.to_path_buf(),
            failure: test("keychainFail").and_then(|failure| failure_named(&failure)),
        })
    } else {
        name = MOCK_KEY_FILE;
        Box::new(MockKeychain)
    };
    Plan {
        keychain,
        key_file: folder.join(name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn planned(
        folder: &Path,
        named: bool,
        background: bool,
        mock: bool,
        test: &[(&str, &str)],
    ) -> Plan {
        plan(
            Circumstances {
                folder,
                named,
                background,
                mock,
                bundle: "com.ardia.browser".to_owned(),
            },
            &|key| {
                test.iter()
                    .find(|(name, _)| *name == key)
                    .map(|(_, value)| (*value).to_owned())
            },
        )
    }

    #[test]
    fn only_an_installed_foreground_instance_with_the_real_keychain_reads_it() {
        let folder = tempfile::tempdir().expect("folder");
        for named in [false, true] {
            for background in [false, true] {
                for mock in [false, true] {
                    let plan = planned(folder.path(), named, background, mock, &[]);
                    let system = plan.keychain.kind() == "system";
                    assert_eq!(system, !named && !background && !mock);
                }
            }
        }
    }

    #[test]
    fn every_other_instance_reads_a_stand_in_or_nothing() {
        let folder = tempfile::tempdir().expect("folder");
        let closed = [
            (false, true, false),
            (false, false, true),
            (true, false, false),
        ];
        for (named, background, mock) in closed {
            let plan = planned(
                folder.path(),
                named,
                background,
                mock,
                &[("keychain", "file")],
            );
            assert_eq!(
                plan.keychain.safe_storage_secret(),
                KeychainRead::Failed(INTERACTION_NOT_ALLOWED)
            );
            assert_eq!(plan.key_file, folder.path().join(KEY_FILE));
        }
        let mock = planned(folder.path(), true, true, true, &[]);
        assert_eq!(
            mock.keychain.safe_storage_secret(),
            KeychainRead::found(MOCK_SECRET.to_vec())
        );
        assert_eq!(mock.keychain.webcrypto_item(), KeychainRead::Missing);
        assert_eq!(mock.key_file, folder.path().join(MOCK_KEY_FILE));
    }

    #[test]
    fn the_file_stand_in_reads_seed_files_and_logs_each_read() {
        let folder = tempfile::tempdir().expect("folder");
        let files = planned(folder.path(), true, true, true, &[("keychain", "file")]);
        assert_eq!(files.key_file, folder.path().join(KEY_FILE));
        assert_eq!(files.keychain.safe_storage_secret(), KeychainRead::Missing);
        std::fs::write(folder.path().join(TEST_SAFE_STORAGE_FILE), "secret").expect("seed");
        std::fs::write(folder.path().join(TEST_WEBCRYPTO_FILE), "").expect("seed");
        assert_eq!(
            files.keychain.safe_storage_secret(),
            KeychainRead::found(b"secret".to_vec())
        );
        assert_eq!(
            files.keychain.webcrypto_item(),
            KeychainRead::Failed(DECODE)
        );
        assert_eq!(
            std::fs::read_to_string(folder.path().join(TEST_LOG_FILE)).expect("log"),
            "find safe-storage missing\nfind safe-storage found\nfind webcrypto failed -26275\n"
        );
        for (name, status) in [
            ("decode", -26275),
            ("denied", -25293),
            ("interaction", -25315),
            ("entitlement", -34018),
            ("io", -36),
        ] {
            let failing = planned(
                folder.path(),
                true,
                true,
                true,
                &[("keychain", "file"), ("keychainFail", name)],
            );
            assert_eq!(
                failing.keychain.safe_storage_secret(),
                KeychainRead::Failed(status)
            );
        }
    }

    #[test]
    fn a_secret_never_reaches_a_debug_line() {
        let secret = KeychainRead::found(b"synthetic-secret".to_vec());
        let shown = format!("{secret:?} {:?}", Some(&secret));
        assert!(!shown.contains("synthetic") && shown.contains("16 bytes withheld"));
        assert_eq!(
            format!("{:?}", KeychainRead::Failed(-25293)),
            "Failed(-25293)"
        );
    }

    #[test]
    fn the_old_webcrypto_item_is_named_for_the_bundle() {
        let keychain = SystemKeychain {
            bundle: "com.ardia.browser".to_owned(),
        };
        assert_eq!(
            keychain.webcrypto_account(),
            "com.apple.WebKit.WebCrypto.master+com.ardia.browser"
        );
    }
}
