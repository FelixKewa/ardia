use std::sync::Arc;

use ardia_state::model::PageEngine;
use ardia_state::webkit_extensions::WebKitExtensionRow;
use ardia_state::windows::ToastKind;
use ardia_state::{TabId, WindowId};
use ardia_ui::host_data::{ExtensionItem, ExtensionList};

use super::POPUP_CLOSED;
use crate::coordinator::AppCoordinator;

fn items(rows: Vec<WebKitExtensionRow>, ready: bool) -> Vec<ExtensionItem> {
    rows.into_iter()
        .filter(|row| row.enabled && row.loaded)
        .zip(0u32..)
        .map(|(row, index)| ExtensionItem {
            icon: row.icon.as_deref().and_then(crate::extensions::image_of),
            id: row.id,
            name: row.name,
            enabled: true,
            pinned: true,
            pinned_index: Some(index),
            has_action: true,
            action_enabled: ready,
            webkit: true,
            ..ExtensionItem::default()
        })
        .collect()
}

impl AppCoordinator {
    pub(crate) fn webkit_toolbar(
        &self,
        window: &WindowId,
        shown: Option<&TabId>,
    ) -> Option<ExtensionList> {
        let state = self.store().snapshot();
        let listed = state.tab(shown?.as_str())?;
        if self.page_engine_of(&state, &listed.id) != PageEngine::Webkit {
            return None;
        }
        let private = listed.is_incognito()
            || state
                .window(window.as_str())
                .is_none_or(|window| window.profile_id.is_incognito());
        let rows = match self.webkit_extension_profile(&listed.profile_id) {
            Ok(profile) if !private => super::rows(&profile),
            _ => Vec::new(),
        };
        Some(ExtensionList {
            profile: Some(if listed.profile_id.is_incognito() {
                listed.profile_id.incognito_original()
            } else {
                listed.profile_id.clone()
            }),
            loaded: true,
            items: Arc::new(items(rows, crate::webkit::page::has(&listed.id))),
        })
    }

    pub(crate) fn run_webkit_extension_action(&self, tab: &TabId, id: &str) -> bool {
        let state = self.store().snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            return false;
        };
        if self.page_engine_of(&state, tab) != PageEngine::Webkit {
            return false;
        }
        if listed.is_incognito() {
            return true;
        }
        match self.webkit_extension_profile(&listed.profile_id) {
            Ok(profile) => {
                let me = self.weak();
                super::show(
                    &profile,
                    id,
                    tab,
                    Box::new(move |shown| {
                        if let Err(problem) = shown
                            && problem != POPUP_CLOSED
                            && let Some(me) = me.upgrade()
                        {
                            me.post(move |c| c.notify(ToastKind::Error, problem));
                        }
                    }),
                );
            }
            Err(problem) => self.notify(ToastKind::Error, problem),
        }
        true
    }

    pub(crate) fn is_webkit_toolbar_item(&self, window: &WindowId, id: &str) -> bool {
        self.extension_list(window)
            .items
            .iter()
            .any(|item| item.webkit && item.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, enabled: bool, loaded: bool) -> WebKitExtensionRow {
        WebKitExtensionRow {
            id: id.to_owned(),
            name: format!("Name {id}"),
            enabled,
            loaded,
            ..WebKitExtensionRow::default()
        }
    }

    #[test]
    fn only_loaded_extensions_are_pinned_in_list_order() {
        let rows = vec![
            row("off", false, false),
            row("first", true, true),
            row("starting", true, false),
            row("second", true, true),
        ];
        let shown = items(rows, true);
        let ids: Vec<(&str, Option<u32>)> = shown
            .iter()
            .map(|item| (item.id.as_str(), item.pinned_index))
            .collect();
        assert_eq!(ids, [("first", Some(0)), ("second", Some(1))]);
        assert!(
            shown.iter().all(|item| {
                item.webkit && item.pinned && item.action_enabled && !item.may_modify
            })
        );
        assert_eq!(shown[0].tooltip(), "Name first");
        assert!(!items(vec![row("first", true, true)], false)[0].action_enabled);
    }
}
