use std::cell::OnceCell;
use std::ffi::CString;
use std::sync::{Arc, Once};
use std::time::Duration;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, Sel};
use objc2::{AnyThread, MainThreadMarker, define_class, msg_send, sel};
use objc2_foundation::NSData;
use objc2_web_kit::WKWebsiteDataStore;

use crate::personal::webcrypto::{self, Key, MasterKey};

pub use ardia_webkit::host::KeyCompletion;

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
    resolve_away_from_the_call(
        master,
        |job| crate::counted::thread_under("webcrypto-key", crate::counted::token(), job),
        |job| crate::counted::main_queue::later_under(crate::counted::token(), Duration::ZERO, job),
    );
}

type Job = Box<dyn FnOnce() + Send>;

fn resolve_away_from_the_call(
    master: &'static Arc<MasterKey>,
    start_thread: impl FnOnce(Job) -> std::io::Result<()>,
    later_on_main: impl FnOnce(Job),
) {
    let job = move || -> Job { Box::new(move || master.resolve_waiting()) };
    if let Err(problem) = start_thread(job()) {
        log::warn!("the master key is read on the main thread, after this call: {problem}");
        later_on_main(job());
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
    use std::sync::Arc;

    use super::{Job, resolve_away_from_the_call};
    use crate::personal::webcrypto::{Key, MasterKey};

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
        let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut found = BTreeMap::new();
        for sources in ["ardia-app/src", "ardia-webkit/src"] {
            website_data_stores(&crates.join(sources), &crates, &mut found);
        }
        let expected = BTreeMap::from(
            [
                ("ardia-app/src/meadow.rs", 1),
                ("ardia-webkit/src/page.rs", 3),
            ]
            .map(|(name, made)| (name.to_owned(), (made, true))),
        );
        assert_eq!(
            found, expected,
            "a website data store was added or removed: give it the key delegate, then update this list"
        );
    }

    #[test]
    fn a_resolver_thread_that_cannot_start_answers_after_the_call_returns() {
        use std::cell::RefCell;
        use std::sync::mpsc;

        use crate::personal::keychain::MockKeychain;
        use crate::personal::webcrypto::Observer;

        struct Quiet;
        impl Observer for Quiet {
            fn safe_storage_read(&self) {}
            fn resolved(&self, _: crate::personal::webcrypto::Source) {}
        }

        let folder = tempfile::tempdir().expect("folder");
        let master: &'static Arc<MasterKey> = Box::leak(Box::new(Arc::new(MasterKey::new(
            Box::new(MockKeychain),
            folder.path().join("key"),
            Box::new(|| Some(Key::new(vec![9; 16]))),
            Box::new(Quiet),
        ))));
        let (answered, replies) = mpsc::channel();
        assert!(master.answer(Box::new(move |key| {
            let _ = answered.send(key.to_vec());
        })));
        let queued = RefCell::new(Vec::<Job>::new());
        resolve_away_from_the_call(
            master,
            |_| Err(std::io::Error::other("no more threads")),
            |job| queued.borrow_mut().push(job),
        );
        assert!(replies.try_recv().is_err(), "not answered inside the call");
        let job = queued.borrow_mut().pop().expect("a job for the main queue");
        job();
        assert_eq!(replies.try_recv().expect("answered"), vec![9; 16]);

        let started = RefCell::new(0);
        resolve_away_from_the_call(
            master,
            |_| {
                *started.borrow_mut() += 1;
                Ok(())
            },
            |_| panic!("a started thread needs no fallback"),
        );
        assert_eq!(*started.borrow(), 1);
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
