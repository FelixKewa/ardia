use ardia_state::windows::WindowKind;
use ardia_state::{BrowserState, TabId, WindowId};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowLayout {
    pub id: WindowId,
    pub tabs: Vec<TabId>,
    pub active: Option<TabId>,
    pub shows_profile: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProfileLayout {
    pub windows: Vec<WindowLayout>,
    pub focused: Option<WindowId>,
}

impl ProfileLayout {
    pub fn window(&self, id: &WindowId) -> Option<&WindowLayout> {
        self.windows.iter().find(|window| window.id == *id)
    }

    pub fn window_of(&self, tab: &TabId) -> Option<&WindowLayout> {
        self.windows.iter().find(|window| window.tabs.contains(tab))
    }

    pub fn tabs(&self) -> impl Iterator<Item = &TabId> {
        self.windows.iter().flat_map(|window| window.tabs.iter())
    }
}

pub fn profile_layout(
    state: &BrowserState,
    profile: &str,
    live: &dyn Fn(&TabId) -> bool,
) -> ProfileLayout {
    if !super::takes_extensions(profile) {
        return ProfileLayout::default();
    }
    let focused = state.focus_order.first().cloned();
    let mut windows: Vec<WindowLayout> = state
        .windows
        .values()
        .filter(|window| window.kind.has_tabs() && window.kind != WindowKind::Incognito)
        .filter_map(|window| {
            let tabs: Vec<TabId> = window
                .tab_ids
                .iter()
                .filter(|id| {
                    state.tab(id.as_str()).is_some_and(|tab| {
                        !tab.is_incognito() && state.engine_profile(&tab.profile_id) == profile
                    }) && live(id)
                })
                .cloned()
                .collect();
            if tabs.is_empty() {
                return None;
            }
            let shows_profile = state.engine_profile(&window.profile_id) == profile;
            let active = window
                .active_tab()
                .filter(|_| shows_profile)
                .into_iter()
                .chain(window.active_tab_ids.values())
                .find(|id| tabs.contains(id))
                .cloned();
            Some(WindowLayout {
                id: window.id.clone(),
                tabs,
                active,
                shows_profile,
            })
        })
        .collect();
    windows.sort_by_key(|window| Some(&window.id) != focused.as_ref());
    let focused = focused.filter(|id| windows.iter().any(|window| window.id == *id));
    ProfileLayout { windows, focused }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use ardia_state::persistence::session::{LoadOptions, SessionData};
    use ardia_state::{Action, BrowserStore, IdGen, NewTab, ProfileId};

    use super::*;

    fn store() -> BrowserStore {
        let store = BrowserStore::in_memory(
            BrowserState::from_session(
                SessionData::fresh(LoadOptions::default()),
                1_795_000_000_000,
            ),
            IdGen::with_launch("wkx"),
        );
        store
            .dispatch(Action::OpenLastWindowOrNew)
            .expect("a window");
        store
    }

    fn window(store: &BrowserStore, kind: WindowKind) -> WindowId {
        store
            .dispatch(Action::OpenWindow {
                kind,
                profile: None,
                url: Some("https://first.test/".into()),
                frame: None,
            })
            .expect("a window")
            .window
            .expect("an id")
    }

    fn tab(store: &BrowserStore, window: &WindowId, profile: &ProfileId) -> TabId {
        store
            .dispatch(Action::NewTab {
                window: window.clone(),
                tab: NewTab {
                    url: Some("https://page.test/".into()),
                    profile: Some(profile.clone()),
                    ..NewTab::default()
                },
            })
            .expect("a tab")
            .tab
            .expect("an id")
    }

    fn work(store: &BrowserStore) -> ProfileId {
        store
            .dispatch(Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .expect("a profile");
        store
            .snapshot()
            .profile_order
            .last()
            .cloned()
            .expect("a profile")
    }

    fn only<'a>(tabs: &'a [&TabId]) -> impl Fn(&TabId) -> bool + 'a {
        let live: HashSet<&TabId> = tabs.iter().copied().collect();
        move |id| live.contains(id)
    }

    #[test]
    fn a_window_lists_its_profiles_live_pages_in_tab_order() {
        let store = store();
        let main = store.snapshot().window_order[0].clone();
        let personal = store.snapshot().windows[&main].profile_id.clone();
        let work = work(&store);
        let first = tab(&store, &main, &personal);
        let asleep = tab(&store, &main, &personal);
        let second = tab(&store, &main, &personal);
        let other = tab(&store, &main, &work);
        let state = store.snapshot();
        let layout = profile_layout(&state, "", &only(&[&second, &other, &first]));
        assert_eq!(layout.windows.len(), 1);
        assert_eq!(layout.windows[0].tabs, [first.clone(), second.clone()]);
        assert!(layout.window_of(&asleep).is_none());
        let theirs = state.engine_profile(&work);
        let layout = profile_layout(&state, &theirs, &only(&[&second, &other, &first]));
        assert_eq!(layout.tabs().collect::<Vec<_>>(), [&other]);
    }

    #[test]
    fn the_active_tab_is_the_windows_even_while_it_shows_another_profile() {
        let store = store();
        let main = store.snapshot().window_order[0].clone();
        let personal = store.snapshot().windows[&main].profile_id.clone();
        let work = work(&store);
        let first = tab(&store, &main, &personal);
        let second = tab(&store, &main, &personal);
        store
            .dispatch(Action::ActivateTab { tab: first.clone() })
            .expect("selected");
        let live = [&first, &second];
        let shown = profile_layout(&store.snapshot(), "", &only(&live));
        assert_eq!(shown.windows[0].active.as_ref(), Some(&first));
        assert!(shown.windows[0].shows_profile);
        store
            .dispatch(Action::SwitchProfile {
                window: main,
                profile: work,
            })
            .expect("switched");
        let hidden = profile_layout(&store.snapshot(), "", &only(&live));
        assert_eq!(hidden.windows[0].active.as_ref(), Some(&first));
        assert!(!hidden.windows[0].shows_profile);
        let none = profile_layout(&store.snapshot(), "", &only(&[&second]));
        assert_eq!(none.windows[0].active, None);
    }

    #[test]
    fn the_focused_window_comes_first_and_only_tabbed_regular_windows_count() {
        let store = store();
        let main = store.snapshot().window_order[0].clone();
        let personal = store.snapshot().windows[&main].profile_id.clone();
        let first = tab(&store, &main, &personal);
        let other = window(&store, WindowKind::Main);
        let second = tab(&store, &other, &personal);
        let little = window(&store, WindowKind::LittleArdia);
        let private = window(&store, WindowKind::Incognito);
        let everything = |_: &TabId| true;
        for focused in [&main, &other] {
            store
                .dispatch(Action::FocusWindow {
                    window: focused.clone(),
                })
                .expect("focused");
            let layout = profile_layout(&store.snapshot(), "", &everything);
            assert_eq!(layout.windows[0].id, *focused);
            assert_eq!(layout.focused.as_ref(), Some(focused));
            assert_eq!(layout.windows.len(), 3, "{:?}", layout.windows);
            assert!(layout.window(&little).is_some() && layout.window(&private).is_none());
        }
        store
            .dispatch(Action::FocusWindow {
                window: private.clone(),
            })
            .expect("focused");
        let state = store.snapshot();
        assert_eq!(profile_layout(&state, "", &everything).focused, None);
        let hidden = state.engine_profile(&state.windows[&private].profile_id);
        assert_eq!(
            profile_layout(&state, &hidden, &everything),
            ProfileLayout::default()
        );
        let layout = profile_layout(&state, "", &only(&[&first]));
        assert_eq!(layout.tabs().collect::<Vec<_>>(), [&first]);
        assert!(layout.window_of(&second).is_none());
    }
}
