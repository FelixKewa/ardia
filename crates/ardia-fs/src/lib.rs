#[cfg(unix)]
pub mod beneath;
#[cfg(windows)]
#[path = "beneath_windows.rs"]
pub mod beneath;
#[cfg(not(any(unix, windows)))]
#[path = "beneath_unsupported.rs"]
pub mod beneath;
pub mod file_coordination;
pub mod fs_modes;
pub mod opened_file;
#[cfg(unix)]
pub mod posix;
#[cfg(any(test, feature = "test-hooks"))]
pub mod sparse_files;
#[cfg(windows)]
pub mod windows_identity;
