use std::ffi::CString;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, IntoRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use hkdf::Hkdf;
use sha2::Sha256;
use zeroize::Zeroizing;

use super::{KEY_LENGTH, Key};

const MAGIC: &[u8] = b"ArdiaWCK";
const HEADER: &[u8] = b"ArdiaWCK\x01";
const NONCE_LENGTH: usize = 12;
const TAG_LENGTH: usize = 16;
pub const SEALED_LENGTH: usize = HEADER.len() + NONCE_LENGTH + KEY_LENGTH + TAG_LENGTH;
const PURPOSE: &[u8] = b"ardia.webcrypto.master-key.v1";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stored {
    Absent,
    Contents(Vec<u8>),
    Unreadable,
}

#[derive(Clone, PartialEq, Eq)]
pub enum SetAside {
    Moved,
    Opened(Key),
    Failed,
}

impl std::fmt::Debug for SetAside {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SetAside::Moved => out.write_str("Moved"),
            SetAside::Opened(key) => write!(out, "Opened(<{} bytes withheld>)", key.len()),
            SetAside::Failed => out.write_str("Failed"),
        }
    }
}

fn cipher(secret: &[u8]) -> Option<Aes256Gcm> {
    let mut sealing = Zeroizing::new([0u8; 32]);
    Hkdf::<Sha256>::new(None, secret)
        .expand(PURPOSE, sealing.as_mut_slice())
        .ok()?;
    Aes256Gcm::new_from_slice(sealing.as_slice()).ok()
}

pub fn seal(key: &[u8], secret: &[u8]) -> Option<Vec<u8>> {
    if key.len() != KEY_LENGTH || secret.is_empty() {
        return None;
    }
    let mut nonce = [0u8; NONCE_LENGTH];
    security_framework::random::SecRandom::default()
        .copy_bytes(&mut nonce)
        .ok()?;
    let sealed = cipher(secret)?
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: key,
                aad: HEADER,
            },
        )
        .ok()?;
    Some([HEADER, &nonce, &sealed].concat())
}

pub fn is_sealed(contents: &[u8]) -> bool {
    contents.len() == SEALED_LENGTH && contents.starts_with(HEADER)
}

pub fn open(contents: &[u8], secret: &[u8]) -> Option<Key> {
    if secret.is_empty() || !is_sealed(contents) {
        return None;
    }
    let (nonce, sealed) = contents[HEADER.len()..].split_at(NONCE_LENGTH);
    let key = cipher(secret)?
        .decrypt(
            Nonce::from_slice(nonce),
            Payload {
                msg: sealed,
                aad: HEADER,
            },
        )
        .ok()?;
    let key = Zeroizing::new(key);
    (key.len() == KEY_LENGTH).then_some(key)
}

pub fn read(file: &Path) -> Stored {
    let opened = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(file);
    let opened = match opened {
        Ok(opened) => opened,
        Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => return Stored::Absent,
        Err(_) => return Stored::Unreadable,
    };
    if !opened.metadata().is_ok_and(|found| found.is_file()) {
        return Stored::Unreadable;
    }
    let mut contents = Vec::with_capacity(SEALED_LENGTH + 1);
    if opened
        .take(SEALED_LENGTH as u64 + 1)
        .read_to_end(&mut contents)
        .is_err()
    {
        return Stored::Unreadable;
    }
    let from_another_version = contents.len() > MAGIC.len()
        && contents.starts_with(MAGIC)
        && !contents.starts_with(HEADER);
    if from_another_version {
        Stored::Unreadable
    } else {
        Stored::Contents(contents)
    }
}

fn with_suffix(file: &Path, suffix: &str) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

fn rename_exclusively(from: &Path, to: &Path) -> bool {
    let c_path = |path: &Path| CString::new(path.as_os_str().as_bytes()).ok();
    let (Some(from), Some(to)) = (c_path(from), c_path(to)) else {
        return false;
    };
    unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) == 0 }
}

fn flush(descriptor: libc::c_int) -> bool {
    unsafe { libc::fcntl(descriptor, libc::F_FULLFSYNC) == 0 || libc::fsync(descriptor) == 0 }
}

fn write_new(path: &Path, contents: &[u8]) -> bool {
    let opened = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path);
    let Ok(mut opened) = opened else {
        return false;
    };
    let written = opened
        .set_permissions(std::fs::Permissions::from_mode(0o600))
        .and_then(|()| opened.write_all(contents))
        .is_ok()
        && flush(opened.as_raw_fd());
    let closed = unsafe { libc::close(opened.into_raw_fd()) == 0 };
    written && closed
}

pub fn create_in_private_folder(contents: &[u8], file: &Path) -> bool {
    if let Some(folder) = file.parent() {
        let _ = std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(folder);
    }
    create(contents, file)
}

pub fn create(contents: &[u8], file: &Path) -> bool {
    let staged = with_suffix(
        file,
        &format!(".new-{}", uuid::Uuid::new_v4().to_string().to_uppercase()),
    );
    if write_new(&staged, contents) && rename_exclusively(&staged, file) {
        if let Some(folder) = file.parent()
            && let Ok(folder) = std::fs::File::open(folder)
        {
            flush(folder.as_raw_fd());
        }
        return true;
    }
    let _ = std::fs::remove_file(&staged);
    false
}

pub fn set_aside(file: &Path, secret: &[u8]) -> SetAside {
    let milliseconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis());
    let kept = with_suffix(file, &format!(".unreadable-{milliseconds}"));
    if !rename_exclusively(file, &kept) {
        return SetAside::Failed;
    }
    let Stored::Contents(contents) = read(&kept) else {
        return SetAside::Moved;
    };
    let Some(key) = open(&contents, secret) else {
        return SetAside::Moved;
    };
    rename_exclusively(&kept, file);
    SetAside::Opened(key)
}
