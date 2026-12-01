use ardia_state::TabId;
use ardia_state::webkit_extensions::{WebKitExtensionList, WebKitExtensionRow, WebKitGrants};

use super::{Changed, Environment, Inspected, Listed, Shown, Snapshot, UNSUPPORTED_SYSTEM};

pub fn available() -> bool {
    false
}

pub fn init(_: Environment) {}

pub fn inspect(_: String, done: Inspected) {
    done(Err(UNSUPPORTED_SYSTEM.to_owned()));
}

pub fn list(_: &str, done: Listed) {
    done(WebKitExtensionList::default());
}

pub fn load(_: &str, _: String, _: String, _: WebKitGrants, done: Changed) {
    done(Err(UNSUPPORTED_SYSTEM.to_owned()));
}

pub fn grant(_: &str, _: &str, _: &WebKitGrants, done: Changed) {
    done(Err(UNSUPPORTED_SYSTEM.to_owned()));
}

pub fn disable(_: &str, _: &str, done: Changed) {
    done(Err(UNSUPPORTED_SYSTEM.to_owned()));
}

pub fn forget_profile(_: &str, done: Box<dyn FnOnce(bool)>) {
    done(true);
}

pub fn when_ready(_: &str, done: Box<dyn FnOnce()>) {
    done();
}

pub fn show(_: &str, _: &str, _: &TabId, done: Shown) {
    done(Err(UNSUPPORTED_SYSTEM.to_owned()));
}

pub fn rows(_: &str) -> Vec<WebKitExtensionRow> {
    Vec::new()
}

pub fn has_hosts() -> bool {
    false
}

pub fn changed(_: &TabId) {}

pub fn snapshot(_: &str) -> Result<Snapshot, String> {
    Err(UNSUPPORTED_SYSTEM.to_owned())
}

pub fn set_quitting(_: bool) {}
