use std::cell::Cell;

use super::Updater;
#[cfg(target_os = "macos")]
pub(super) use system::delegate_feed;
pub(super) use system::{allowed_feed, bundle_feed, channel_key};

const STAGED_BLOCKED_TITLE: &str = "A previous Ardia update is still pending";
const STAGED_BLOCKED_DETAIL: &str = "This copy will not resume an update from another build. Complete the Ardia Personal replacement and remove the previous staged update before checking again.";
const STAGED_BLOCKED: &str = "Ardia Personal: updates are paused because an existing staged update does not match this installation.";
const STAGED_BLOCKS_CHECK: &str =
    "Ardia Personal: a staged update from another build is blocking this update check.";

thread_local! {
    static STAGED_UPDATE_REFUSED: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn version_name(version: &str) -> Option<String> {
    system::personal_build().then(|| personal_name(version))
}

fn personal_name(version: &str) -> String {
    let numbered = version
        .rsplit_once("-nightly.")
        .filter(|(_, number)| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()));
    match numbered {
        Some((base, number)) => format!("{base} Personal {number}"),
        None => format!("{version} Personal"),
    }
}

pub(super) fn staged_updates_allow_start() -> bool {
    let refused = !system::staged_updates_accepted();
    STAGED_UPDATE_REFUSED.set(refused);
    if refused {
        log::warn!("{STAGED_BLOCKED}");
    }
    !refused
}

impl Updater {
    pub(super) fn staged_updates_block_the_check(&mut self) -> bool {
        if STAGED_UPDATE_REFUSED.get() {
            self.start_sparkle();
        }
        if !STAGED_UPDATE_REFUSED.get() {
            return false;
        }
        if self.background {
            log::info!("{STAGED_BLOCKS_CHECK}");
        } else {
            system::show_staged_blocked();
        }
        true
    }
}

#[cfg(target_os = "macos")]
mod system {
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;

    use crate::personal::{self, Info, update_policy};

    pub fn personal_build() -> bool {
        Info::main().is_personal()
    }

    pub fn channel_key() -> &'static str {
        update_policy::channel_defaults_key(Info::main(), crate::updater::CHANNEL_DEFAULTS_KEY)
    }

    pub fn allowed_feed(requested: String) -> Option<String> {
        update_policy::feed_override(Info::main(), personal::current(), Some(requested))
    }

    pub fn delegate_feed(requested: Option<String>) -> Option<String> {
        update_policy::delegate_feed(Info::main(), personal::current(), requested)
    }

    pub fn bundle_feed(info: &dyn Fn(&str) -> Option<String>) -> Option<String> {
        let own = Info::main();
        if own.is_personal() {
            return update_policy::pinned_feed(own).map(str::to_owned);
        }
        info("SUFeedURL")
    }

    pub fn staged_updates_accepted() -> bool {
        update_policy::staged_updates_accepted()
    }

    pub fn show_staged_blocked() {
        show_alert(super::STAGED_BLOCKED_TITLE, super::STAGED_BLOCKED_DETAIL);
    }

    fn show_alert(title: &str, detail: &str) {
        let alert: Option<Retained<AnyObject>> = unsafe { msg_send![class!(NSAlert), new] };
        let Some(alert) = alert else {
            return;
        };
        let title = NSString::from_str(title);
        let detail = NSString::from_str(detail);
        let ok = NSString::from_str("OK");
        unsafe {
            let _: () = msg_send![&*alert, setMessageText: &*title];
            let _: () = msg_send![&*alert, setInformativeText: &*detail];
            let _: Option<Retained<AnyObject>> = msg_send![&*alert, addButtonWithTitle: &*ok];
            let app: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
            let key: Option<Retained<AnyObject>> = msg_send![&*app, keyWindow];
            let sheet: Option<Retained<AnyObject>> = match &key {
                Some(window) => msg_send![&**window, attachedSheet],
                None => None,
            };
            match (key, sheet) {
                (Some(window), None) => {
                    let _: () = msg_send![&*alert, beginSheetModalForWindow: &*window, completionHandler: std::ptr::null::<AnyObject>()];
                }
                _ => {
                    let _: isize = msg_send![&*alert, runModal];
                }
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod system {
    pub fn personal_build() -> bool {
        false
    }

    pub fn channel_key() -> &'static str {
        crate::updater::CHANNEL_DEFAULTS_KEY
    }

    pub fn allowed_feed(requested: String) -> Option<String> {
        Some(requested)
    }

    pub fn bundle_feed(info: &dyn Fn(&str) -> Option<String>) -> Option<String> {
        info("SUFeedURL")
    }

    pub fn staged_updates_accepted() -> bool {
        true
    }

    pub fn show_staged_blocked() {}
}

#[cfg(test)]
mod tests {
    use super::personal_name;

    #[test]
    fn a_personal_build_names_its_own_versions() {
        for (raw, shown) in [
            ("0.2.49-nightly.1007", "0.2.49 Personal 1007"),
            ("0.2.49", "0.2.49 Personal"),
            ("0.2.49-nightly.x", "0.2.49-nightly.x Personal"),
        ] {
            assert_eq!(personal_name(raw), shown);
        }
    }
}
