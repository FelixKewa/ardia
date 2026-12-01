use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

use super::{BUNDLE_ID, LEGACY_BUNDLE_ID};

const LIVE_FOLDERS: [&str; 3] = [BUNDLE_ID, LEGACY_BUNDLE_ID, "Ardia"];

fn canonical(path: &Path) -> Option<PathBuf> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(path)
    };
    let mut resolved = PathBuf::from("/");
    for component in absolute.components() {
        match component {
            Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
            Component::ParentDir => {
                resolved.pop();
            }
            Component::Normal(name) => {
                let next = resolved.join(name);
                match std::fs::canonicalize(&next) {
                    Ok(found) => resolved = found,
                    Err(problem) if problem.kind() == std::io::ErrorKind::NotFound => {
                        match std::fs::symlink_metadata(&next) {
                            Err(missing) if missing.kind() == std::io::ErrorKind::NotFound => {
                                resolved = next;
                            }
                            _ => return None,
                        }
                    }
                    Err(_) => return None,
                }
            }
        }
    }
    Some(resolved)
}

fn within(path: &Path, root: &Path) -> bool {
    let lower = |path: &Path| path.to_string_lossy().to_lowercase();
    let (inner, outer) = (lower(path), lower(root));
    if inner == outer || outer == "/" || inner.starts_with(&format!("{outer}/")) {
        return true;
    }
    let Ok(root) = std::fs::metadata(root) else {
        return false;
    };
    path.ancestors().any(|ancestor| {
        std::fs::metadata(ancestor)
            .is_ok_and(|found| found.dev() == root.dev() && found.ino() == root.ino())
    })
}

pub fn safe_scratch(path: &Path, home: &Path) -> bool {
    let (Some(scratch), Some(engine)) = (canonical(path), canonical(&path.join("Chromium"))) else {
        return false;
    };
    let support = home.join("Library/Application Support");
    LIVE_FOLDERS.iter().all(|name| {
        canonical(&support.join(name)).is_some_and(|live| {
            [&scratch, &engine]
                .iter()
                .all(|ours| !within(ours, &live) && !within(&live, ours))
        })
    })
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    #[test]
    fn a_scratch_folder_must_stay_clear_of_every_live_folder() {
        let root = tempfile::tempdir().expect("root");
        let home = root.path().join("home");
        let support = home.join("Library/Application Support");
        for name in LIVE_FOLDERS {
            std::fs::create_dir_all(support.join(name)).expect("live");
        }
        let clear = root.path().join("clear");
        assert!(safe_scratch(&clear, &home));
        for live in LIVE_FOLDERS {
            let live = support.join(live);
            assert!(!safe_scratch(&live, &home), "{live:?}");
            assert!(!safe_scratch(&live.join("below"), &home), "{live:?}");
        }
        assert!(!safe_scratch(&support, &home), "a parent of live data");
        assert!(!safe_scratch(&home, &home));
        assert!(!safe_scratch(Path::new("/"), &home));
        assert!(!safe_scratch(
            &support.join("COM.ARDIA.BROWSER/below"),
            &home
        ));
        assert!(!safe_scratch(
            &clear.join("../home/Library/Application Support/Ardia"),
            &home
        ));
    }

    #[test]
    fn links_into_live_data_and_dangling_links_are_refused() {
        let root = tempfile::tempdir().expect("root");
        let home = root.path().join("home");
        let live = home.join("Library/Application Support/com.ardia.browser");
        std::fs::create_dir_all(&live).expect("live");
        let direct = root.path().join("direct");
        symlink(&live, &direct).expect("link");
        assert!(!safe_scratch(&direct, &home));
        assert!(!safe_scratch(&direct.join("below"), &home));
        let engine = root.path().join("engine");
        std::fs::create_dir(&engine).expect("scratch");
        symlink(&live, engine.join("Chromium")).expect("engine link");
        assert!(!safe_scratch(&engine, &home), "its engine folder is live");
        let dangling = root.path().join("dangling");
        symlink(root.path().join("nowhere"), &dangling).expect("dangling");
        assert!(!safe_scratch(&dangling, &home));
    }
}
