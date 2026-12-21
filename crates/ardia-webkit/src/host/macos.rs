use std::sync::Arc;

use ardia_state::TabId;

pub trait PageHost: Send + Sync {
    fn capture(&self, profile: String, origin: String, id: u64);
    fn can_go_back(&self, tab: &TabId) -> bool;
    fn search_engine(&self) -> (String, String);
    fn load_answers(&self, profile: String, origin: String, done: Box<dyn FnOnce() + Send>);
    fn load_policy(&self, profile: String, origin: String, done: Box<dyn FnOnce() + Send>);
    fn display(&self, tab: TabId, origin: String, frame_origin: String);
    fn drop_capture(&self, tab: TabId, ids: Vec<String>);
}

pub trait Host: Sync {
    fn coordinator(&self) -> Option<Arc<dyn PageHost>>;
    fn native(&self) -> &dyn NativeHost;
}

pub(crate) fn current() -> Option<&'static dyn NativeHost> {
    Some(crate::host::installed()?.native())
}

pub type RegisterWorker =
    Box<dyn FnOnce(&crate::notification_workers::WorkerNote, &str) -> Option<String>>;

pub type KeyCompletion = block2::DynBlock<dyn Fn(*mut objc2_foundation::NSData)>;

pub trait NativeHost {
    fn store_identifier(&self, profile: &str) -> Option<[u8; 16]>;
    fn private_store_created(&self, store: &objc2_web_kit::WKWebsiteDataStore);
    fn configuring(&self, config: &objc2_web_kit::WKWebViewConfiguration, profile: &str);
    fn when_profile_ready(&self, profile: &str, load: Box<dyn FnOnce()>);
    fn accepts(
        &self,
        config: &objc2_web_kit::WKWebViewConfiguration,
        profile: &str,
        private: bool,
    ) -> bool;
    fn page_closed(&self, web: &objc2_web_kit::WKWebView);
    fn answers_key_selector(&self, selector: objc2::runtime::Sel) -> Option<bool>;
    fn answer_key_request(&self, completion: &KeyCompletion);
    fn selection_open_mode(
        &self,
        platform: bool,
        shift: bool,
        alt: bool,
    ) -> crate::context_menu::OpenMode;
    fn page_gone(&self, tab: &TabId) -> bool;
    fn held(&self, handle: ardia_engine::NativeViewHandle, held: bool);
    fn retired(&self, handle: ardia_engine::NativeViewHandle);
    fn navigated(&self, tab: &TabId);
    fn pip_return(&self, needs_activation: bool);
    fn external_opened(&self, url: &str, from: Option<TabId>);
    fn forget_asks(&self, tab: &TabId) -> Vec<String>;
    fn prime(&self, profile: &str);
    fn worker_notification(
        &self,
        note: crate::notification_workers::WorkerNote,
        register: RegisterWorker,
    );
    fn open_worker_window(
        &self,
        profile: &str,
        origin: Option<&str>,
        held: &str,
        url: &str,
    ) -> bool;
}
