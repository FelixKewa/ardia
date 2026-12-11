use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_app::{AppCoordinator, CoordinatorConfig};
use ardia_engine::mock::MockCall;
use ardia_engine::{BrowserEngine, MockBrowserEngine};
use ardia_state::ids::IdGen;
use ardia_state::persistence::session::{LoadOptions, SessionData};
use ardia_state::{BrowserState, BrowserStore};
use ardia_ui::UiHost;
use ardia_ui::site::model::{ContentBlockerCommand, ReloadBlocker};
use serde_json::{Value, json};

fn fresh_store() -> Arc<BrowserStore> {
    Arc::new(BrowserStore::in_memory(
        BrowserState::from_session(
            SessionData::fresh(LoadOptions::default()),
            1_795_000_000_000,
        ),
        IdGen::with_launch("blocker"),
    ))
}

fn scratch_extension() -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!("ardia-blocker-it-{}", std::process::id()));
    let ext = root.join("Extensions").join("ublock");
    std::fs::create_dir_all(&ext).expect("scratch dir");
    std::fs::write(ext.join("manifest.json"), r#"{"version": "1.77.0"}"#).expect("manifest");
    ext
}

fn harness() -> (Arc<MockBrowserEngine>, Arc<AppCoordinator>) {
    let engine = Arc::new(MockBrowserEngine::started());
    let allowed = Arc::new(parking_lot::Mutex::new(Vec::<String>::new()));
    let seen = Arc::clone(&allowed);
    engine.set_evaluator(move |_, code| {
        if !code.contains("chrome-extension://") {
            return Ok(None);
        }
        if code.contains("fetch('/assets/assets.json')") {
            return Ok(Some(json!({"value": {
                "lists": [{"id": "easylist", "title": "EasyList", "group": "ads", "enabled": true, "filters": 10}],
                "networkFilters": 10, "cosmeticFilters": 2, "enabled": true,
                "allowedHosts": seen.lock().clone()
            }})));
        }
        if code.contains("const [allowed, host] = [true, \"news.example\"]") {
            seen.lock().push("news.example".into());
        }
        Ok(Some(json!({"value": Value::Null})))
    });
    let shared: Arc<dyn BrowserEngine> = engine.clone();
    let app = AppCoordinator::new(fresh_store(), shared, CoordinatorConfig::default());
    app.set_content_blocker_extension(Some(scratch_extension()));
    app.start();
    app.pump();
    (engine, app)
}

fn pump_until(app: &AppCoordinator, done: impl Fn(&AppCoordinator) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done(app) {
        assert!(Instant::now() < deadline, "timed out waiting");
        app.pump();
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn the_blocker_reads_state_through_its_hidden_extension_page() {
    let (engine, app) = harness();
    app.refresh_content_blocker();
    pump_until(&app, |app| app.content_blocker().is_some());
    let view = app.content_blocker().expect("a state");
    assert!(view.enabled && view.stats.ready);
    assert_eq!(view.version, "1.77.0");
    assert_eq!(view.lists[0].title, "EasyList");
    assert!(engine.calls().iter().any(|call| matches!(
        call,
        MockCall::Evaluate(_, code) if code.contains("withDeadline(ready(), 'uBlock Origin')")
    )));
}

#[test]
fn allowing_a_site_writes_the_whitelist_and_refreshes_the_state() {
    let (_engine, app) = harness();
    let asked = app.content_blocker_command(ContentBlockerCommand::SetAllowed {
        host: "News.Example".into(),
        allowed: true,
    });
    pump_until(&app, |app| {
        app.content_blocker()
            .is_some_and(|view| view.allows("news.example"))
    });
    drop(asked);
    let view = app.content_blocker();
    assert_eq!(
        ReloadBlocker::of(view.as_ref(), "www.news.example"),
        ReloadBlocker::Off
    );
    assert_eq!(
        ReloadBlocker::of(view.as_ref(), "other.org"),
        ReloadBlocker::On
    );
}

#[test]
fn the_hidden_blocker_window_closes_once_its_page_goes_idle() {
    let (engine, app) = harness();
    app.set_content_blocker_idle(Duration::from_millis(20));
    app.refresh_content_blocker();
    pump_until(&app, |app| app.content_blocker().is_some());
    let made: Vec<_> = engine
        .calls()
        .iter()
        .filter_map(|call| match call {
            MockCall::Window(window, ardia_engine::WindowCommand::SetInternal { on: true }) => {
                Some(*window)
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        made.len(),
        1,
        "the blocker opens one hidden window for its page"
    );
    let window = made[0];
    pump_until(&app, |app| {
        app.poll_parked();
        engine.window_info(window).is_err()
    });
    assert!(engine.calls().iter().any(|call| matches!(
        call,
        MockCall::Window(w, ardia_engine::WindowCommand::Close) if *w == window
    )));
}

fn settle(
    app: &AppCoordinator,
    mut reply: ardia_ui::settings::data::CallReply,
) -> Result<Value, String> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(Some(result)) = reply.try_recv() {
            return result;
        }
        assert!(Instant::now() < deadline, "timed out waiting");
        app.pump();
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn settings_reads_my_filters_and_saves_them_only_over_what_it_read() {
    use ardia_ui::settings::data::{SettingsCall, USER_FILTERS_CHANGED};
    let engine = Arc::new(MockBrowserEngine::started());
    let saves = Arc::new(parking_lot::Mutex::new(Vec::<String>::new()));
    let seen = Arc::clone(&saves);
    engine.set_evaluator(move |_, code| {
        if !code.contains("chrome-extension://") {
            return Ok(None);
        }
        if code.contains("return storedUserFilters(); })()") {
            return Ok(Some(
                json!({"value": "news.com##div.ad\ngumtree.com##+js(nostif, /x/)"}),
            ));
        }
        if code.contains("ublock.saveUserFilters(text)") {
            seen.lock().push(code.to_owned());
        }
        Ok(Some(json!({"value": Value::Null})))
    });
    let shared: Arc<dyn BrowserEngine> = engine;
    let app = AppCoordinator::new(fresh_store(), shared, CoordinatorConfig::default());
    app.set_content_blocker_extension(Some(scratch_extension()));
    app.start();
    let profile =
        ardia_state::ProfileId::from(app.store().snapshot().settings.default_profile_id.clone());
    pump_until(&app, |app| app.engine_profile(&profile).is_some());

    let read = settle(
        &app,
        app.settings_call(SettingsCall::ReadUserFilters(profile.clone())),
    );
    assert_eq!(
        read,
        Ok(json!("news.com##div.ad\ngumtree.com##+js(nostif, /x/)"))
    );

    let saved = settle(
        &app,
        app.settings_call(SettingsCall::SaveUserFilters {
            profile,
            expected: "news.com##div.ad".into(),
            text: "news.com##div.ad\nexample.com##\"quoted\"".into(),
        }),
    );
    assert!(saved.is_ok(), "{saved:?}");
    let saves = saves.lock().clone();
    assert_eq!(saves.len(), 1);
    assert!(saves[0].contains(
        "Promise.resolve([\"news.com##div.ad\", \"news.com##div.ad\\nexample.com##\\\"quoted\\\"\", "
    ));
    assert!(saves[0].contains(&format!("\"{USER_FILTERS_CHANGED}\"")));
    assert!(saves[0].contains("const savedHidingRule"));
}

const LAUNCH_READS: usize = ardia_app::content_blocker::LAUNCH_READS as usize;

struct SlowLaunch {
    app: Arc<AppCoordinator>,
    reads: Arc<std::sync::atomic::AtomicUsize>,
    answers_from: Arc<std::sync::atomic::AtomicUsize>,
    now: Arc<parking_lot::Mutex<Instant>>,
}

impl SlowLaunch {
    fn start(answers_from: usize) -> SlowLaunch {
        SlowLaunch::with_extension(answers_from, Some(scratch_extension()))
    }

    fn with_extension(answers_from: usize, extension: Option<std::path::PathBuf>) -> SlowLaunch {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let engine = Arc::new(MockBrowserEngine::started());
        let reads = Arc::new(AtomicUsize::new(0));
        let answers_from = Arc::new(AtomicUsize::new(answers_from));
        let (counted, threshold) = (Arc::clone(&reads), Arc::clone(&answers_from));
        engine.set_evaluator(move |_, code| {
            if !code.contains("chrome-extension://") {
                return Ok(None);
            }
            if !code.contains("fetch('/assets/assets.json')") {
                return Ok(Some(json!({"value": Value::Null})));
            }
            let read = counted.fetch_add(1, Ordering::SeqCst) + 1;
            if read < threshold.load(Ordering::SeqCst) {
                return Ok(Some(
                    json!({"error": format!("uBlock Origin: timed out ({read})")}),
                ));
            }
            Ok(Some(json!({"value": {
                "lists": [{"id": "easylist", "title": "EasyList", "group": "ads", "enabled": true, "filters": 10}],
                "networkFilters": 10, "cosmeticFilters": 2, "enabled": true, "allowedHosts": []
            }})))
        });
        let shared: Arc<dyn BrowserEngine> = engine;
        let app = AppCoordinator::new(fresh_store(), shared, CoordinatorConfig::default());
        let now = Arc::new(parking_lot::Mutex::new(Instant::now()));
        let launch = SlowLaunch {
            app,
            reads,
            answers_from,
            now,
        };
        launch.hold_clock();
        launch.app.set_content_blocker_extension(extension);
        launch.app.start();
        launch
    }

    fn hold_clock(&self) {
        let reading = Arc::clone(&self.now);
        self.app.set_clock(move || *reading.lock());
    }

    fn advance(&self, by: Duration) {
        *self.now.lock() += by;
        self.hold_clock();
    }

    fn reads(&self) -> usize {
        self.reads.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn wait_for_failed_read(&self, read: usize) {
        let error = format!("uBlock Origin: timed out ({read})");
        self.wait(|view| view.stats.error.as_deref() == Some(error.as_str()));
    }

    fn wait_until_ready(&self) {
        self.wait(|view| view.stats.ready && view.stats.error.is_none());
    }

    fn wait_for_launch_read_to_end(&self) {
        pump_until(&self.app, |app| {
            app.poll_parked();
            !app.content_blocker_launch_reading()
        });
    }

    fn wait(&self, done: impl Fn(&ardia_ui::site::model::ContentBlockerView) -> bool) {
        pump_until(&self.app, |app| {
            app.poll_parked();
            app.content_blocker().is_some_and(|view| done(&view))
        });
    }
}

#[test]
fn settings_shows_a_blocker_that_answers_only_after_the_launch_read_timed_out() {
    let launch = SlowLaunch::start(2);
    launch.wait_for_failed_read(1);
    assert_eq!(launch.reads(), 1);

    launch.advance(Duration::from_secs(1));
    launch.wait_until_ready();
    launch.wait_for_launch_read_to_end();
    assert_eq!(launch.reads(), 2);
}

#[test]
fn the_launch_read_stops_asking_a_blocker_that_never_answers() {
    let launch = SlowLaunch::start(usize::MAX);
    for read in 1..=LAUNCH_READS {
        launch.wait_for_failed_read(read);
        assert_eq!(launch.reads(), read);
        launch.advance(Duration::from_secs(60));
    }
    launch.wait_for_launch_read_to_end();
    assert_eq!(launch.reads(), LAUNCH_READS);

    launch
        .answers_from
        .store(0, std::sync::atomic::Ordering::SeqCst);
    launch.app.refresh_content_blocker();
    launch.wait_until_ready();
    assert_eq!(launch.reads(), LAUNCH_READS + 1);
}

#[test]
fn a_build_without_ublock_still_tells_settings_why_at_launch() {
    let launch = SlowLaunch::with_extension(0, None);
    launch.wait(|view| view.stats.error.as_deref() == Some("not loaded"));
    launch.advance(Duration::from_secs(60));
    launch.wait_for_launch_read_to_end();
    assert_eq!(launch.reads(), 0);
}
