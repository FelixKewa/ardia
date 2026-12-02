use std::cell::OnceCell;
use std::ffi::CString;
use std::sync::Once;
use std::time::Duration;

use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, Sel};
use objc2::{AnyThread, MainThreadMarker, define_class, msg_send, sel};
use objc2_foundation::NSData;
use objc2_web_kit::WKWebsiteDataStore;

use crate::personal::webcrypto::{self, Key};

pub type KeyCompletion = DynBlock<dyn Fn(*mut NSData)>;

struct Waiting(RcBlock<dyn Fn(*mut NSData)>);

unsafe impl Send for Waiting {}

impl Waiting {
    fn hand_over(self, key: &[u8]) {
        let data = NSData::with_bytes(key);
        self.0.call((Retained::as_ptr(&data).cast_mut(),));
    }

    fn deliver(self, key: Key) {
        if MainThreadMarker::new().is_some() {
            return self.hand_over(&key);
        }
        crate::counted::main_queue::later_under(
            crate::counted::token(),
            Duration::ZERO,
            move || self.hand_over(&key),
        );
    }
}

pub fn answers_selector(selector: Sel) -> Option<bool> {
    (selector == sel!(webCryptoMasterKey:)).then(webcrypto::webkit_asks_for_keys)
}

pub fn answer(completion: &KeyCompletion) {
    static ASKED: Once = Once::new();
    ASKED.call_once(|| {
        log::info!("[webcrypto] master key: requested by WebKit");
        crate::personal::update(|status| status.web_crypto.requested = true);
    });
    let waiting = Waiting(completion.copy());
    let Some(master) = webcrypto::shared() else {
        return waiting.hand_over(&[]);
    };
    if !master.answer(Box::new(move |key| waiting.deliver(key))) {
        return;
    }
    let started =
        crate::counted::thread_under("webcrypto-key", crate::counted::token(), move || {
            master.resolve_waiting()
        });
    if let Err(problem) = started {
        log::warn!("the master key is read on the main thread: {problem}");
        master.resolve_waiting();
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "ArdiaGpuiStoreKeys"]
    struct StoreKeys;

    unsafe impl NSObjectProtocol for StoreKeys {}

    impl StoreKeys {
        #[unsafe(method(respondsToSelector:))]
        fn responds(&self, selector: Sel) -> Bool {
            match answers_selector(selector) {
                Some(answers) => Bool::new(answers),
                None => unsafe { msg_send![super(self), respondsToSelector: selector] },
            }
        }

        #[unsafe(method(webCryptoMasterKey:))]
        fn master_key(&self, completion: &KeyCompletion) {
            answer(completion);
        }
    }
);

thread_local! {
    static SHARED: OnceCell<Retained<StoreKeys>> = const { OnceCell::new() };
}

pub fn takes_a_delegate(store: &AnyObject) -> bool {
    let Ok(name) = CString::new("set_delegate:") else {
        return false;
    };
    let selector = Sel::register(&name);
    let answer: Bool = unsafe { msg_send![store, respondsToSelector: selector] };
    answer.as_bool()
}

pub fn attach(store: &WKWebsiteDataStore) {
    if !takes_a_delegate(store) {
        log::info!("[webcrypto] this WebKit takes no data store delegate");
        return;
    }
    SHARED.with(|shared| {
        let delegate = shared.get_or_init(|| unsafe { msg_send![StoreKeys::alloc(), init] });
        let _: () = unsafe { msg_send![store, set_delegate: &**delegate] };
    });
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::Path;

    fn website_data_stores(
        folder: &Path,
        root: &Path,
        found: &mut BTreeMap<String, (usize, bool)>,
    ) {
        const MADE: [&str; 3] = [
            concat!("nonPersistent", "DataStore"),
            concat!("dataStoreFor", "Identifier"),
            concat!("defaultData", "Store"),
        ];
        for entry in std::fs::read_dir(folder).expect("sources") {
            let path = entry.expect("source").path();
            if path.is_dir() {
                website_data_stores(&path, root, found);
                continue;
            }
            if path.extension().is_none_or(|extension| extension != "rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).expect("source");
            let made: usize = MADE.iter().map(|call| text.matches(call).count()).sum();
            if made > 0 {
                let covered =
                    text.contains("store_keys::attach") || text.contains("attach_workers");
                let name = path
                    .strip_prefix(root)
                    .expect("below")
                    .display()
                    .to_string();
                found.insert(name, (made, covered));
            }
        }
    }

    #[test]
    fn every_website_data_store_takes_the_key_delegate() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut found = BTreeMap::new();
        website_data_stores(&root, &root, &mut found);
        let expected = BTreeMap::from(
            [
                ("meadow.rs", 1),
                ("plugins/page_view.rs", 1),
                ("webkit/page.rs", 3),
            ]
            .map(|(name, made)| (name.to_owned(), (made, true))),
        );
        assert_eq!(
            found, expected,
            "a website data store was added or removed: give it the key delegate, then update this list"
        );
    }

    #[test]
    fn only_the_key_selector_is_answered_here() {
        let asks = crate::personal::webcrypto::webkit_asks_for_keys();
        assert_eq!(
            super::answers_selector(objc2::sel!(webCryptoMasterKey:)),
            Some(asks)
        );
        assert_eq!(super::answers_selector(objc2::sel!(description)), None);
    }
}
