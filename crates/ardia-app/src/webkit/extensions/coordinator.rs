use std::rc::Rc;

use ardia_state::{BrowserState, ProfileId, TabId};

use super::{Environment, NO_SUCH_PROFILE, UNSUPPORTED_SYSTEM};
use crate::coordinator::AppCoordinator;

fn data_unused(state: &BrowserState, key: &str) -> bool {
    state
        .profiles
        .values()
        .all(|profile| profile.engine_profile() != key)
}

impl AppCoordinator {
    pub(crate) fn prepare_webkit_extensions(&self) -> bool {
        if !self.offers_webkit() || !super::available() {
            return false;
        }
        let Some(data_dir) = self.config.data_dir.clone() else {
            return false;
        };
        let me = self.weak();
        let listed = self.weak();
        #[cfg(target_os = "macos")]
        let opener = self.weak();
        super::init(Environment {
            data_dir: data_dir.join("Chromium"),
            test: crate::cli::test_hooks_allowed(self.config.scratch),
            background: self.config.background,
            spawn: Rc::new(move |task| {
                if let Some(me) = me.upgrade() {
                    me.spawn(task);
                }
            }),
            listed: Rc::new(move || {
                if let Some(me) = listed.upgrade() {
                    me.refresh_snapshots();
                }
            }),
            #[cfg(target_os = "macos")]
            open_tab: Rc::new(move |request| opener.upgrade()?.open_extension_tab(request)),
        });
        true
    }

    pub(crate) fn webkit_extension_profile(&self, profile: &ProfileId) -> Result<String, String> {
        if !self.prepare_webkit_extensions() {
            return Err(UNSUPPORTED_SYSTEM.to_owned());
        }
        let state = self.store().snapshot();
        if profile.is_incognito() || state.profile(profile.as_str()).is_none() {
            return Err(NO_SUCH_PROFILE.to_owned());
        }
        Ok(state.engine_profile(profile))
    }

    pub(crate) fn forget_orphaned_webkit_extensions(&self) {
        for key in &self.store().snapshot().persisted.orphaned_profile_data {
            self.forget_webkit_extensions(key);
        }
    }

    pub(crate) fn forget_webkit_extensions(&self, key: &str) {
        if !data_unused(&self.store().snapshot(), key) || !self.prepare_webkit_extensions() {
            return;
        }
        super::forget_profile(
            key,
            Box::new(|removed| {
                if !removed {
                    log::warn!("a deleted profile's WebKit extension data may remain");
                }
            }),
        );
    }

    pub(crate) fn sync_webkit_extensions(&self) {
        if !super::has_hosts() {
            return;
        }
        #[cfg(target_os = "macos")]
        {
            let state = self.store().snapshot();
            super::sync(|profile| {
                let layout = super::layout::profile_layout(&state, profile, &|tab| {
                    crate::webkit::page::has(tab)
                });
                let webs = layout
                    .tabs()
                    .filter_map(|tab| {
                        crate::webkit::page::web_of(tab).map(|web| (tab.clone(), web))
                    })
                    .collect();
                (layout, webs)
            });
        }
    }

    pub(crate) fn webkit_extension_page_changed(&self, tab: &TabId) {
        super::changed(tab);
    }

    #[cfg(target_os = "macos")]
    fn open_extension_tab(&self, request: super::TabRequest) -> Option<super::OpenedTab> {
        let state = self.store().snapshot();
        let opener = state.tab(request.opener.as_str()).filter(|opener| {
            !opener.is_incognito() && state.engine_profile(&opener.profile_id) == request.profile
        })?;
        let (window, profile) = (opener.window_id.clone(), opener.profile_id.clone());
        let (held, web) = crate::webkit::page::hold_worker_window(&request.profile)?;
        crate::webkit::page::load_worker_window(&web, request.url.clone(), |_| {});
        let offered = held.clone();
        self.post(move |c| {
            c.adopt_held_tab(
                window,
                profile,
                Some(request.opener),
                &offered,
                request.url,
                request.background,
            );
        });
        Some(super::OpenedTab {
            web,
            discard: Box::new(move || crate::webkit::page::drop_held(&held)),
        })
    }
}

#[cfg(test)]
mod tests {
    use ardia_state::persistence::session::{LoadOptions, SessionData};
    use ardia_state::{Action, BrowserStore, IdGen};

    use super::*;

    fn profile(store: &BrowserStore, name: &str) -> ProfileId {
        store
            .dispatch(Action::CreateProfile {
                name: name.into(),
                color: None,
                icon: None,
            })
            .expect("a profile");
        store
            .snapshot()
            .profile_order
            .last()
            .cloned()
            .expect("an id")
    }

    #[test]
    fn data_another_profile_still_uses_is_never_forgotten() {
        let store = BrowserStore::in_memory(
            BrowserState::from_session(
                SessionData::fresh(LoadOptions::default()),
                1_795_000_000_000,
            ),
            IdGen::with_launch("wkxf"),
        );
        let work = profile(&store, "Work");
        let twin = profile(&store, "Twin");
        store
            .dispatch(Action::ShareProfileData {
                profile: twin.clone(),
                with: work.clone(),
            })
            .expect("shared");
        let key = store.snapshot().engine_profile(&work);
        assert_eq!(store.snapshot().engine_profile(&twin), key);
        for (deleted, unused) in [(work, false), (twin, true)] {
            store
                .dispatch(Action::DeleteProfile { profile: deleted })
                .expect("deleted");
            assert_eq!(data_unused(&store.snapshot(), &key), unused);
        }
        assert!(!data_unused(&store.snapshot(), ""));
    }
}
