use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::rc::{Rc, Weak};

use ardia_state::webkit_extensions::{
    SUPPORTED_PERMISSIONS, WebKitChange, WebKitExtensionRow, WebKitGrants, WebKitInspection,
    allows, grantable,
};
use base64::Engine;
use block2::RcBlock;
use futures::channel::oneshot;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSImage};
use objc2_core_foundation::CFError;
use objc2_foundation::{
    NSArray, NSDate, NSDictionary, NSError, NSSet, NSSize, NSString, NSURL, NSUUID,
};
use objc2_web_kit::{
    WKWebExtension, WKWebExtensionContext, WKWebExtensionController,
    WKWebExtensionControllerConfiguration, WKWebExtensionDataRecord, WKWebExtensionDataTypeLocal,
    WKWebExtensionDataTypeSynchronized, WKWebExtensionMatchPattern, WKWebViewConfiguration,
};

use super::delegate::{ControllerDelegate, PendingTab};
use super::files::{self, Discard};
use super::keep_alive::KeepAlive;
use super::popup::Popup;
use super::records::{Record, Records, Store};
use super::tabs::{Book, ExtensionTab, current_url};
use super::{Environment, OpenedTab, TabRequest, package};
use crate::webkit::telemetry::note_webkit_count_for;

pub const LOADING: &str = "Still loading. Open this page again in a moment.";
const UNREADABLE: &str = "The extension couldn't be read.";
const BUSY: &str = "Extensions are still loading. Try again shortly.";
const CLOSED: &str = "The profile or extension was closed while loading.";
const CHANGED: &str = "The extension changed after inspection. Inspect it again before loading.";
const TAMPERED: &str =
    "The installed extension package changed. Restore its reviewed package before updating.";
const MISSING: &str = "The extension is not installed in this profile.";
const NOT_LOADED: &str = "Load the extension before changing its permissions.";
const WAITING: &str = "Wait for the extension to finish loading before changing its permissions.";
const UNSAVED: &str = "Extension settings couldn't be saved.";
const STOPPED_UNSAVED: &str = "The extension stopped, but its disabled state could not be saved.";
const REFUSED_GRANTS: &str = "Only declared APIs, exact HTTPS hosts the extension requests, or \
all websites when it asks for them can be granted.";
const ICON_SIDE: u32 = 64;

#[derive(Default)]
struct State {
    gone: bool,
    restoring: bool,
    records: Records,
    contexts: BTreeMap<String, Retained<WKWebExtensionContext>>,
    failures: HashMap<String, Vec<String>>,
    operations: HashMap<String, u64>,
    ran: HashSet<String>,
    waiting: Vec<oneshot::Sender<()>>,
    icons: HashMap<usize, Option<String>>,
}

pub struct Host {
    me: Weak<Host>,
    profile: String,
    environment: Environment,
    pub(super) mtm: MainThreadMarker,
    pub controller: Retained<WKWebExtensionController>,
    files: RefCell<Store>,
    state: RefCell<State>,
    next_operation: Cell<u64>,
    book: RefCell<Book>,
    popup: RefCell<Option<Popup>>,
    popups: Cell<u64>,
    pending: RefCell<Vec<crate::counted::Counted<PendingTab>>>,
    keep_alive: RefCell<KeepAlive>,
    refreshing: Cell<bool>,
    delegate: OnceCell<Retained<ControllerDelegate>>,
}

struct Operation<'a> {
    host: &'a Host,
    path: String,
    token: u64,
}

impl Operation<'_> {
    fn still_wanted(&self) -> Result<(), String> {
        let state = self.host.state.borrow();
        (!state.gone && state.operations.get(&self.path) == Some(&self.token))
            .then_some(())
            .ok_or_else(|| CLOSED.to_owned())
    }
}

impl Drop for Operation<'_> {
    fn drop(&mut self) {
        let mut state = self.host.state.borrow_mut();
        if state.operations.get(&self.path) == Some(&self.token) {
            state.operations.remove(&self.path);
        }
    }
}

fn description_of(error: &NSError) -> String {
    let bridged = unsafe { &*std::ptr::from_ref(error).cast::<CFError>() };
    bridged
        .description()
        .map_or_else(|| UNREADABLE.to_owned(), |text| text.to_string())
}

fn error_text(error: *mut NSError) -> String {
    unsafe { error.as_ref() }.map_or_else(|| UNREADABLE.to_owned(), description_of)
}

fn text_of(path: &Path) -> Result<String, String> {
    path.to_str()
        .map(str::to_owned)
        .ok_or_else(|| "The extension folder's name can't be read.".to_owned())
}

pub async fn resource(
    mtm: MainThreadMarker,
    folder: &Path,
) -> Result<Retained<WKWebExtension>, String> {
    let (answer, reply) = oneshot::channel();
    let answer = Cell::new(Some(answer));
    let carried = crate::counted::carried();
    let block = RcBlock::new(move |found: *mut WKWebExtension, error: *mut NSError| {
        let _counting = carried.enter();
        let result = unsafe { Retained::retain(found) }.ok_or_else(|| error_text(error));
        if let Some(answer) = answer.take() {
            let _ = answer.send(result);
        }
    });
    let url = NSURL::fileURLWithPath_isDirectory(&NSString::from_str(&text_of(folder)?), true);
    unsafe { WKWebExtension::extensionWithResourceBaseURL_completionHandler(&url, &block, mtm) };
    reply.await.unwrap_or_else(|_| Err(UNREADABLE.to_owned()))
}

fn manifest_strings(resource: &WKWebExtension, key: &str) -> Vec<String> {
    let manifest = unsafe { resource.manifest() };
    let Some(value) = manifest.objectForKey(&NSString::from_str(key)) else {
        return Vec::new();
    };
    let Ok(list) = value.downcast::<NSArray>() else {
        return Vec::new();
    };
    list.iter()
        .map(|item: Retained<AnyObject>| {
            item.downcast::<NSString>()
                .ok()
                .map(|text| text.to_string())
        })
        .collect::<Option<Vec<_>>>()
        .unwrap_or_default()
}

pub fn requested_permissions(resource: &WKWebExtension) -> Vec<String> {
    manifest_strings(resource, "permissions")
        .into_iter()
        .chain(manifest_strings(resource, "optional_permissions"))
        .filter(|permission| !permission.contains("://") && permission != "<all_urls>")
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn requested_patterns(resource: &WKWebExtension) -> Vec<Retained<WKWebExtensionMatchPattern>> {
    let (all, optional) = unsafe {
        (
            resource.allRequestedMatchPatterns(),
            resource.optionalPermissionMatchPatterns(),
        )
    };
    all.iter().chain(optional.iter()).collect()
}

pub fn requested_origins(resource: &WKWebExtension) -> Vec<String> {
    requested_patterns(resource)
        .iter()
        .map(|pattern| unsafe { pattern.string() }.to_string())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

pub fn describe(resource: &WKWebExtension) -> WebKitInspection {
    let requested = requested_permissions(resource);
    let mut errors: Vec<String> = unsafe { resource.errors() }
        .iter()
        .map(|error| description_of(&error))
        .collect();
    let unsupported: Vec<&str> = requested
        .iter()
        .map(String::as_str)
        .filter(|permission| !SUPPORTED_PERMISSIONS.contains(permission))
        .collect();
    if !unsupported.is_empty() {
        errors.push(format!(
            "Unsupported permissions: {}",
            unsupported.join(", ")
        ));
    }
    WebKitInspection {
        path: String::new(),
        fingerprint: String::new(),
        name: unsafe { resource.displayName() }
            .map_or_else(|| "Extension".to_owned(), |name| name.to_string()),
        version: unsafe { resource.version() }.map_or_else(String::new, |v| v.to_string()),
        requested_origins: requested_origins(resource),
        requested_permissions: requested,
        supported_permissions: SUPPORTED_PERMISSIONS.map(str::to_owned).to_vec(),
        errors,
    }
}

fn sorted(values: &[String]) -> Vec<String> {
    values
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn png_data_url(image: &NSImage) -> Option<String> {
    let side = f64::from(ICON_SIDE);
    image.setSize(NSSize::new(side, side));
    let tiff = image.TIFFRepresentation()?;
    let bitmap = NSBitmapImageRep::imageRepWithData(&tiff)?;
    let png = unsafe {
        bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    }?;
    bounded_png(&png.to_vec())
}

fn bounded_png(png: &[u8]) -> Option<String> {
    let image = image::load_from_memory(png).ok()?.resize_exact(
        ICON_SIDE,
        ICON_SIDE,
        image::imageops::FilterType::Triangle,
    );
    let mut out = std::io::Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(out.into_inner())
    ))
}

impl Host {
    pub fn new(mtm: MainThreadMarker, profile: &str, environment: Environment) -> Option<Rc<Host>> {
        let store = crate::webkit::page::store_for(profile, false)?;
        let identifier = crate::webkit::page::extension_store_id(profile);
        let uuid = NSUUID::initWithUUIDString(NSUUID::alloc(), &NSString::from_str(&identifier))?;
        let controller = unsafe {
            let configuration =
                WKWebExtensionControllerConfiguration::configurationWithIdentifier(&uuid, mtm);
            configuration.setDefaultWebsiteDataStore(Some(&store));
            let pages = WKWebViewConfiguration::new(mtm);
            pages.setWebsiteDataStore(&store);
            configuration.setWebViewConfiguration(Some(&pages));
            WKWebExtensionController::initWithConfiguration(
                WKWebExtensionController::alloc(mtm),
                &configuration,
            )
        };
        let (files, records) = Store::open(&environment.data_dir, &identifier);
        files.sweep_staging();
        let host = Rc::new_cyclic(|me| Host {
            me: me.clone(),
            profile: profile.to_owned(),
            environment,
            mtm,
            controller,
            files: RefCell::new(files),
            state: RefCell::new(State {
                restoring: true,
                records,
                ..State::default()
            }),
            next_operation: Cell::new(0),
            book: RefCell::default(),
            popup: RefCell::default(),
            popups: Cell::new(0),
            pending: RefCell::default(),
            keep_alive: RefCell::default(),
            refreshing: Cell::new(false),
            delegate: OnceCell::new(),
        });
        let delegate = ControllerDelegate::make(mtm, &host);
        unsafe {
            host.controller
                .setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        }
        let _ = host.delegate.set(delegate);
        Some(host)
    }

    pub fn spawn(&self, task: impl Future<Output = ()> + 'static) {
        (self.environment.spawn)(Box::pin(task));
    }

    pub fn profile(&self) -> &str {
        &self.profile
    }

    pub fn test(&self) -> bool {
        self.environment.test
    }

    pub fn background(&self) -> bool {
        self.environment.background
    }

    pub fn gone(&self) -> bool {
        self.state.borrow().gone
    }

    pub fn book(&self) -> &RefCell<Book> {
        &self.book
    }

    pub fn popup(&self) -> &RefCell<Option<Popup>> {
        &self.popup
    }

    pub fn next_popup(&self) -> u64 {
        self.popups.set(self.popups.get() + 1);
        self.popups.get()
    }

    pub fn pending(&self) -> &RefCell<Vec<crate::counted::Counted<PendingTab>>> {
        &self.pending
    }

    pub fn open_requested(&self, request: TabRequest) -> Option<OpenedTab> {
        (self.environment.open_tab)(request)
    }

    pub fn context(&self, id: &str) -> Option<Retained<WKWebExtensionContext>> {
        self.state.borrow().contexts.get(id).cloned()
    }

    pub fn contexts(&self) -> Vec<Retained<WKWebExtensionContext>> {
        self.state.borrow().contexts.values().cloned().collect()
    }

    pub fn owns(&self, context: &WKWebExtensionContext) -> bool {
        let id = unsafe { context.uniqueIdentifier() }.to_string();
        self.context(&id)
            .is_some_and(|held| std::ptr::eq(&*held, context))
            && !self.gone()
            && unsafe { context.webExtensionController() }
                .is_some_and(|controller| std::ptr::eq(&*controller, &*self.controller))
    }

    pub fn record_of(&self, context: &WKWebExtensionContext) -> Option<Record> {
        if !self.owns(context) {
            return None;
        }
        let id = unsafe { context.uniqueIdentifier() }.to_string();
        self.state.borrow().records.get(&id).cloned()
    }

    pub fn tab_left(&self, tab: &ExtensionTab) {
        if self.popup_open_on(tab) {
            self.dismiss_popup();
        }
    }

    pub fn tab_navigated(&self, tab: &ExtensionTab) {
        if self.popup_open_on(tab) {
            self.dismiss_popup();
        }
    }

    pub fn pages_moved(&self) {
        if self.state.borrow().contexts.is_empty() || self.refreshing.replace(true) {
            return;
        }
        let me = self.me.clone();
        self.spawn(async move {
            if let Some(host) = me.upgrade() {
                host.refreshing.set(false);
                host.refresh_keep_alive();
            }
        });
    }

    fn refresh_keep_alive(&self) {
        let wanted = self
            .contexts()
            .into_iter()
            .filter(|context| self.owns(context) && self.needs_background_awake(context))
            .map(|context| {
                let id = unsafe { context.uniqueIdentifier() }.to_string();
                (id, context)
            })
            .collect();
        let started = self.keep_alive.borrow_mut().keep(wanted);
        for _ in 0..started {
            note_webkit_count_for(crate::counted::token().as_ref(), "extensionKeepAlive");
        }
    }

    fn needs_background_awake(&self, context: &WKWebExtensionContext) -> bool {
        let resource = unsafe { context.webExtension() };
        let sleeps = unsafe {
            resource.hasBackgroundContent() && !resource.hasPersistentBackgroundContent()
        };
        if !sleeps {
            return false;
        }
        let origins = self.granted_origins(context);
        self.adapters()
            .iter()
            .any(|tab| self.runs_content_scripts(context, tab, &origins))
    }

    fn runs_content_scripts(
        &self,
        context: &WKWebExtensionContext,
        tab: &ExtensionTab,
        origins: &[String],
    ) -> bool {
        let Some(web) = tab.web().filter(|_| tab.is_live()) else {
            return false;
        };
        let (Some(url), Some(text)) = (unsafe { web.URL() }, current_url(&web)) else {
            return false;
        };
        let injected = unsafe { context.hasInjectedContentForURL(&url) };
        injected && allows(&text, origins, self.test())
    }

    pub fn wake_kept(&self) {
        self.keep_alive.borrow().wake_all();
    }

    pub fn kept_awake(&self) -> Vec<String> {
        self.keep_alive.borrow().ids()
    }

    fn quiet(&self, context: Option<&WKWebExtensionContext>) {
        self.dismiss_popup();
        self.cancel_pending(context);
        let mut keep_alive = self.keep_alive.borrow_mut();
        match context {
            Some(context) => {
                keep_alive.stop(&unsafe { context.uniqueIdentifier() }.to_string());
            }
            None => keep_alive.stop_all(),
        }
    }

    pub fn restore(self: &Rc<Self>) {
        let saved: Vec<Record> = self
            .state
            .borrow()
            .records
            .values()
            .filter(|record| record.enabled)
            .cloned()
            .collect();
        if saved.is_empty() {
            return self.finish_restore();
        }
        let host = self.clone();
        self.spawn(async move {
            futures::future::join_all(saved.into_iter().map(|record| host.restore_one(record)))
                .await;
            host.finish_restore();
        });
    }

    fn still_enabled(&self, id: &str) -> bool {
        let state = self.state.borrow();
        !state.gone && state.records.get(id).is_some_and(|record| record.enabled)
    }

    async fn restore_one(&self, record: Record) {
        if let Err(problem) = self.restored(&record).await
            && self.still_enabled(&record.id)
        {
            self.state
                .borrow_mut()
                .failures
                .insert(record.id, vec![problem]);
        }
    }

    async fn restored(&self, record: &Record) -> Result<(), String> {
        let folder = self.files.borrow().package(&record.id, &record.fingerprint);
        let path = text_of(&folder)?;
        let approved = record.fingerprint.clone();
        let same = files::run(move || package::unchanged(&path, &approved)).await?;
        if !self.still_enabled(&record.id) {
            return Ok(());
        }
        if !same {
            return Err("The installed extension changed. Inspect and load it again.".to_owned());
        }
        let found = resource(self.mtm, &folder).await?;
        if !self.still_enabled(&record.id) {
            return Ok(());
        }
        self.activate(&found, record)
    }

    fn finish_restore(&self) {
        let waiting = {
            let mut state = self.state.borrow_mut();
            state.restoring = false;
            std::mem::take(&mut state.waiting)
        };
        for waiter in waiting {
            let _ = waiter.send(());
        }
        (self.environment.listed)();
    }

    pub fn restoring(&self) -> bool {
        self.state.borrow().restoring
    }

    pub fn ready(&self) -> impl Future<Output = ()> + use<> {
        let waiting = {
            let mut state = self.state.borrow_mut();
            state.restoring.then(|| {
                let (done, wait) = oneshot::channel();
                state.waiting.push(done);
                wait
            })
        };
        async move {
            if let Some(wait) = waiting {
                let _ = wait.await;
            }
        }
    }

    pub fn rows(&self) -> Vec<WebKitExtensionRow> {
        let ids: Vec<String> = self.state.borrow().records.keys().cloned().collect();
        ids.iter().filter_map(|id| self.row(id)).collect()
    }

    pub fn row(&self, id: &str) -> Option<WebKitExtensionRow> {
        let (record, mut errors, context, restoring) = {
            let state = self.state.borrow();
            (
                state.records.get(id)?.clone(),
                state.failures.get(id).cloned().unwrap_or_default(),
                state.contexts.get(id).cloned(),
                state.restoring,
            )
        };
        match &context {
            Some(context) => errors.extend(
                unsafe { context.errors() }
                    .iter()
                    .map(|error| description_of(&error)),
            ),
            None if restoring && record.enabled && errors.is_empty() => {
                errors.push(LOADING.to_owned());
            }
            None => {}
        }
        let loaded = context
            .as_ref()
            .is_some_and(|context| unsafe { context.isLoaded() });
        let icon = context
            .filter(|_| record.enabled && loaded)
            .and_then(|context| self.icon(&context));
        Some(record.row(loaded, errors, icon))
    }

    fn icon(&self, context: &WKWebExtensionContext) -> Option<String> {
        let resource = unsafe { context.webExtension() };
        let key = Retained::as_ptr(&resource) as usize;
        if let Some(known) = self.state.borrow().icons.get(&key) {
            return known.clone();
        }
        let side = NSSize::new(f64::from(ICON_SIDE), f64::from(ICON_SIDE));
        let found = unsafe {
            resource
                .actionIconForSize(side)
                .or_else(|| resource.iconForSize(side))
        }
        .and_then(|image| png_data_url(&image));
        self.state.borrow_mut().icons.insert(key, found.clone());
        found
    }

    fn forget_icon(&self, context: &WKWebExtensionContext) {
        let resource = unsafe { context.webExtension() };
        let key = Retained::as_ptr(&resource) as usize;
        self.state.borrow_mut().icons.remove(&key);
    }

    fn save(&self, records: Records) -> Result<(), String> {
        if let Err(problem) = self.files.borrow_mut().save(&records) {
            log::warn!("extension settings weren't saved: {problem}");
            return Err(UNSAVED.to_owned());
        }
        self.state.borrow_mut().records = records;
        Ok(())
    }

    fn begin(&self, path: &str) -> Result<Operation<'_>, String> {
        let token = self.next_operation.get() + 1;
        let mut state = self.state.borrow_mut();
        if state.gone {
            return Err(CLOSED.to_owned());
        }
        if state.restoring || state.operations.contains_key(path) {
            return Err(BUSY.to_owned());
        }
        self.next_operation.set(token);
        state.operations.insert(path.to_owned(), token);
        Ok(Operation {
            host: self,
            path: path.to_owned(),
            token,
        })
    }

    fn permits(&self, origin: &str, resource: &WKWebExtension) -> bool {
        if !grantable(origin, &requested_origins(resource), self.test()) {
            return false;
        }
        let Some(asked) = (unsafe {
            WKWebExtensionMatchPattern::matchPatternWithString(
                &NSString::from_str(origin),
                self.mtm,
            )
        }) else {
            return false;
        };
        requested_patterns(resource)
            .iter()
            .any(|wanted| unsafe { wanted.matchesPattern(Some(&asked)) })
    }

    fn validate(&self, grants: &WebKitGrants, resource: &WKWebExtension) -> Result<(), String> {
        let requested = requested_permissions(resource);
        let allowed = grants.permissions.iter().all(|permission| {
            SUPPORTED_PERMISSIONS.contains(&permission.as_str()) && requested.contains(permission)
        }) && grants
            .origins
            .iter()
            .all(|origin| self.permits(origin, resource));
        allowed
            .then_some(())
            .ok_or_else(|| REFUSED_GRANTS.to_owned())
    }

    fn apply_grants(&self, record: &Record, context: &WKWebExtensionContext) {
        let resource = unsafe { context.webExtension() };
        let requested = requested_permissions(&resource);
        let forever = NSDate::distantFuture();
        let permissions: Vec<Retained<NSString>> = record
            .permissions
            .iter()
            .filter(|permission| {
                SUPPORTED_PERMISSIONS.contains(&permission.as_str())
                    && requested.contains(permission)
            })
            .map(|permission| NSString::from_str(permission))
            .collect();
        let patterns: Vec<Retained<WKWebExtensionMatchPattern>> = record
            .origins
            .iter()
            .filter(|origin| self.permits(origin, &resource))
            .filter_map(|origin| unsafe {
                WKWebExtensionMatchPattern::matchPatternWithString(
                    &NSString::from_str(origin),
                    self.mtm,
                )
            })
            .collect();
        let keys: Vec<&NSString> = permissions.iter().map(|permission| &**permission).collect();
        let dates = vec![&*forever; keys.len()];
        let pattern_keys: Vec<&WKWebExtensionMatchPattern> =
            patterns.iter().map(|pattern| &**pattern).collect();
        let pattern_dates = vec![&*forever; pattern_keys.len()];
        unsafe {
            context.setGrantedPermissions(&NSDictionary::from_slices(&keys, &dates));
            context.setGrantedPermissionMatchPatterns(&NSDictionary::from_slices(
                &pattern_keys,
                &pattern_dates,
            ));
        }
    }

    fn activate(&self, resource: &WKWebExtension, record: &Record) -> Result<(), String> {
        let base = NSURL::URLWithString(&NSString::from_str(&format!(
            "webkit-extension://{}/",
            record.id
        )))
        .ok_or_else(|| "The extension couldn't be given an address.".to_owned())?;
        let context = unsafe {
            let context = WKWebExtensionContext::initForExtension(
                WKWebExtensionContext::alloc(self.mtm),
                resource,
            );
            context.setUniqueIdentifier(&NSString::from_str(&record.id));
            context.setBaseURL(&base);
            context.setHasAccessToPrivateData(false);
            context.setInspectable(self.test());
            context
        };
        self.apply_grants(record, &context);
        self.state
            .borrow_mut()
            .contexts
            .insert(record.id.clone(), context.clone());
        if let Err(error) = unsafe { self.controller.loadExtensionContext_error(&context) } {
            self.state.borrow_mut().contexts.remove(&record.id);
            return Err(description_of(&error));
        }
        self.state.borrow_mut().ran.insert(record.id.clone());
        self.pages_moved();
        (self.environment.listed)();
        Ok(())
    }

    fn unload(&self, context: &WKWebExtensionContext) -> Result<(), String> {
        unsafe { self.controller.unloadExtensionContext_error(context) }
            .map_err(|error| description_of(&error))?;
        self.forget_icon(context);
        (self.environment.listed)();
        Ok(())
    }

    fn put_back(&self, id: &str, prior: Option<Retained<WKWebExtensionContext>>) {
        let replacement = self.state.borrow_mut().contexts.remove(id);
        if let Some(replacement) = replacement
            && let Err(problem) = self.unload(&replacement)
        {
            log::warn!("a refused extension update stayed loaded: {problem}");
        }
        let Some(prior) = prior else {
            return;
        };
        self.state
            .borrow_mut()
            .contexts
            .insert(id.to_owned(), prior.clone());
        if let Err(error) = unsafe { self.controller.loadExtensionContext_error(&prior) } {
            log::warn!(
                "the previous extension couldn't be restored: {}",
                description_of(&error)
            );
            self.state.borrow_mut().contexts.remove(id);
        }
        self.pages_moved();
    }

    pub async fn load(
        self: Rc<Self>,
        path: String,
        fingerprint: String,
        grants: WebKitGrants,
    ) -> Result<WebKitChange, String> {
        if !package::is_fingerprint(&fingerprint) {
            return Err("Inspect and approve the extension before loading it.".to_owned());
        }
        let canonical = text_of(&package::source(&path)?)?;
        let operation = self.begin(&canonical)?;
        let existing = self
            .state
            .borrow()
            .records
            .values()
            .find(|record| record.path == canonical)
            .cloned();
        let id = existing.as_ref().map_or_else(
            || uuid::Uuid::new_v4().to_string(),
            |record| record.id.clone(),
        );
        let (staging, destination, previous) = {
            let files = self.files.borrow();
            (
                files.staging(&uuid::Uuid::new_v4().to_string()),
                files.package(&id, &fingerprint),
                existing.as_ref().map(|record| {
                    (
                        files.package(&record.id, &record.fingerprint),
                        record.fingerprint.clone(),
                    )
                }),
            )
        };
        let _discard = Discard(staging.clone());
        files::run(approved_copy(
            canonical.clone(),
            staging.clone(),
            destination.clone(),
            fingerprint.clone(),
            previous,
        ))
        .await?;
        operation.still_wanted()?;
        let staged = resource(self.mtm, &staging).await?;
        operation.still_wanted()?;
        self.validate(&grants, &staged)?;
        let found = describe(&staged);
        let record = Record {
            id: id.clone(),
            path: canonical,
            fingerprint,
            name: found.name,
            version: found.version,
            enabled: true,
            permissions: sorted(&grants.permissions),
            origins: sorted(&grants.origins),
            requested_permissions: found.requested_permissions,
            requested_origins: found.requested_origins,
        };
        if !destination.exists() {
            install(&staging, &destination)?;
        }
        let installed = resource(self.mtm, &destination).await?;
        operation.still_wanted()?;
        let (prior, replacing, mut touched) = {
            let state = self.state.borrow();
            (
                state.contexts.get(&id).cloned(),
                state.ran.contains(&id),
                state
                    .records
                    .get(&id)
                    .map(|record| record.origins.clone())
                    .unwrap_or_default(),
            )
        };
        if let Some(prior) = &prior {
            self.quiet(Some(prior));
            self.unload(prior)?;
        }
        let mut updated = self.state.borrow().records.clone();
        updated.insert(id.clone(), record.clone());
        if let Err(problem) = self
            .activate(&installed, &record)
            .and_then(|()| self.save(updated))
        {
            self.put_back(&id, prior);
            return Err(problem);
        }
        self.state
            .borrow_mut()
            .failures
            .insert(id.clone(), found.errors);
        touched.extend(record.origins);
        let pages_reloaded = if replacing {
            self.reload_pages(&id, &touched)
        } else {
            0
        };
        Ok(WebKitChange {
            row: self.row(&id).ok_or_else(|| CLOSED.to_owned())?,
            pages_reloaded,
        })
    }

    pub fn grant(&self, id: &str, grants: &WebKitGrants) -> Result<WebKitChange, String> {
        let (context, record) = {
            let state = self.state.borrow();
            if state.gone {
                return Err(NOT_LOADED.to_owned());
            }
            let context = state.contexts.get(id).cloned();
            let record = state.records.get(id).cloned();
            let (Some(context), Some(record)) = (context, record) else {
                return Err(NOT_LOADED.to_owned());
            };
            if state.restoring || state.operations.contains_key(&record.path) {
                return Err(WAITING.to_owned());
            }
            (context, record)
        };
        let resource = unsafe { context.webExtension() };
        self.validate(grants, &resource)?;
        let mut touched = record.origins.clone();
        let record = Record {
            permissions: sorted(&grants.permissions),
            origins: sorted(&grants.origins),
            ..record
        };
        let mut updated = self.state.borrow().records.clone();
        updated.insert(id.to_owned(), record.clone());
        self.quiet(Some(&context));
        for tab in self.adapters() {
            unsafe { context.clearUserGestureInTab(ProtocolObject::from_ref(&*tab)) };
        }
        self.unload(&context)?;
        self.state.borrow_mut().contexts.remove(id);
        if let Err(problem) = self
            .activate(&resource, &record)
            .and_then(|()| self.save(updated))
        {
            self.put_back(id, Some(context));
            return Err(problem);
        }
        touched.extend(record.origins);
        let pages_reloaded = self.reload_pages(id, &touched);
        Ok(WebKitChange {
            row: self.row(id).ok_or_else(|| NOT_LOADED.to_owned())?,
            pages_reloaded,
        })
    }

    pub fn disable(&self, id: &str) -> Result<WebKitChange, String> {
        let (record, context) = {
            let mut state = self.state.borrow_mut();
            let record = state.records.get(id).cloned().ok_or(MISSING)?;
            state.operations.remove(&record.path);
            (record, state.contexts.get(id).cloned())
        };
        if let Some(context) = context {
            self.quiet(Some(&context));
            self.unload(&context)?;
            self.state.borrow_mut().contexts.remove(id);
        }
        let mut updated = self.state.borrow().records.clone();
        updated.insert(
            id.to_owned(),
            Record {
                enabled: false,
                ..record
            },
        );
        if let Err(problem) = self.save(updated) {
            self.state
                .borrow_mut()
                .failures
                .insert(id.to_owned(), vec![STOPPED_UNSAVED.to_owned()]);
            return Err(problem);
        }
        Ok(WebKitChange {
            row: self.row(id).ok_or(MISSING)?,
            pages_reloaded: 0,
        })
    }

    fn reload_pages(&self, id: &str, origins: &[String]) -> u32 {
        let Some(context) = self.context(id) else {
            return 0;
        };
        let stale: Vec<_> = self
            .adapters()
            .into_iter()
            .filter(|tab| self.runs_content_scripts(&context, tab, origins))
            .collect();
        for tab in &stale {
            if crate::webkit::page::has(tab.tab()) {
                crate::webkit::page::reload(tab.tab(), false);
            } else if let Some(web) = tab.web() {
                unsafe { web.reload() };
            }
        }
        u32::try_from(stale.len()).unwrap_or(u32::MAX)
    }

    pub async fn forget(self: Rc<Self>) -> bool {
        self.quiet(None);
        let contexts = {
            let mut state = self.state.borrow_mut();
            state.gone = true;
            state.operations.clear();
            state.icons.clear();
            std::mem::take(&mut state.contexts)
        };
        for context in contexts.values() {
            if let Err(problem) = self.unload(context) {
                log::warn!("a forgotten profile's extension stayed loaded: {problem}");
            }
        }
        *self.book.borrow_mut() = Book::default();
        unsafe { self.controller.setDelegate(None) };
        self.finish_restore();
        let cleared = self.clear_data().await;
        let directory = self.files.borrow().directory().to_path_buf();
        let removed = files::run(move || match std::fs::remove_dir_all(&directory) {
            Err(problem) if problem.kind() != std::io::ErrorKind::NotFound => {
                Err(problem.to_string())
            }
            _ => Ok(()),
        })
        .await;
        if let Err(problem) = &removed {
            log::warn!("a deleted profile's extensions stayed on disk: {problem}");
        }
        cleared && removed.is_ok()
    }

    async fn clear_data(&self) -> bool {
        let types = stored_data_types();
        let (answer, found) = oneshot::channel();
        let answer = Cell::new(Some(answer));
        let carried = crate::counted::carried();
        let fetched = RcBlock::new(move |records: NonNull<NSArray<WKWebExtensionDataRecord>>| {
            let _counting = carried.enter();
            let records = unsafe { Retained::retain(records.as_ptr()) };
            if let Some(answer) = answer.take() {
                let _ = answer.send(records);
            }
        });
        unsafe {
            self.controller
                .fetchDataRecordsOfTypes_completionHandler(&types, &fetched);
        }
        let Ok(Some(records)) = found.await else {
            return false;
        };
        let (answer, removed) = oneshot::channel();
        let answer = Cell::new(Some(answer));
        let carried = crate::counted::carried();
        let done = RcBlock::new(move || {
            let _counting = carried.enter();
            if let Some(answer) = answer.take() {
                let _ = answer.send(());
            }
        });
        unsafe {
            self.controller
                .removeDataOfTypes_fromDataRecords_completionHandler(&types, &records, &done);
        }
        let removed = removed.await.is_ok();
        let problems: Vec<String> = records
            .iter()
            .flat_map(|record| {
                let problems = unsafe { record.errors() };
                problems
                    .iter()
                    .map(|problem| description_of(&problem))
                    .collect::<Vec<_>>()
            })
            .collect();
        if !problems.is_empty() {
            log::warn!(
                "extension data wasn't fully removed: {}",
                problems.join("; ")
            );
        }
        removed && problems.is_empty()
    }
}

fn stored_data_types() -> Retained<NSSet<NSString>> {
    let stored: Vec<&NSString> = unsafe {
        [
            WKWebExtensionDataTypeLocal,
            WKWebExtensionDataTypeSynchronized,
        ]
    }
    .into_iter()
    .flatten()
    .collect();
    NSSet::from_slice(&stored)
}

fn approved_copy(
    source: String,
    staging: PathBuf,
    destination: PathBuf,
    fingerprint: String,
    previous: Option<(PathBuf, String)>,
) -> impl FnOnce() -> Result<(), String> + Send + 'static {
    move || {
        let copied = package::snapshot(&source, &staging)?;
        if copied.fingerprint != fingerprint {
            return Err(CHANGED.to_owned());
        }
        let mut installed: Vec<(PathBuf, String)> = previous.into_iter().collect();
        if destination.exists() && installed.iter().all(|(path, _)| *path != destination) {
            installed.push((destination, fingerprint));
        }
        for (folder, approved) in installed {
            if !package::unchanged(&text_of(&folder)?, &approved)? {
                return Err(TAMPERED.to_owned());
            }
        }
        Ok(())
    }
}

fn install(staging: &Path, destination: &Path) -> Result<(), String> {
    let failed = |problem: std::io::Error| {
        log::warn!("an extension couldn't be installed: {problem}");
        "The extension couldn't be installed.".to_owned()
    };
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent).map_err(failed)?;
    }
    std::fs::rename(staging, destination).map_err(failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch() -> (tempfile::TempDir, String) {
        let root = tempfile::tempdir().expect("scratch");
        let source = root.path().join("source");
        std::fs::create_dir(&source).expect("source");
        std::fs::write(
            source.join("manifest.json"),
            r#"{"manifest_version":3,"name":"Fixture","version":"1"}"#,
        )
        .expect("manifest");
        let source = text_of(&source).expect("utf8");
        (root, source)
    }

    fn fingerprint(source: &str, root: &Path) -> String {
        package::snapshot(source, &root.join("measure"))
            .expect("a snapshot")
            .fingerprint
    }

    #[test]
    fn only_the_inspected_bytes_are_copied_for_loading() {
        let (root, source) = scratch();
        let approved = fingerprint(&source, root.path());
        let destination = root.path().join("installed");
        let copy = |staging: &str, fingerprint: &str, previous| {
            approved_copy(
                source.clone(),
                root.path().join(staging),
                destination.clone(),
                fingerprint.to_owned(),
                previous,
            )()
        };
        assert_eq!(copy("one", &approved, None), Ok(()));
        assert_eq!(copy("two", &"0".repeat(64), None), Err(CHANGED.to_owned()));
        install(&root.path().join("one"), &destination).expect("installed");
        let previous = Some((destination.clone(), approved.clone()));
        assert_eq!(copy("three", &approved, previous.clone()), Ok(()));
        std::fs::write(destination.join("added.js"), "tampered").expect("tampered");
        assert_eq!(copy("four", &approved, previous), Err(TAMPERED.to_owned()));
        assert_eq!(copy("five", &approved, None), Err(TAMPERED.to_owned()));
    }

    #[test]
    fn icons_are_sixty_four_pixel_png_data_urls() {
        let mut large = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(300, 120, image::Rgba([10, 20, 30, 255]))
            .write_to(&mut large, image::ImageFormat::Png)
            .expect("png");
        let url = bounded_png(&large.into_inner()).expect("an icon");
        let encoded = url
            .strip_prefix("data:image/png;base64,")
            .expect("a data url");
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .expect("base64");
        let image = image::load_from_memory(&bytes).expect("png");
        assert_eq!((image.width(), image.height()), (64, 64));
        assert_eq!(bounded_png(b"not an image"), None);
    }

    #[test]
    fn saved_grants_are_stored_once_each_in_order() {
        let repeated = ["tabs", "storage", "tabs"].map(str::to_owned).to_vec();
        assert_eq!(sorted(&repeated), ["storage", "tabs"]);
    }
}
