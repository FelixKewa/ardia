use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use ardia_state::TabId;
use ardia_state::webkit_extensions::{
    WebKitExtensionList, WebKitExtensionRow, WebKitGrants, WebKitInspection,
};
use ardia_telemetry::Consent;
use futures::future::select;
use objc2::MainThreadMarker;
use objc2::runtime::AnyClass;
use objc2_web_kit::{WKWebView, WKWebViewConfiguration};

use super::host::{Host, describe, resource};
use super::layout::ProfileLayout;
use super::tabs::Webs;
use super::{
    Changed, Environment, Inspected, Listed, NO_SUCH_PROFILE, NOT_READY, Shown, Snapshot,
    UNSUPPORTED_SYSTEM, files, observe_sleep, package, takes_extensions,
};
use crate::webkit::telemetry::note_webkit_count_for;

const LIST_WAIT: Duration = Duration::from_secs(30);
const PAGE_WAIT: Duration = Duration::from_secs(15);

thread_local! {
    static ENVIRONMENT: RefCell<Option<Environment>> = const { RefCell::new(None) };
    static HOSTS: RefCell<HashMap<String, Rc<Host>>> = RefCell::new(HashMap::new());
    static FORGOTTEN: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
}

pub fn available() -> bool {
    AnyClass::get(c"WKWebExtensionController").is_some()
}

pub fn init(environment: Environment) {
    if available() {
        observe_sleep();
    }
    ENVIRONMENT.with(|slot| {
        slot.borrow_mut().get_or_insert(environment);
    });
}

fn hosts() -> Vec<(String, Rc<Host>)> {
    HOSTS.with(|hosts| {
        hosts
            .borrow()
            .iter()
            .map(|(profile, host)| (profile.clone(), host.clone()))
            .collect()
    })
}

fn environment() -> Result<(MainThreadMarker, Environment), String> {
    if !available() {
        return Err(UNSUPPORTED_SYSTEM.to_owned());
    }
    let mtm = MainThreadMarker::new().ok_or(NOT_READY)?;
    let environment = ENVIRONMENT
        .with(|slot| slot.borrow().clone())
        .ok_or(NOT_READY)?;
    Ok((mtm, environment))
}

fn check(profile: &str) -> Result<(), String> {
    if !available() {
        return Err(UNSUPPORTED_SYSTEM.to_owned());
    }
    let forgotten = FORGOTTEN.with(|gone| gone.borrow().contains(profile));
    (takes_extensions(profile) && !forgotten)
        .then_some(())
        .ok_or_else(|| NO_SUCH_PROFILE.to_owned())
}

fn host(profile: &str) -> Result<Rc<Host>, String> {
    check(profile)?;
    if let Some(host) = HOSTS.with(|hosts| hosts.borrow().get(profile).cloned()) {
        return Ok(host);
    }
    let (mtm, environment) = environment()?;
    let host = Host::new(mtm, profile, environment).ok_or(NOT_READY)?;
    HOSTS.with(|hosts| hosts.borrow_mut().insert(profile.to_owned(), host.clone()));
    host.restore();
    Ok(host)
}

fn spawn(task: impl Future<Output = ()> + 'static) -> bool {
    match environment() {
        Ok((_, environment)) => {
            (environment.spawn)(Box::pin(task));
            true
        }
        Err(_) => false,
    }
}

fn counted(
    consent: Option<Consent>,
    success: &'static str,
    failure: Option<&'static str>,
    done: Changed,
) -> Changed {
    Box::new(move |result| {
        match &result {
            Ok(change) => {
                note_webkit_count_for(consent.as_ref(), success);
                if change.pages_reloaded > 0 {
                    note_webkit_count_for(consent.as_ref(), "extensionPageReload");
                }
            }
            Err(_) => {
                if let Some(failure) = failure {
                    note_webkit_count_for(consent.as_ref(), failure);
                }
            }
        }
        done(result)
    })
}

async fn inspected(path: String) -> Result<WebKitInspection, String> {
    let (mtm, _) = environment()?;
    let copy =
        std::env::temp_dir().join(format!("ardia-extension-inspect-{}", uuid::Uuid::new_v4()));
    let _discard = files::Discard(copy.clone());
    let into = copy.clone();
    let snapshot = files::run(move || package::snapshot(&path, &into)).await?;
    let found = resource(mtm, &copy).await?;
    Ok(WebKitInspection {
        path: snapshot.source.to_string_lossy().into_owned(),
        fingerprint: snapshot.fingerprint,
        ..describe(&found)
    })
}

pub fn inspect(path: String, done: Inspected) {
    if let Err(problem) = environment() {
        return done(Err(problem));
    }
    spawn(async move { done(inspected(path).await) });
}

pub fn list(profile: &str, done: Listed) {
    let Ok(host) = host(profile) else {
        return done(WebKitExtensionList {
            available: available(),
            extensions: Vec::new(),
        });
    };
    let ready = host.ready();
    spawn(async move {
        let _ = select(
            Box::pin(ready),
            crate::control_ops::targets::timer(LIST_WAIT),
        )
        .await;
        done(WebKitExtensionList {
            available: true,
            extensions: host.rows(),
        });
    });
}

pub fn load(profile: &str, path: String, fingerprint: String, grants: WebKitGrants, done: Changed) {
    let done = counted(
        crate::counted::token(),
        "extensionLoad",
        Some("extensionLoadFailure"),
        done,
    );
    match host(profile) {
        Ok(host) => {
            spawn(async move { done(host.load(path, fingerprint, grants).await) });
        }
        Err(problem) => done(Err(problem)),
    }
}

pub fn grant(profile: &str, id: &str, grants: &WebKitGrants, done: Changed) {
    let done = counted(crate::counted::token(), "extensionGrant", None, done);
    done(host(profile).and_then(|host| host.grant(id, grants)))
}

pub fn disable(profile: &str, id: &str, done: Changed) {
    let done = counted(crate::counted::token(), "extensionUnload", None, done);
    done(host(profile).and_then(|host| host.disable(id)))
}

pub fn forget_profile(profile: &str, done: Box<dyn FnOnce(bool)>) {
    if !takes_extensions(profile) || !available() {
        return done(true);
    }
    let known = HOSTS.with(|hosts| hosts.borrow().get(profile).cloned());
    let found = match known {
        Some(host) => Ok(Some(host)),
        None => environment().map(|(mtm, environment)| {
            let stored = environment
                .data_dir
                .join(super::records::FOLDER)
                .join(crate::webkit::page::extension_store_id(profile));
            stored
                .exists()
                .then(|| Host::new(mtm, profile, environment))
                .flatten()
        }),
    };
    FORGOTTEN.with(|gone| gone.borrow_mut().insert(profile.to_owned()));
    HOSTS.with(|hosts| hosts.borrow_mut().remove(profile));
    match found {
        Ok(Some(host)) => {
            spawn(async move { done(host.forget().await) });
        }
        Ok(None) => done(true),
        Err(problem) => {
            log::warn!("a deleted profile's extensions weren't removed: {problem}");
            done(false)
        }
    }
}

pub fn when_ready(profile: &str, done: Box<dyn FnOnce()>) {
    let Ok(host) = host(profile) else {
        return done();
    };
    if !host.restoring() {
        return done();
    }
    let ready = host.ready();
    spawn(async move {
        let _ = select(
            Box::pin(ready),
            crate::control_ops::targets::timer(PAGE_WAIT),
        )
        .await;
        done();
    });
}

pub fn configure(configuration: &WKWebViewConfiguration, profile: &str) {
    if let Ok(host) = host(profile) {
        unsafe { configuration.setWebExtensionController(Some(&host.controller)) };
    }
}

pub fn accepts(configuration: &WKWebViewConfiguration, profile: &str, private: bool) -> bool {
    if !available() {
        return true;
    }
    let attached = unsafe { configuration.webExtensionController() };
    if private {
        return attached.is_none();
    }
    match host(profile) {
        Ok(host) => attached.is_some_and(|attached| std::ptr::eq(&*attached, &*host.controller)),
        Err(_) => attached.is_none(),
    }
}

pub fn show(profile: &str, id: &str, tab: &TabId, done: Shown) {
    let consent = crate::counted::token();
    let done: Shown = Box::new(move |result| {
        let name = match &result {
            Ok(_) => "extensionAction",
            Err(_) => "extensionActionFailure",
        };
        note_webkit_count_for(consent.as_ref(), name);
        done(result)
    });
    match host(profile) {
        Ok(host) => host.show(id, tab, done),
        Err(problem) => done(Err(problem)),
    }
}

pub fn rows(profile: &str) -> Vec<WebKitExtensionRow> {
    host(profile).map(|host| host.rows()).unwrap_or_default()
}

pub fn shown_popup(profile: &str) -> Option<super::ShownPopup> {
    host(profile).ok()?.shown_popup()
}

pub fn has_hosts() -> bool {
    HOSTS.with(|hosts| !hosts.borrow().is_empty())
}

pub fn sync(shown: impl Fn(&str) -> (ProfileLayout, Webs)) {
    for (profile, host) in hosts() {
        let (layout, webs) = shown(&profile);
        host.sync(layout, webs);
    }
}

pub fn changed(tab: &TabId) {
    for (_, host) in hosts() {
        host.changed(tab);
    }
}

pub fn closed(web: &WKWebView) {
    for (_, host) in hosts() {
        host.page_gone(web);
        host.closed(web);
    }
}

pub fn wake_kept() {
    for (_, host) in hosts() {
        host.wake_kept();
    }
}

pub fn snapshot(profile: &str) -> Result<Snapshot, String> {
    let host = host(profile)?;
    Ok(Snapshot {
        kept_awake: host.kept_awake(),
        tabs: host
            .open_windows()
            .iter()
            .flat_map(|window| host.tabs_of(window.window_id()))
            .map(|tab| tab.tab().clone())
            .collect(),
        focused_window: host
            .focused_window()
            .map(|window| window.window_id().clone()),
    })
}
