use std::sync::Arc;

use ardia_app::CoordinatorConfig;
use ardia_engine::{BrowserEngine, ContextMenuTarget, EngineEvent, MockBrowserEngine};
use ardia_state::settings::SettingsPatch;
use serde_json::json;

use crate::common::{Harness, fresh_store};

fn harness() -> Harness {
    Harness::prepared(
        fresh_store("selection-search"),
        MockBrowserEngine::started(),
        CoordinatorConfig::default(),
        |h| {
            h.engine
                .set_policy(Arc::new(ardia_app::policy::AppPolicy::new(
                    h.app.weak(),
                    Vec::new(),
                )))
        },
    )
}

impl Harness {
    fn engine_choice(&self, id: &str) {
        self.settings(SettingsPatch::new().set("searchEngine", id));
    }

    fn urls(&self) -> Vec<String> {
        self.state().tabs.values().map(|t| t.url.clone()).collect()
    }
}

#[test]
fn the_page_menu_names_and_searches_with_the_default_engine() {
    let h = harness();
    let page = h.open_active("https://page.example/");
    let engine_tab = h.app.engine_tab(&page).expect("the page is in the engine");

    h.engine_choice("google");
    let items = h.engine.simulate_context_menu(
        engine_tab,
        ContextMenuTarget::Selection("hello \n  world".into()),
    );
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].title, "Search Google for “hello world”");
    assert_eq!(
        items[0].replaces.as_deref(),
        Some("search"),
        "it takes the place of Chromium's own search item"
    );

    h.engine_choice("bing");
    let items = h.engine.simulate_context_menu(
        engine_tab,
        ContextMenuTarget::Selection("hello world".into()),
    );
    assert_eq!(
        items[0].title, "Search Bing for “hello world”",
        "a default changed while the app runs shows at once"
    );
    assert!(
        h.engine
            .simulate_context_menu(engine_tab, ContextMenuTarget::Selection("   ".into()))
            .is_empty()
    );
    assert!(
        h.engine
            .simulate_context_menu(
                engine_tab,
                ContextMenuTarget::Page("https://page.example/".into())
            )
            .is_empty()
    );

    let before = h.state().tabs.len();
    h.engine.emit(EngineEvent::ContextMenuCommand {
        tab: engine_tab,
        item: "search".into(),
        text: "hello world".into(),
        modifiers: json!({}),
    });
    h.pump();
    assert_eq!(h.state().tabs.len(), before + 1, "the search opens a tab");
    assert!(
        h.urls()
            .iter()
            .any(|url| url == "https://www.bing.com/search?q=hello%20world"
                || url == "https://www.bing.com/search?q=hello+world"),
        "the search uses the default engine: {:?}",
        h.urls()
    );
}
