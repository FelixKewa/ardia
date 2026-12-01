mod coordinator;
#[cfg(target_os = "macos")]
mod delegate;
#[cfg(unix)]
pub mod files;
#[cfg(target_os = "macos")]
mod host;
#[cfg(target_os = "macos")]
mod keep_alive;
pub mod layout;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(unix)]
pub mod package;
#[cfg(target_os = "macos")]
mod popup;
#[cfg(unix)]
pub mod records;
#[cfg(not(target_os = "macos"))]
mod stub;
#[cfg(target_os = "macos")]
mod tabs;
mod toolbar;

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::rc::Rc;

use ardia_state::webkit_extensions::{WebKitChange, WebKitExtensionList, WebKitInspection};
use ardia_state::{TabId, WindowId};
#[cfg(target_os = "macos")]
use objc2::rc::Retained;
#[cfg(target_os = "macos")]
use objc2_web_kit::WKWebView;

#[cfg(target_os = "macos")]
pub use keep_alive::{observe_sleep, set_asleep, set_quitting};
#[cfg(target_os = "macos")]
pub use mac::*;
#[cfg(target_os = "macos")]
pub use popup::ShownPopup;
#[cfg(not(target_os = "macos"))]
pub use stub::*;

pub type Task = Pin<Box<dyn Future<Output = ()>>>;
pub type Spawner = Rc<dyn Fn(Task)>;
pub type Changed = Box<dyn FnOnce(Result<WebKitChange, String>)>;
pub type Inspected = Box<dyn FnOnce(Result<WebKitInspection, String>)>;
pub type Listed = Box<dyn FnOnce(WebKitExtensionList)>;
pub type Shown = Box<dyn FnOnce(Result<bool, String>)>;

pub const UNSUPPORTED_SYSTEM: &str = "WebKit extensions require macOS 15.4 or later.";
pub const NO_SUCH_PROFILE: &str =
    "WebKit extensions are available only in an existing regular profile.";
pub const NOT_READY: &str = "WebKit extensions aren't ready yet.";
pub const POPUP_CLOSED: &str = "The extension popup was closed.";

#[derive(Clone)]
pub struct Environment {
    pub data_dir: PathBuf,
    pub test: bool,
    pub background: bool,
    pub spawn: Spawner,
    pub listed: Rc<dyn Fn()>,
    #[cfg(target_os = "macos")]
    pub open_tab: TabOpener,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabRequest {
    pub profile: String,
    pub opener: TabId,
    pub url: String,
    pub background: bool,
}

#[cfg(target_os = "macos")]
pub struct OpenedTab {
    pub web: Retained<WKWebView>,
    pub discard: Box<dyn FnOnce()>,
}

#[cfg(target_os = "macos")]
pub type TabOpener = Rc<dyn Fn(TabRequest) -> Option<OpenedTab>>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub kept_awake: Vec<String>,
    pub tabs: Vec<TabId>,
    pub focused_window: Option<WindowId>,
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
