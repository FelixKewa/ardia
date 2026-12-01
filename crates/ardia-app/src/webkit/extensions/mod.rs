mod coordinator;
#[cfg(unix)]
pub mod files;
#[cfg(target_os = "macos")]
mod host;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(unix)]
pub mod package;
#[cfg(unix)]
pub mod records;
#[cfg(not(target_os = "macos"))]
mod stub;

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::rc::Rc;

use ardia_state::webkit_extensions::{WebKitChange, WebKitExtensionList, WebKitInspection};

#[cfg(target_os = "macos")]
pub use mac::*;
#[cfg(not(target_os = "macos"))]
pub use stub::*;

pub type Task = Pin<Box<dyn Future<Output = ()>>>;
pub type Spawner = Rc<dyn Fn(Task)>;
pub type Changed = Box<dyn FnOnce(Result<WebKitChange, String>)>;
pub type Inspected = Box<dyn FnOnce(Result<WebKitInspection, String>)>;
pub type Listed = Box<dyn FnOnce(WebKitExtensionList)>;

pub const UNSUPPORTED_SYSTEM: &str = "WebKit extensions require macOS 15.4 or later.";
pub const NO_SUCH_PROFILE: &str =
    "WebKit extensions are available only in an existing regular profile.";
pub const NOT_READY: &str = "WebKit extensions aren't ready yet.";

#[derive(Clone)]
pub struct Environment {
    pub data_dir: PathBuf,
    pub test: bool,
    pub spawn: Spawner,
}

pub fn takes_extensions(profile: &str) -> bool {
    !profile.starts_with(ardia_state::ids::INCOGNITO_PREFIX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_private_profile_never_takes_extensions() {
        for profile in ["", "p-work", "default"] {
            assert!(takes_extensions(profile), "{profile}");
        }
        for profile in ["incognito:w-1@", "incognito:w-1@p-work", "incognito:"] {
            assert!(!takes_extensions(profile), "{profile}");
        }
    }
}
