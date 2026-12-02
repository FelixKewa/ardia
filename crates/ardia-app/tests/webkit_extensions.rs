#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    std::process::exit(macos::run());
}

#[cfg(target_os = "macos")]
mod macos {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use ardia_app::webkit::{extensions, page};
    use ardia_app::{AppCoordinator, CoordinatorConfig};
    use ardia_engine::{BrowserEngine, EngineBackend, MockBrowserEngine};
    use ardia_state::actions::{Action, NewTab};
    use ardia_state::ids::IdGen;
    use ardia_state::model::PageEngine;
    use ardia_state::persistence::session::{LoadOptions, SessionData};
    use ardia_state::settings::SettingsPatch;
    use ardia_state::webkit_extensions::{
        ALL_WEBSITES, WebKitChange, WebKitGrants, WebKitInspection,
    };
    use ardia_state::windows::WindowKind;
    use ardia_state::{BrowserState, BrowserStore, ProfileId, TabId, WindowId};
    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};
    use objc2_foundation::{NSError, NSPoint, NSRect, NSSize, NSString};
    use objc2_web_kit::WKWebView;

    const RESTORE_BASE: &str = "ARDIA_WKX_RESTORE_BASE";
    const LIFETIME: &str = "ARDIA_WEBKIT_EXTENSION_LIFETIME";
    const BACKGROUND_REFUSAL: &str =
        "Extension popups are not presented by background test instances.";

    const MANIFEST: &str = r#"{
        "manifest_version": 3,
        "name": "Native fixture",
        "description": "A synthetic extension for the native test",
        "version": "1",
        "permissions": ["storage", "tabs"],
        "host_permissions": ["http://127.0.0.1/*", "http://localhost/*"],
        "action": { "default_popup": "popup.html" },
        "background": { "scripts": ["background.js"] },
        "content_scripts": [{ "matches": ["http://127.0.0.1/*"], "js": ["content.js"] }]
    }"#;

    const BACKGROUND: &str = r#"
        const boot = Math.random().toString(36).slice(2);
        browser.runtime.onMessage.addListener((message) => {
          if (!message.seconds) return Promise.resolve({ boot });
          return new Promise((done) => setTimeout(() => done({ boot }), message.seconds * 1000));
        });
    "#;

    const CONTENT: &str = r#"
        const root = document.documentElement;
        root.dataset.runs = String(Number(root.dataset.runs || 0) + 1);
        browser.runtime.sendMessage({}).then((answer) => { root.dataset.boot = answer.boot; });
        window.addEventListener("message", (event) => {
          if (typeof event.data !== "number") return;
          browser.runtime.sendMessage({ seconds: event.data }).then(
            (answer) => { root.dataset.late = answer ? answer.boot : "lost"; },
            () => { root.dataset.late = "lost"; });
        });
    "#;

    const EVERYWHERE: &str = r#"{
        "manifest_version": 3,
        "name": "Everywhere fixture",
        "description": "A synthetic extension that asks for every website",
        "version": "1",
        "host_permissions": ["<all_urls>"],
        "content_scripts": [{ "matches": ["<all_urls>"], "js": ["everywhere.js"] }]
    }"#;

    type Hits = Arc<Mutex<HashMap<String, usize>>>;

    struct Server {
        base: String,
        other: String,
        hits: Hits,
    }

    impl Server {
        fn hits(&self, path: &str) -> usize {
            self.hits
                .lock()
                .expect("hits")
                .get(path)
                .copied()
                .unwrap_or(0)
        }
    }

    fn serve() -> Server {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
        let port = listener.local_addr().expect("its address").port();
        let hits = Hits::default();
        let counted = hits.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let counted = counted.clone();
                std::thread::spawn(move || {
                    let mut stream = stream;
                    let mut reader = BufReader::new(stream.try_clone().expect("a reader"));
                    let mut line = String::new();
                    let _ = reader.read_line(&mut line);
                    loop {
                        let mut header = String::new();
                        if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
                            break;
                        }
                    }
                    let target = line.split_whitespace().nth(1).unwrap_or("/");
                    let path = target.split('?').next().unwrap_or("/").to_owned();
                    *counted.lock().expect("hits").entry(path).or_default() += 1;
                    let body = "<title>page</title>";
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nAccess-Control-Allow-Origin: *\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(head.as_bytes());
                    let _ = stream.write_all(body.as_bytes());
                });
            }
        });
        Server {
            base: format!("http://127.0.0.1:{port}"),
            other: format!("http://localhost:{port}"),
            hits,
        }
    }

    fn write_fixture(folder: &Path, base: &str) {
        std::fs::create_dir_all(folder).expect("fixture folder");
        let popup_script = format!("fetch(\"{base}/popup-loaded\").catch(() => {{}});");
        for (name, contents) in [
            ("manifest.json", MANIFEST),
            ("background.js", BACKGROUND),
            ("content.js", CONTENT),
            (
                "popup.html",
                "<!doctype html><body style='width:240px;height:120px'>popup<script src='popup.js'></script>",
            ),
            ("popup.js", popup_script.as_str()),
        ] {
            std::fs::write(folder.join(name), contents).expect("fixture file");
        }
    }

    fn all_websites_are_two_explicit_patterns(
        run: &mut Run,
        h: &Harness,
        key: &str,
        tab: &TabId,
        folder: &Path,
    ) {
        std::fs::create_dir_all(folder).expect("fixture folder");
        std::fs::write(folder.join("manifest.json"), EVERYWHERE).expect("manifest");
        std::fs::write(
            folder.join("everywhere.js"),
            "document.documentElement.dataset.everywhere = 'yes';",
        )
        .expect("script");
        let pkg = h.inspect(folder);
        let load = |origins: &[&str]| {
            let origins = origins.iter().map(|origin| (*origin).to_owned()).collect();
            h.changed(|done| {
                extensions::load(
                    key,
                    pkg.path.clone(),
                    pkg.fingerprint.clone(),
                    WebKitGrants {
                        permissions: Vec::new(),
                        origins,
                    },
                    done,
                )
            })
        };
        run.check(
            "<all_urls> is never granted",
            load(&["<all_urls>"]).is_err(),
        );
        run.check(
            "all websites is granted as the http and https patterns",
            load(&ALL_WEBSITES).is_ok_and(|change| {
                change.row.loaded && change.row.granted_origins == ALL_WEBSITES
            }),
        );
        page::reload(tab, false);
        run.check(
            "an extension granted all websites runs on a page",
            h.until(15, || {
                h.read(tab, "document.documentElement.dataset.everywhere") == "yes"
            }),
        );
    }

    struct Harness {
        app: Arc<AppCoordinator>,
        window: Retained<AnyObject>,
    }

    fn hidden_window() -> Retained<AnyObject> {
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(800.0, 600.0));
        unsafe {
            let window: *mut AnyObject = msg_send![class!(NSWindow), alloc];
            let window: *mut AnyObject = msg_send![
                window,
                initWithContentRect: frame,
                styleMask: 1usize,
                backing: 2usize,
                defer: Bool::YES
            ];
            let _: () = msg_send![window, setReleasedWhenClosed: Bool::NO];
            Retained::from_raw(window).expect("a window")
        }
    }

    impl Harness {
        fn new(data_dir: &Path, server: &Server, background: bool) -> Self {
            let store = Arc::new(BrowserStore::in_memory(
                BrowserState::from_session(
                    SessionData::fresh(LoadOptions::default()),
                    1_795_000_000_000,
                ),
                IdGen::with_launch("wkx"),
            ));
            let engine: Arc<dyn BrowserEngine> =
                Arc::new(MockBrowserEngine::started().reporting(EngineBackend::Mac));
            let app = AppCoordinator::new(
                store,
                engine,
                CoordinatorConfig {
                    scratch: true,
                    background,
                    data_dir: Some(data_dir.to_path_buf()),
                    ..CoordinatorConfig::default()
                },
            );
            app.set_waker(|| {});
            app.start();
            app.install_webkit_services();
            let h = Harness {
                app,
                window: hidden_window(),
            };
            h.act(Action::UpdateSettings {
                patch: SettingsPatch::new()
                    .set("warnBeforeMovingTabsToProfile", false)
                    .set("engineSwitchCarriesSiteData", false),
                from_sync: false,
            });
            for site in [&server.base, &server.other] {
                h.app
                    .set_website_engine(&format!("{site}/"), Some(PageEngine::Webkit));
            }
            h.pump();
            h
        }

        fn pump(&self) {
            for _ in 0..12 {
                self.app.poll_parked();
                if self.app.pump().rounds == 0 && self.app.poll_parked() == 0 {
                    break;
                }
            }
            run_loop(Duration::from_millis(20));
        }

        fn until(&self, seconds: u64, mut done: impl FnMut() -> bool) -> bool {
            let give_up = Instant::now() + Duration::from_secs(seconds);
            while Instant::now() < give_up {
                self.pump();
                if done() {
                    return true;
                }
                run_loop(Duration::from_millis(40));
            }
            done()
        }

        fn rest(&self, seconds: f64) {
            let give_up = Instant::now() + Duration::from_secs_f64(seconds);
            while Instant::now() < give_up {
                self.pump();
                run_loop(Duration::from_millis(40));
            }
        }

        fn act(&self, action: Action) -> ardia_state::Outcome {
            let outcome = self.app.dispatch_action(action).expect("action");
            self.pump();
            outcome
        }

        fn state(&self) -> Arc<BrowserState> {
            self.app.store().snapshot()
        }

        fn main_window(&self) -> WindowId {
            let state = self.state();
            state
                .window_order
                .iter()
                .find(|id| {
                    state
                        .window(id.as_str())
                        .is_some_and(|w| w.kind == WindowKind::Main)
                })
                .cloned()
                .expect("a main window")
        }

        fn home(&self) -> ProfileId {
            let state = self.state();
            state
                .window(self.main_window().as_str())
                .expect("the window")
                .profile_id
                .clone()
        }

        fn key(&self, profile: &ProfileId) -> String {
            self.state().engine_profile(profile)
        }

        fn profile(&self, name: &str) -> ProfileId {
            self.act(Action::CreateProfile {
                name: name.into(),
                color: None,
                icon: None,
            })
            .profile
            .expect("profile")
        }

        fn attach(&self, tab: &TabId) {
            let web = page::web_of(tab).expect("a web view");
            unsafe {
                let content: *mut AnyObject = msg_send![&*self.window, contentView];
                let _: () = msg_send![content, addSubview: &*web];
                let _: () = msg_send![&*web, setHidden: Bool::NO];
            }
        }

        fn tab_in(&self, url: &str, profile: Option<ProfileId>) -> TabId {
            let tab = self
                .act(Action::NewTab {
                    window: self.main_window(),
                    tab: NewTab {
                        url: Some(url.into()),
                        profile,
                        ..NewTab::default()
                    },
                })
                .tab
                .expect("tab");
            let loaded = self.until(15, || {
                title_of(&tab).as_deref() == Some("page") && !loading(&tab)
            });
            assert!(loaded, "{url} didn't load");
            self.attach(&tab);
            self.pump();
            tab
        }

        fn tab(&self, url: &str) -> TabId {
            self.tab_in(url, None)
        }

        fn read(&self, tab: &TabId, expression: &str) -> String {
            let found = Arc::new(Mutex::new(None));
            let answer = found.clone();
            page::evaluate(
                tab,
                &format!("post(\"result\", String(({expression}) ?? \"\"));"),
                Box::new(move |value| {
                    *answer.lock().expect("answer") = Some(value.unwrap_or_default());
                }),
            );
            self.until(5, || found.lock().expect("answer").is_some());
            found.lock().expect("answer").take().unwrap_or_default()
        }

        fn mark(&self, tab: &TabId) {
            self.read(tab, "window.keptSinceMarked = \"yes\"");
        }

        fn kept(&self, tab: &TabId) -> bool {
            self.read(tab, "window.keptSinceMarked") == "yes"
        }

        fn boot(&self, tab: &TabId) -> String {
            self.read(tab, "document.documentElement.dataset.boot")
        }

        fn new_boot(&self, tab: &TabId, previous: &str) -> Option<String> {
            let mut found = String::new();
            self.until(15, || {
                found = self.boot(tab);
                !found.is_empty() && found != previous
            })
            .then_some(found)
        }

        fn changed(&self, start: impl FnOnce(extensions::Changed)) -> Result<WebKitChange, String> {
            let found = Rc::new(RefCell::new(None));
            let answer = found.clone();
            start(Box::new(move |result| {
                *answer.borrow_mut() = Some(result);
            }));
            self.until(30, || found.borrow().is_some());
            found
                .borrow_mut()
                .take()
                .unwrap_or_else(|| Err("no answer".to_owned()))
        }

        fn inspect(&self, folder: &Path) -> WebKitInspection {
            let found = Rc::new(RefCell::new(None));
            let answer = found.clone();
            extensions::inspect(
                folder.to_string_lossy().into_owned(),
                Box::new(move |result| {
                    *answer.borrow_mut() = Some(result);
                }),
            );
            self.until(30, || found.borrow().is_some());
            found
                .borrow_mut()
                .take()
                .expect("an answer")
                .expect("an inspection")
        }

        fn load(&self, key: &str, pkg: &WebKitInspection) -> Result<WebKitChange, String> {
            self.changed(|done| {
                extensions::load(
                    key,
                    pkg.path.clone(),
                    pkg.fingerprint.clone(),
                    grants(),
                    done,
                )
            })
        }

        fn kept_awake(&self, key: &str) -> Vec<String> {
            extensions::snapshot(key).expect("a snapshot").kept_awake
        }

        fn click(&self, key: &str, id: &str, tab: &TabId) -> Result<bool, String> {
            let found = Rc::new(RefCell::new(None));
            let answer = found.clone();
            extensions::show(
                key,
                id,
                tab,
                Box::new(move |result| {
                    *answer.borrow_mut() = Some(result);
                }),
            );
            self.until(20, || found.borrow().is_some());
            found
                .borrow_mut()
                .take()
                .unwrap_or_else(|| Err("no answer".to_owned()))
        }
    }

    fn grants() -> WebKitGrants {
        WebKitGrants {
            permissions: vec!["storage".into(), "tabs".into()],
            origins: vec!["http://127.0.0.1/*".into()],
        }
    }

    fn run_loop(slice: Duration) {
        unsafe {
            let run_loop: *mut AnyObject = msg_send![class!(NSRunLoop), currentRunLoop];
            let until: *mut AnyObject =
                msg_send![class!(NSDate), dateWithTimeIntervalSinceNow: slice.as_secs_f64()];
            let _: () = msg_send![run_loop, runUntilDate: until];
        }
    }

    fn title_of(tab: &TabId) -> Option<String> {
        page::web_of(tab).and_then(|web| unsafe { web.title() }.map(|title| title.to_string()))
    }

    fn loading(tab: &TabId) -> bool {
        page::web_of(tab).is_some_and(|web| unsafe { web.isLoading() })
    }

    fn controller_of(tab: &TabId) -> Option<usize> {
        let web = page::web_of(tab)?;
        unsafe { web.configuration().webExtensionController() }
            .map(|controller| Retained::as_ptr(&controller) as usize)
    }

    fn run_in(web: &WKWebView, script: &str) {
        let ignore = RcBlock::new(|_: *mut AnyObject, _: *mut NSError| {});
        unsafe {
            web.evaluateJavaScript_completionHandler(&NSString::from_str(script), Some(&ignore));
        }
    }

    fn post_popover_closed(popover: &AnyObject) {
        unsafe {
            let center: *mut AnyObject = msg_send![class!(NSNotificationCenter), defaultCenter];
            for name in [
                "NSPopoverWillCloseNotification",
                "NSPopoverDidCloseNotification",
            ] {
                let name = NSString::from_str(name);
                let _: () = msg_send![center, postNotificationName: &*name, object: popover];
            }
        }
    }

    struct Run {
        failures: Vec<String>,
        passed: usize,
    }

    impl Run {
        fn check(&mut self, name: &str, ok: bool) {
            if ok {
                self.passed += 1;
                eprintln!("ok {name}");
            } else {
                eprintln!("FAILED {name}");
                self.failures.push(name.to_owned());
            }
        }
    }

    struct Loaded {
        h: Harness,
        key: String,
        id: String,
        pkg: WebKitInspection,
        page: TabId,
        other: TabId,
    }

    fn first_approval(run: &mut Run, h: Harness, server: &Server, folder: &Path) -> Loaded {
        let key = h.key(&h.home());
        let other = h.tab(&format!("{}/other", server.other));
        let early = h.tab(&format!("{}/early", server.base));
        let pkg = h.inspect(folder);
        run.check(
            "inspecting lists what the folder asks for",
            pkg.requested_permissions == ["storage", "tabs"]
                && pkg.requested_origins.len() == 2
                && pkg.errors.is_empty(),
        );
        h.mark(&early);
        let change = h.load(&key, &pkg).expect("the first load");
        run.check(
            "the first approval loads the extension",
            change.row.loaded && change.row.enabled && change.row.errors.is_empty(),
        );
        h.rest(1.5);
        run.check(
            "a first approval doesn't reload open pages",
            change.pages_reloaded == 0 && h.kept(&early),
        );
        h.act(Action::CloseTabs {
            tabs: vec![early],
            last_closes_window: false,
        });
        h.rest(0.5);
        run.check(
            "a page the extension doesn't run on keeps nothing awake",
            h.kept_awake(&key).is_empty(),
        );
        let page = h.tab(&format!("{}/page", server.base));
        run.check(
            "a new page runs the content script once and reaches the background",
            h.new_boot(&page, "").is_some()
                && h.read(&page, "document.documentElement.dataset.runs") == "1",
        );
        let id = change.row.id;
        run.check(
            "a page running the content script keeps the background awake",
            h.until(10, || h.kept_awake(&key) == [id.clone()]),
        );
        run.check(
            "extensions see the window's live pages in tab order",
            extensions::snapshot(&key).expect("a snapshot").tabs == [other.clone(), page.clone()],
        );
        Loaded {
            h,
            key,
            id,
            pkg,
            page,
            other,
        }
    }

    fn private_windows_have_no_host(run: &mut Run, loaded: &Loaded, server: &Server) {
        let h = &loaded.h;
        let main = h.main_window();
        let window = h
            .act(Action::OpenWindow {
                kind: WindowKind::Incognito,
                profile: None,
                url: Some(format!("{}/private", server.base)),
                frame: None,
            })
            .window
            .expect("a private window");
        let tab = h
            .state()
            .window(window.as_str())
            .and_then(|w| w.active_tab().cloned())
            .expect("its tab");
        h.until(15, || title_of(&tab).as_deref() == Some("page"));
        run.check(
            "a private page gets no extension controller",
            page::has(&tab) && controller_of(&tab).is_none(),
        );
        run.check(
            "a private page runs no content script",
            h.read(&tab, "document.documentElement.dataset.runs")
                .is_empty(),
        );
        let seen = extensions::snapshot(&loaded.key).expect("a snapshot").tabs;
        run.check("extensions don't see private tabs", !seen.contains(&tab));
        h.act(Action::CloseTabs {
            tabs: vec![tab],
            last_closes_window: true,
        });
        h.act(Action::FocusWindow { window: main });
    }

    fn reloads(run: &mut Run, loaded: &Loaded) {
        let h = &loaded.h;
        let (key, id, page, other) = (&loaded.key, &loaded.id, &loaded.page, &loaded.other);
        let mut previous = h.boot(page);
        let mut recovers =
            |run: &mut Run, step: &str, change: &dyn Fn() -> Result<WebKitChange, String>| {
                h.mark(page);
                h.mark(other);
                let reloaded = change().map(|change| change.pages_reloaded);
                run.check(
                    &format!("{step} reloads the one page it runs on"),
                    reloaded == Ok(1),
                );
                let next = h.new_boot(page, &previous);
                run.check(
                    &format!("{step}: the open page gets a reply from the new background"),
                    next.is_some() && !h.kept(page),
                );
                run.check(
                    &format!("{step}: a page the extension doesn't run on is left alone"),
                    h.kept(other),
                );
                run.check(
                    &format!("{step}: the reloaded page runs the content script once"),
                    h.read(page, "document.documentElement.dataset.runs") == "1",
                );
                previous = next.unwrap_or_default();
            };
        recovers(run, "loading again", &|| h.load(key, &loaded.pkg));
        recovers(run, "changing grants", &|| {
            h.changed(|done| extensions::grant(key, id, &grants(), done))
        });
        h.mark(page);
        let disabled = h.changed(|done| extensions::disable(key, id, done));
        h.rest(1.5);
        run.check(
            "disabling doesn't reload pages",
            disabled.is_ok_and(|change| change.pages_reloaded == 0 && !change.row.loaded)
                && h.kept(page),
        );
        run.check(
            "disabling stops keeping the background awake",
            h.kept_awake(key).is_empty(),
        );
        recovers(run, "enabling again", &|| h.load(key, &loaded.pkg));
        run.check(
            "an enabled extension keeps its background awake again",
            h.until(10, || h.kept_awake(key) == [id.clone()]),
        );
    }

    #[derive(Clone, Copy, Debug)]
    enum Dismissal {
        ClickOutside,
        Escape,
        TabSwitch,
        ClosesItself,
        SecondClick,
    }

    fn popups(run: &mut Run, loaded: &Loaded, server: &Server) {
        let h = &loaded.h;
        let (key, id, page, other) = (&loaded.key, &loaded.id, &loaded.page, &loaded.other);
        h.act(Action::ActivateTab { tab: page.clone() });
        let mut clicks = server.hits("/popup-loaded");
        use Dismissal::*;
        for dismissal in [
            ClickOutside,
            Escape,
            TabSwitch,
            ClosesItself,
            SecondClick,
            ClickOutside,
            Escape,
        ] {
            clicks += 1;
            let shown = h.click(key, id, page);
            run.check(
                &format!("click before {dismissal:?} shows the popup: {shown:?}"),
                shown == Ok(true),
            );
            run.check(
                &format!("click before {dismissal:?} loads the popup once"),
                h.until(10, || server.hits("/popup-loaded") == clicks),
            );
            let Some((popover, web)) = extensions::shown_popup(key) else {
                run.check(&format!("the popup is up before {dismissal:?}"), false);
                return;
            };
            match dismissal {
                ClickOutside | Escape => {
                    post_popover_closed(&popover);
                    run.check(
                        &format!("{dismissal:?} forgets the popup"),
                        extensions::shown_popup(key).is_none(),
                    );
                }
                TabSwitch => {
                    h.act(Action::ActivateTab { tab: other.clone() });
                    run.check(
                        "switching tabs closes the popup",
                        h.until(5, || extensions::shown_popup(key).is_none()),
                    );
                    h.act(Action::ActivateTab { tab: page.clone() });
                }
                ClosesItself => run_in(&web, "window.close()"),
                SecondClick => {}
            }
            h.rest(1.0);
            run.check(
                &format!("dismissing by {dismissal:?} loads no hidden popup"),
                server.hits("/popup-loaded") == clicks,
            );
        }
        let shown = h.click(key, id, page);
        clicks += 1;
        h.until(10, || server.hits("/popup-loaded") == clicks);
        run.check("the popup is up before opening a tab", shown == Ok(true));
        let before: Vec<TabId> = h.state().tabs.keys().cloned().collect();
        if let Some((_, web)) = extensions::shown_popup(key) {
            let base = &server.base;
            run_in(
                &web,
                &format!(
                    "browser.tabs.create({{ url: 'https://not-granted.invalid/' }}).catch(() => fetch('{base}/refused'));\
                     browser.tabs.create({{ url: '{base}/opened', active: false }}).then(() => fetch('{base}/created'), () => fetch('{base}/failed'));"
                ),
            );
        }
        run.check(
            "a tab for a site that wasn't granted is refused",
            h.until(10, || server.hits("/refused") == 1),
        );
        run.check(
            "the popup's new tab is adopted and reported to it",
            h.until(15, || server.hits("/created") == 1) && server.hits("/failed") == 0,
        );
        let state = h.state();
        let opened: Vec<&TabId> = state
            .tabs
            .keys()
            .filter(|tab| !before.contains(tab))
            .collect();
        run.check(
            "exactly one tab opened, in the extension's profile and controller",
            opened.len() == 1 && controller_of(opened[0]) == controller_of(page),
        );
        let opened: Vec<TabId> = opened.into_iter().cloned().collect();
        h.act(Action::CloseTabs {
            tabs: opened,
            last_closes_window: false,
        });
        h.act(Action::ActivateTab { tab: page.clone() });
        let shown = h.click(key, id, page);
        run.check("the popup opens before a navigation", shown == Ok(true));
        page::load(page, &format!("{}/moved", server.base));
        run.check(
            "navigating the tab closes its popup",
            h.until(10, || extensions::shown_popup(key).is_none()),
        );
        let refused = h.click(key, id, other);
        run.check(
            "a tab that isn't selected can't open the popup",
            refused.is_err(),
        );
    }

    fn a_background_outlives_thirty_idle_seconds(run: &mut Run, loaded: &Loaded, server: &Server) {
        if std::env::var_os(LIFETIME).is_none() {
            eprintln!("skip the 40 second background case: set {LIFETIME}=1");
            return;
        }
        let h = &loaded.h;
        page::load(&loaded.page, &format!("{}/lifetime", server.base));
        h.rest(1.0);
        let boot = h.new_boot(&loaded.page, "").unwrap_or_default();
        h.read(&loaded.page, "window.postMessage(40, \"*\")");
        let mut late = String::new();
        h.until(55, || {
            late = h.read(&loaded.page, "document.documentElement.dataset.late");
            !late.is_empty()
        });
        run.check(
            &format!("a 40 second request keeps its reply: {late}"),
            !boot.is_empty() && late == boot,
        );
    }

    fn profiles_stay_apart_and_deleting_one_removes_its_data(
        run: &mut Run,
        loaded: &Loaded,
        server: &Server,
        root: &Path,
    ) {
        let h = &loaded.h;
        let work = h.profile("Work");
        let key = h.key(&work);
        let tab = h.tab_in(&format!("{}/work", server.base), Some(work.clone()));
        run.check(
            "another profile's pages get their own controller",
            controller_of(&tab).is_some() && controller_of(&tab) != controller_of(&loaded.page),
        );
        run.check(
            "an extension isn't shared with another profile",
            extensions::rows(&key).is_empty()
                && h.read(&tab, "document.documentElement.dataset.runs")
                    .is_empty(),
        );
        let change = h.load(&key, &loaded.pkg);
        run.check(
            "the same folder loads separately in another profile",
            change.is_ok_and(|change| change.row.id != loaded.id),
        );
        all_websites_are_two_explicit_patterns(run, h, &key, &tab, &root.join("everywhere"));
        let folder: PathBuf = root
            .join("data")
            .join("Chromium")
            .join("WebKit Extensions")
            .join(page::extension_store_id(&key));
        run.check("the profile has its own saved approvals", folder.is_dir());
        let twin = h.profile("Twin");
        h.act(Action::ShareProfileData {
            profile: twin.clone(),
            with: work.clone(),
        });
        h.act(Action::DeleteProfile { profile: twin });
        h.rest(1.5);
        run.check(
            "deleting a profile that shares data keeps the other's extensions",
            folder.is_dir() && extensions::rows(&key).iter().any(|row| row.loaded),
        );
        h.act(Action::DeleteProfile { profile: work });
        run.check(
            "deleting a profile removes its extensions and their folder",
            h.until(20, || !folder.exists()),
        );
        run.check(
            "a deleted profile gets no host again",
            extensions::rows(&key).is_empty() && extensions::snapshot(&key).is_err(),
        );
    }

    fn restored_in_a_later_launch(base: &str) -> i32 {
        let data = PathBuf::from(std::env::var_os("ARDIA_DATA_DIR").expect("the data folder"));
        let server = Server {
            base: base.to_owned(),
            other: base.replace("127.0.0.1", "localhost"),
            hits: Hits::default(),
        };
        let mut run = Run {
            failures: Vec::new(),
            passed: 0,
        };
        let h = Harness::new(&data, &server, true);
        let key = h.key(&h.home());
        let page = h.tab(&format!("{base}/restored"));
        run.check(
            "a later launch restores the approval without a review",
            h.until(15, || {
                extensions::rows(&key)
                    .iter()
                    .any(|row| row.loaded && row.errors.is_empty())
            }),
        );
        run.check(
            "the first page of a restored profile runs the content script once, without a reload",
            h.new_boot(&page, "").is_some()
                && h.read(&page, "document.documentElement.dataset.runs") == "1",
        );
        let id = extensions::rows(&key)
            .first()
            .map(|row| row.id.clone())
            .unwrap_or_default();
        let shown = h.click(&key, &id, &page);
        run.check(
            &format!("a background instance refuses popups: {shown:?}"),
            shown.as_ref().err().map(String::as_str) == Some(BACKGROUND_REFUSAL)
                && extensions::shown_popup(&key).is_none(),
        );
        eprintln!(
            "restore: {} passed, {} failed",
            run.passed,
            run.failures.len()
        );
        i32::from(!run.failures.is_empty())
    }

    pub fn run() -> i32 {
        unsafe {
            let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            let _: bool = msg_send![app, setActivationPolicy: 2isize];
        }
        if !extensions::available() {
            eprintln!("skipped: WebKit extensions need macOS 15.4");
            return 0;
        }
        if let Ok(base) = std::env::var(RESTORE_BASE) {
            return restored_in_a_later_launch(&base);
        }
        let scratch = tempfile::tempdir().expect("scratch");
        let root = scratch.path().canonicalize().expect("a real path");
        let data = root.join("data");
        std::fs::create_dir_all(&data).expect("data folder");
        unsafe { std::env::set_var("ARDIA_DATA_DIR", &data) };
        let server = serve();
        let folder = root.join("fixture");
        write_fixture(&folder, &server.base);
        let mut run = Run {
            failures: Vec::new(),
            passed: 0,
        };
        let loaded = first_approval(
            &mut run,
            Harness::new(&data, &server, false),
            &server,
            &folder,
        );
        private_windows_have_no_host(&mut run, &loaded, &server);
        reloads(&mut run, &loaded);
        popups(&mut run, &loaded, &server);
        a_background_outlives_thirty_idle_seconds(&mut run, &loaded, &server);
        profiles_stay_apart_and_deleting_one_removes_its_data(&mut run, &loaded, &server, &root);
        let later = std::process::Command::new(std::env::current_exe().expect("this test"))
            .env(RESTORE_BASE, &server.base)
            .env("ARDIA_DATA_DIR", &data)
            .status();
        run.check(
            "the later launch passes",
            later.is_ok_and(|status| status.success()),
        );
        let forgotten = Rc::new(RefCell::new(None));
        let answer = forgotten.clone();
        extensions::forget_profile(
            &loaded.key,
            Box::new(move |removed| *answer.borrow_mut() = Some(removed)),
        );
        loaded.h.until(20, || forgotten.borrow().is_some());
        run.check(
            "forgetting the test profile clears its extension data",
            *forgotten.borrow() == Some(true),
        );
        for tab in loaded.h.state().tabs.keys() {
            page::close(tab);
        }
        eprintln!("{} passed, {} failed", run.passed, run.failures.len());
        i32::from(!run.failures.is_empty())
    }
}
