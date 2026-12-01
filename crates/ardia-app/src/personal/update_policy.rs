use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};

use super::{BUNDLE_ID, Info, Launch, PIN_KEY};

pub const CHANNEL_KEY: &str = "ACPersonalUpdateChannel";
const SPARKLE_INSTALLATION: [&str; 2] = ["org.sparkle-project.Sparkle", "Installation"];
const DEEPEST: usize = 4;
const LARGEST_PLIST: u64 = 4 << 20;
const PACKAGES: [&str; 7] = [
    "app",
    "appex",
    "bundle",
    "framework",
    "pkg",
    "plugin",
    "xpc",
];

pub fn channel_defaults_key(info: &Info, standard: &'static str) -> &'static str {
    if info.is_personal() {
        CHANNEL_KEY
    } else {
        standard
    }
}

pub fn feed_override(info: &Info, launch: Launch, requested: Option<String>) -> Option<String> {
    let counts = !info.is_personal() || launch == Launch::Isolated;
    requested.filter(|feed| counts && !feed.is_empty())
}

pub fn pinned_feed(info: &Info) -> Option<&str> {
    info.text("SUFeedURL").filter(|feed| {
        url::Url::parse(feed).is_ok_and(|url| {
            url.scheme() == "https"
                && url.host_str().is_some_and(|host| !host.is_empty())
                && url.username().is_empty()
                && url.password().is_none()
        })
    })
}

pub fn delegate_feed(info: &Info, launch: Launch, requested: Option<String>) -> Option<String> {
    feed_override(info, launch, requested).or_else(|| {
        info.is_personal()
            .then(|| pinned_feed(info).unwrap_or_default().to_owned())
    })
}

pub fn accepts_staged(own: &Info, staged: &Info, signed_like_this_app: bool) -> bool {
    if !own.is_personal() {
        return true;
    }
    signed_like_this_app
        && staged.marked()
        && staged.text("CFBundleIdentifier") == Some(BUNDLE_ID)
        && [PIN_KEY, "SUPublicEDKey", "SUFeedURL"].iter().all(|key| {
            own.text(key)
                .filter(|expected| !expected.is_empty())
                .is_some_and(|expected| staged.text(key) == Some(expected))
        })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Staged {
    pub bundle: PathBuf,
    pub info: Info,
}

#[derive(Debug)]
pub struct Unreadable;

#[derive(PartialEq, Eq)]
enum Folder {
    Present(u64, u64),
    Gone,
    Unreadable,
}

fn absent(problem: &std::io::Error) -> bool {
    matches!(
        problem.raw_os_error(),
        Some(libc::ENOENT) | Some(libc::ENOTDIR)
    )
}

fn folder(path: &Path) -> Folder {
    match std::fs::symlink_metadata(path) {
        Ok(found) if found.is_dir() => Folder::Present(found.dev(), found.ino()),
        Ok(_) => Folder::Unreadable,
        Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => Folder::Gone,
        Err(_) => Folder::Unreadable,
    }
}

fn update_folder(path: &Path, root: &Path) -> Option<PathBuf> {
    match path.strip_prefix(root).ok()?.components().next()? {
        Component::Normal(name) => Some(root.join(name)),
        _ => None,
    }
}

fn unreadable_unless_gone(path: &Path, root: &Path) -> Result<(), Unreadable> {
    let update = update_folder(path, root).ok_or(Unreadable)?;
    match std::fs::symlink_metadata(update) {
        Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => Ok(()),
        _ => Err(Unreadable),
    }
}

enum Plist {
    Data(Vec<u8>),
    Missing,
    Unreadable,
}

fn read_plist(file: &Path) -> Plist {
    let opened = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(file);
    let opened = match opened {
        Ok(opened) => opened,
        Err(problem) if absent(&problem) => return Plist::Missing,
        Err(_) => return Plist::Unreadable,
    };
    if !opened
        .metadata()
        .is_ok_and(|found| found.is_file() && found.len() <= LARGEST_PLIST)
    {
        return Plist::Unreadable;
    }
    let mut data = Vec::new();
    match opened.take(LARGEST_PLIST + 1).read_to_end(&mut data) {
        Ok(_) if data.len() as u64 <= LARGEST_PLIST => Plist::Data(data),
        _ => Plist::Unreadable,
    }
}

fn inspect(bundle: &Path, root: &Path, bundle_id: &str) -> Result<Option<Staged>, Unreadable> {
    let update = update_folder(bundle, root).ok_or(Unreadable)?;
    let before = folder(&update);
    match before {
        Folder::Present(..) => {}
        Folder::Gone => return Ok(None),
        Folder::Unreadable => return Err(Unreadable),
    }
    let data = match read_plist(&bundle.join("Contents/Info.plist")) {
        Plist::Data(data) => data,
        Plist::Missing if folder(bundle) == Folder::Gone => return Ok(None),
        Plist::Missing | Plist::Unreadable => return Err(Unreadable),
    };
    if folder(&update) != before {
        return Err(Unreadable);
    }
    let info = Info::from_plist(&data).ok_or(Unreadable)?;
    if info.text("CFBundleIdentifier") != Some(bundle_id) {
        return Ok(None);
    }
    if info.text("CFBundleVersion").is_none() {
        return Err(Unreadable);
    }
    Ok(Some(Staged {
        bundle: bundle.to_path_buf(),
        info,
    }))
}

fn walk(
    directory: &Path,
    depth: usize,
    root: &Path,
    bundle_id: &str,
    found: &mut Vec<Staged>,
) -> Result<(), Unreadable> {
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(problem) if absent(&problem) => return Ok(()),
        Err(_) => return unreadable_unless_gone(directory, root),
    };
    for entry in entries {
        let path = match entry {
            Ok(entry) => entry.path(),
            Err(problem) if absent(&problem) => continue,
            Err(_) => {
                unreadable_unless_gone(directory, root)?;
                continue;
            }
        };
        if depth > DEEPEST {
            continue;
        }
        let kind = match std::fs::symlink_metadata(&path) {
            Ok(kind) => kind,
            Err(problem) if absent(&problem) => continue,
            Err(_) => {
                unreadable_unless_gone(&path, root)?;
                continue;
            }
        };
        if !kind.is_dir() {
            continue;
        }
        let extension = path.extension().and_then(|extension| extension.to_str());
        if extension == Some("app") {
            found.extend(inspect(&path, root, bundle_id)?);
        }
        if !extension.is_some_and(|extension| PACKAGES.contains(&extension)) {
            walk(&path, depth + 1, root, bundle_id, found)?;
        }
    }
    Ok(())
}

pub fn survey(caches: &Path, bundle_id: &str) -> Result<Vec<Staged>, Unreadable> {
    let mut root = std::fs::canonicalize(caches).unwrap_or_else(|_| caches.to_path_buf());
    for name in [bundle_id].into_iter().chain(SPARKLE_INSTALLATION) {
        root.push(name);
        match std::fs::symlink_metadata(&root) {
            Ok(found) if found.is_dir() => {}
            Err(problem) if absent(&problem) => return Ok(Vec::new()),
            _ => return Err(Unreadable),
        }
    }
    let mut found = Vec::new();
    walk(&root, 1, &root, bundle_id, &mut found)?;
    Ok(found)
}

pub fn staged_copies_accepted(
    own: &Info,
    caches: Option<&Path>,
    bundle_id: Option<&str>,
    signed_like_this_app: &dyn Fn(&Path) -> bool,
) -> bool {
    if !own.is_personal() {
        return true;
    }
    let (Some(caches), Some(bundle_id)) = (caches, bundle_id) else {
        return false;
    };
    survey(caches, bundle_id).is_ok_and(|found| {
        found
            .iter()
            .all(|staged| accepts_staged(own, &staged.info, signed_like_this_app(&staged.bundle)))
    })
}

pub fn release_source(info: &Info) -> Option<(String, String)> {
    let build = info
        .text("CFBundleVersion")
        .filter(|build| !build.is_empty() && build.bytes().all(|b| b.is_ascii_digit()))?;
    let notes = url::Url::parse(info.text("ACReleaseNotesURL")?).ok()?;
    let plain = notes.scheme() == "https"
        && notes.host_str() == Some("github.com")
        && notes.username().is_empty()
        && notes.password().is_none()
        && notes.port().is_none()
        && notes.query().is_none()
        && notes.fragment().is_none();
    let parts: Vec<&str> = notes
        .path()
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    let tag = format!("personal-{build}");
    match parts.as_slice() {
        [owner, repository, "releases", "tag", named] if plain && *named == tag => {
            Some((format!("https://github.com/{owner}/{repository}"), tag))
        }
        _ => None,
    }
}

pub fn staged_updates_accepted() -> bool {
    let caches = std::env::var_os("HOME").map(|home| PathBuf::from(home).join("Library/Caches"));
    staged_copies_accepted(
        Info::main(),
        caches.as_deref(),
        crate::cli::main_bundle_id().as_deref(),
        &super::signing::signed_like_this_app,
    )
}

#[cfg(test)]
mod tests;
