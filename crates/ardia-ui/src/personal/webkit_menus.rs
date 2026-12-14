use ardia_state::ProfileId;
use ardia_state::model::PageEngine;
use ardia_state::windows::WindowKind;

use crate::host_data::ExtensionItem;
use crate::msg::Msg;
use crate::popovers::context_menu::{MenuEntry, MenuItem, sections};
use crate::primitives::icons::Icon;
use crate::window::chrome::Chrome;

const MANAGE_WEBKIT: &str = "Manage WebKit Extensions…";

pub fn overflow_entries(c: &Chrome) -> Option<Vec<MenuEntry>> {
    webkit_profile(c).map(|profile| webkit_entries(c, profile))
}

fn webkit_profile<'a>(c: &Chrome<'a>) -> Option<&'a ProfileId> {
    c.active
        .filter(|tab| {
            ardia_state::engines::tab_engine(c.state, tab.id.as_str()) == PageEngine::Webkit
        })
        .map(|tab| &tab.profile_id)
}

fn webkit_entries(c: &Chrome, profile: &ProfileId) -> Vec<MenuEntry> {
    if c.window.kind == WindowKind::Incognito || profile.is_incognito() {
        return Vec::new();
    }
    let list = c.host.extensions(&c.window.id);
    let loaded: Vec<&ExtensionItem> = list.menu().into_iter().filter(|item| item.webkit).collect();
    sections(vec![
        listed_entries(c, &loaded),
        vec![
            MenuItem::new("manage", MANAGE_WEBKIT)
                .symbol("puzzlepiece.extension")
                .msg(Msg::ProfileSettings(profile.clone()))
                .entry(),
        ],
    ])
}

fn listed_entries(c: &Chrome, items: &[&ExtensionItem]) -> Vec<MenuEntry> {
    let tab = c.active.map(|tab| tab.id.clone());
    items
        .iter()
        .map(|item| {
            let mut row = MenuItem::new(format!("extension:{}", item.id), item.name.clone())
                .icon(Icon::PuzzleExtension);
            row.image = item.icon.clone();
            match &tab {
                Some(tab) => row
                    .msg(Msg::Extension {
                        tab: tab.clone(),
                        extension: item.id.clone(),
                    })
                    .entry(),
                None => row.enabled(false).entry(),
            }
        })
        .collect()
}
