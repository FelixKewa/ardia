use std::collections::BTreeMap;
use std::ffi::CString;
use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Component, Path, PathBuf};

use icu_normalizer::ComposingNormalizerBorrowed;
use sha2::{Digest, Sha256};

const MANIFEST: &str = "manifest.json";
const DIRECTORY_FLAGS: i32 =
    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
const FILE_FLAGS: i32 = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC;

const UNREADABLE: &str = "The extension folder could not be read.";
const TOO_LARGE: &str = "The extension exceeds the package size limit.";
const UNSUPPORTED: &str = "The extension contains an unsupported file.";
const LINKED: &str = "Extension folders must not contain symbolic links.";
const MOVED: &str = "The extension changed while it was being inspected.";

#[derive(Clone, Copy, Debug)]
struct Limits {
    bytes: u64,
    files: usize,
    manifest: u64,
}

const LIMITS: Limits = Limits {
    bytes: 512 * 1024 * 1024,
    files: 50_000,
    manifest: 1024 * 1024,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub source: PathBuf,
    pub directory: PathBuf,
    pub fingerprint: String,
    pub legacy_fingerprint: String,
}

struct Fingerprints {
    current: String,
    legacy: String,
}

pub fn is_fingerprint(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub fn source(path: &str) -> Result<PathBuf, String> {
    if !path.starts_with('/') || path.contains('\0') {
        return Err("Choose an extension folder using an absolute path.".to_owned());
    }
    let tidy = tidy(Path::new(path));
    let found = std::fs::symlink_metadata(&tidy).map_err(|_| UNREADABLE.to_owned())?;
    if !found.is_dir() {
        return Err("The extension must be a folder, not a symbolic link.".to_owned());
    }
    std::fs::canonicalize(&tidy)
        .map_err(|_| "The extension folder could not be resolved.".to_owned())
}

fn tidy(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

pub fn snapshot(path: &str, into: &Path) -> Result<Snapshot, String> {
    snapshot_within(path, into, LIMITS)
}

fn snapshot_within(path: &str, into: &Path, limits: Limits) -> Result<Snapshot, String> {
    let root = source(path)?;
    let names = resources(&root, limits)?;
    create_private_directory(into)?;
    let copied = fingerprints(&names, &root, limits, |name, data| {
        write_new(into, name, data)
    });
    match copied {
        Ok(found) => Ok(Snapshot {
            source: root,
            directory: into.to_path_buf(),
            fingerprint: found.current,
            legacy_fingerprint: found.legacy,
        }),
        Err(problem) => {
            if let Err(left) = std::fs::remove_dir_all(into) {
                log::warn!("a refused extension copy stayed on disk: {left}");
            }
            Err(problem)
        }
    }
}

pub fn unchanged(path: &str, approved: &str) -> Result<bool, String> {
    let root = source(path)?;
    let found = fingerprints(&resources(&root, LIMITS)?, &root, LIMITS, |_, _| Ok(()))?;
    Ok(found.current == approved || found.legacy == approved)
}

fn create_private_directory(path: &Path) -> Result<(), String> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .map_err(|_| "The extension could not be copied.".to_owned())
}

fn write_new(root: &Path, name: &str, data: &[u8]) -> Result<(), String> {
    let target = root.join(name);
    if let Some(parent) = target.parent() {
        create_private_directory(parent)?;
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&target)
        .map_err(|problem| {
            if problem.kind() == std::io::ErrorKind::AlreadyExists {
                "The extension contains colliding resource paths.".to_owned()
            } else {
                "The extension could not be copied.".to_owned()
            }
        })?;
    file.write_all(data)
        .map_err(|_| "The extension could not be copied.".to_owned())
}

fn add_resource(names: &mut BTreeMap<String, String>, raw: String) -> Result<(), String> {
    let canonical = ComposingNormalizerBorrowed::new_nfc()
        .normalize(&raw)
        .into_owned();
    match names.insert(canonical, raw) {
        Some(_) => Err("The extension contains equivalent resource paths.".to_owned()),
        None => Ok(()),
    }
}

fn resources(root: &Path, limits: Limits) -> Result<BTreeMap<String, String>, String> {
    let mut names = BTreeMap::new();
    let mut size = 0u64;
    let mut folders = vec![root.to_path_buf()];
    let mut walked = 0usize;
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).map_err(|_| UNREADABLE.to_owned())? {
            let path = entry.map_err(|_| UNREADABLE.to_owned())?.path();
            let found = std::fs::symlink_metadata(&path).map_err(|_| UNREADABLE.to_owned())?;
            if found.file_type().is_symlink() {
                return Err(LINKED.to_owned());
            }
            if found.is_dir() {
                walked += 1;
                if walked > limits.files {
                    return Err(TOO_LARGE.to_owned());
                }
                folders.push(path);
                continue;
            }
            if !found.is_file() {
                return Err(UNSUPPORTED.to_owned());
            }
            size = size.saturating_add(found.len());
            let name = path
                .strip_prefix(root)
                .ok()
                .and_then(Path::to_str)
                .ok_or_else(|| UNSUPPORTED.to_owned())?;
            add_resource(&mut names, name.to_owned())?;
            if names.len() > limits.files || size > limits.bytes {
                return Err(TOO_LARGE.to_owned());
            }
        }
    }
    if !names.contains_key(MANIFEST) {
        return Err("The selected folder has no manifest.json.".to_owned());
    }
    Ok(names)
}

fn fingerprints(
    names: &BTreeMap<String, String>,
    root: &Path,
    limits: Limits,
    mut each: impl FnMut(&str, &[u8]) -> Result<(), String>,
) -> Result<Fingerprints, String> {
    let mut digest = Sha256::new();
    let mut legacy = Sha256::new();
    let mut read = 0u64;
    for (canonical, name) in names {
        let found = std::fs::symlink_metadata(root.join(name)).map_err(|_| MOVED.to_owned())?;
        if !found.is_file() {
            return Err(MOVED.to_owned());
        }
        let own = if name == MANIFEST {
            limits.manifest
        } else {
            limits.bytes
        };
        let data = read_file(root, name, own.min(limits.bytes.saturating_sub(read)))?;
        read += data.len() as u64;
        digest.update(format!("{}:{canonical}:{}:", canonical.len(), data.len()));
        digest.update(&data);
        legacy.update(format!("{}:{name}:{}:", name.len(), data.len()));
        legacy.update(&data);
        each(name, &data)?;
    }
    Ok(Fingerprints {
        current: hex(&digest.finalize()),
        legacy: hex(&legacy.finalize()),
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn open_at(parent: RawFd, name: &[u8], flags: i32) -> Option<OwnedFd> {
    let name = CString::new(name).ok()?;
    let descriptor = unsafe { libc::openat(parent, name.as_ptr(), flags) };
    (descriptor >= 0).then(|| unsafe { OwnedFd::from_raw_fd(descriptor) })
}

fn read_file(root: &Path, name: &str, limit: u64) -> Result<Vec<u8>, String> {
    let parts: Vec<&str> = name.split('/').filter(|part| !part.is_empty()).collect();
    let Some((file, folders)) = parts.split_last() else {
        return Err("The extension contains an invalid path.".to_owned());
    };
    if parts.iter().any(|part| *part == "." || *part == "..") {
        return Err("The extension contains an invalid path.".to_owned());
    }
    let mut parent = open_at(
        libc::AT_FDCWD,
        root.as_os_str().as_encoded_bytes(),
        DIRECTORY_FLAGS,
    )
    .ok_or_else(|| "The extension folder could not be opened safely.".to_owned())?;
    for folder in folders {
        parent = open_at(parent.as_raw_fd(), folder.as_bytes(), DIRECTORY_FLAGS)
            .ok_or_else(|| "The extension contains an unsafe directory.".to_owned())?;
    }
    let opened = File::from(
        open_at(parent.as_raw_fd(), file.as_bytes(), FILE_FLAGS)
            .ok_or_else(|| "An extension file could not be opened safely.".to_owned())?,
    );
    let found = opened
        .metadata()
        .map_err(|_| "An extension file could not be read.".to_owned())?;
    if !found.is_file() || found.len() > limit {
        return Err("An extension file is not regular or exceeds the size limit.".to_owned());
    }
    let mut data = Vec::new();
    opened
        .take(limit.saturating_add(1))
        .read_to_end(&mut data)
        .map_err(|_| "An extension file could not be read.".to_owned())?;
    if data.len() as u64 > limit {
        return Err("The extension changed or exceeds the size limit.".to_owned());
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{PermissionsExt, symlink};

    use super::*;

    const MANIFEST_TEXT: &str = r#"{"manifest_version":3,"name":"Fixture","version":"1"}"#;

    fn fixture() -> (tempfile::TempDir, PathBuf) {
        let root = tempfile::tempdir().expect("scratch");
        let folder = root.path().join("source");
        std::fs::create_dir(&folder).expect("source");
        std::fs::write(folder.join(MANIFEST), MANIFEST_TEXT).expect("manifest");
        (root, folder)
    }

    fn text(path: &Path) -> &str {
        path.to_str().expect("utf8")
    }

    fn pipe(path: &Path) {
        let name = CString::new(path.as_os_str().as_bytes()).expect("name");
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    }

    fn listing(root: &Path) -> Vec<PathBuf> {
        let mut found = Vec::new();
        let mut folders = vec![root.to_path_buf()];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).expect("listed") {
                let path = entry.expect("entry").path();
                if path.is_dir() {
                    folders.push(path.clone());
                }
                found.push(path);
            }
        }
        found.sort();
        found
    }

    #[test]
    fn fingerprints_match_the_old_apps() {
        let (_root, folder) = fixture();
        std::fs::create_dir(folder.join("static")).expect("static");
        for (name, contents) in [
            ("static/\u{1100}\u{1161}.json", "synthetic"),
            ("static.js", "after the folder"),
            ("Z.txt", ""),
            (".hidden", "dot"),
            ("\u{ffe0}.txt", "fullwidth"),
            ("\u{10000}.txt", "astral"),
        ] {
            std::fs::write(folder.join(name), contents).expect("resource");
        }
        let out = _root.path().join("copy");
        let taken = snapshot(text(&folder), &out).expect("a snapshot");
        assert_eq!(
            taken.fingerprint,
            "7603898c3a2d6e7dde6171229ff992d1093a7376de29411fa772e233bdf2ddf5"
        );
        assert_eq!(
            taken.legacy_fingerprint,
            "48e4f81d4fe89bb106a293805b89946b8547386dcd704257c09048e6bbfa8cae"
        );
    }

    #[test]
    fn fingerprints_cover_names_and_contents_and_a_snapshot_survives_source_changes() {
        let (root, folder) = fixture();
        let resource = folder.join("resource.txt");
        std::fs::write(&resource, "first").expect("resource");
        let take =
            |name: &str| snapshot(text(&folder), &root.path().join(name)).expect("a snapshot");
        let first = take("first");
        assert_eq!(take("same").fingerprint, first.fingerprint);
        std::fs::write(&resource, "second").expect("changed");
        let changed = take("changed");
        assert_ne!(changed.fingerprint, first.fingerprint);
        assert_eq!(
            std::fs::read_to_string(first.directory.join("resource.txt")).expect("copy"),
            "first"
        );
        std::fs::rename(&resource, folder.join("renamed.txt")).expect("renamed");
        assert_ne!(take("renamed").fingerprint, changed.fingerprint);
        assert_eq!(
            std::fs::metadata(&first.directory)
                .expect("copy folder")
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
    }

    #[test]
    fn checking_a_package_writes_nothing_and_refuses_changes_links_and_special_files() {
        let (root, folder) = fixture();
        let resource = folder.join("resource.txt");
        std::fs::write(&resource, "first").expect("resource");
        let approved = snapshot(text(&folder), &root.path().join("approved"))
            .expect("a snapshot")
            .fingerprint;
        let before = listing(root.path());
        assert_eq!(unchanged(text(&folder), &approved), Ok(true));
        assert_eq!(listing(root.path()), before);
        std::fs::write(&resource, "other").expect("changed");
        assert_eq!(unchanged(text(&folder), &approved), Ok(false));
        std::fs::write(&resource, "first").expect("restored");
        let added = folder.join(".added");
        std::fs::write(&added, "").expect("added");
        assert_eq!(unchanged(text(&folder), &approved), Ok(false));
        std::fs::remove_file(&added).expect("removed");
        symlink(&resource, &added).expect("link");
        assert_eq!(unchanged(text(&folder), &approved), Err(LINKED.to_owned()));
        std::fs::remove_file(&added).expect("removed");
        pipe(&added);
        assert_eq!(
            unchanged(text(&folder), &approved),
            Err(UNSUPPORTED.to_owned())
        );
        std::fs::remove_file(&added).expect("removed");
        assert_eq!(unchanged(text(&folder), &approved), Ok(true));
        let linked = root.path().join("linked");
        symlink(&folder, &linked).expect("linked root");
        assert!(unchanged(text(&linked), &approved).is_err());
        assert!(unchanged(&format!("{}/", text(&linked)), &approved).is_err());
        std::fs::remove_file(folder.join(MANIFEST)).expect("no manifest");
        assert!(unchanged(text(&folder), &approved).is_err());
    }

    #[test]
    fn a_package_cannot_reach_outside_the_chosen_folder() {
        let (root, folder) = fixture();
        let outside = root.path().join("outside");
        std::fs::create_dir(&outside).expect("outside");
        std::fs::write(outside.join("secret"), "private").expect("secret");
        let link = folder.join("escape");
        for (target, copy) in [
            (outside.join("secret"), "file"),
            (outside.clone(), "folder"),
        ] {
            symlink(&target, &link).expect("link");
            let copy = root.path().join(copy);
            assert_eq!(snapshot(text(&folder), &copy), Err(LINKED.to_owned()));
            assert!(!copy.exists());
            std::fs::remove_file(&link).expect("unlinked");
        }
        symlink(&outside, &link).expect("link");
        for name in ["escape/secret", "../outside/secret", "./manifest.json", ""] {
            assert!(read_file(&folder, name, 1024).is_err(), "{name:?}");
        }
        assert!(read_file(&link, "secret", 1024).is_err());
        assert_eq!(
            read_file(&folder, MANIFEST, 1024).expect("inside"),
            MANIFEST_TEXT.as_bytes()
        );
    }

    #[test]
    fn only_an_absolute_existing_folder_is_a_source() {
        let (root, folder) = fixture();
        for path in ["", "relative/folder", "~/folder", "/nul\0byte"] {
            assert!(source(path).is_err(), "{path:?}");
        }
        assert!(source(text(&folder.join(MANIFEST))).is_err());
        assert!(source(text(&root.path().join("missing"))).is_err());
        let resolved = std::fs::canonicalize(&folder).expect("resolved");
        assert_eq!(source(&format!("{}/./x/..", text(&folder))), Ok(resolved));
    }

    #[test]
    fn korean_names_keep_their_fingerprint_through_filesystem_normalization() {
        let (root, composed) = fixture();
        let decomposed_root = root.path().join("decomposed-root");
        std::fs::create_dir(&decomposed_root).expect("folder");
        let decomposed = decomposed_root.join("source");
        std::fs::create_dir(&decomposed).expect("source");
        std::fs::write(decomposed.join(MANIFEST), MANIFEST_TEXT).expect("manifest");
        let name = "\u{ac00}.0.json.gz";
        let spelled_out = "\u{1100}\u{1161}.0.json.gz";
        for (folder, file) in [(&composed, name), (&decomposed, spelled_out)] {
            std::fs::write(folder.join(file), "synthetic dictionary entry").expect("entry");
            assert!(listing(folder).iter().any(|found| {
                found
                    .file_name()
                    .is_some_and(|n| n.as_bytes() == file.as_bytes())
            }));
        }
        let take = |from: &Path, to: &str| {
            snapshot(text(from), &root.path().join(to)).expect("a snapshot")
        };
        let first = take(&composed, "first");
        let equivalent = take(&decomposed, "equivalent");
        let repeated = take(&first.directory, "repeated");
        assert_eq!(first.fingerprint, equivalent.fingerprint);
        assert_eq!(first.fingerprint, repeated.fingerprint);
        assert_ne!(first.legacy_fingerprint, equivalent.legacy_fingerprint);
        assert_eq!(
            unchanged(text(&decomposed), &equivalent.fingerprint),
            Ok(true)
        );
        assert_eq!(
            unchanged(text(&decomposed), &equivalent.legacy_fingerprint),
            Ok(true)
        );
        assert_eq!(unchanged(text(&decomposed), &"0".repeat(64)), Ok(false));
        assert_eq!(
            std::fs::read_to_string(repeated.directory.join(name)).expect("copy"),
            "synthetic dictionary entry"
        );
    }

    #[test]
    fn equivalent_spellings_of_one_name_are_refused() {
        let mut names = BTreeMap::new();
        add_resource(&mut names, "\u{ac00}.json".to_owned()).expect("first");
        assert!(add_resource(&mut names, "\u{1100}\u{1161}.json".to_owned()).is_err());
    }

    #[test]
    fn special_files_and_oversized_manifests_fail_without_leaving_a_copy() {
        let (root, folder) = fixture();
        let fifo = folder.join("pipe");
        pipe(&fifo);
        assert!(snapshot(text(&folder), &root.path().join("fifo")).is_err());
        std::fs::remove_file(&fifo).expect("removed");
        let manifest = OpenOptions::new()
            .write(true)
            .open(folder.join(MANIFEST))
            .expect("manifest");
        manifest.set_len(LIMITS.manifest + 1).expect("grown");
        let copy = root.path().join("oversize");
        assert!(snapshot(text(&folder), &copy).is_err());
        assert!(!copy.exists());
        manifest.set_len(LIMITS.manifest).expect("shrunk");
        assert!(snapshot(text(&folder), &root.path().join("largest")).is_ok());
    }

    #[test]
    fn packages_over_the_file_or_byte_limits_are_refused() {
        let (root, folder) = fixture();
        std::fs::write(folder.join("a"), [7u8; 100]).expect("a");
        std::fs::write(folder.join("b"), [7u8; 100]).expect("b");
        let size = MANIFEST_TEXT.len() as u64 + 200;
        let limits = |bytes: u64, files: usize| Limits {
            bytes,
            files,
            manifest: 1024,
        };
        let take = |limits: Limits, to: &str| {
            snapshot_within(text(&folder), &root.path().join(to), limits)
        };
        assert!(take(limits(size, 3), "fits").is_ok());
        assert_eq!(
            take(limits(size - 1, 3), "bytes"),
            Err(TOO_LARGE.to_owned())
        );
        assert_eq!(take(limits(size, 2), "files"), Err(TOO_LARGE.to_owned()));
        for name in ["one", "two", "three", "four"] {
            std::fs::create_dir(folder.join(name)).expect("folder");
        }
        assert_eq!(take(limits(size, 3), "folders"), Err(TOO_LARGE.to_owned()));
        assert!(read_file(&folder, "a", 99).is_err());
        assert_eq!(
            read_file(&folder, "a", 100).expect("at the limit").len(),
            100
        );
    }

    #[test]
    fn only_sixty_four_hex_digits_are_a_fingerprint() {
        assert!(is_fingerprint(&"aB3".repeat(22)[..64]));
        for text in [
            String::new(),
            "a".repeat(63),
            "a".repeat(65),
            "g".repeat(64),
        ] {
            assert!(!is_fingerprint(&text), "{text}");
        }
    }
}
