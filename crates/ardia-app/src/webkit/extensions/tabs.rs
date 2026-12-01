use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use ardia_state::webkit_extensions::allows;
use ardia_state::{TabId, WindowId};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{NSArray, NSObject, NSObjectProtocol, NSSize, NSString, NSURL};
use objc2_web_kit::{
    WKWebExtensionContext, WKWebExtensionTab, WKWebExtensionTabChangedProperties,
    WKWebExtensionWindow, WKWebExtensionWindowType, WKWebView,
};

use super::host::Host;
use super::layout::ProfileLayout;

pub type Webs = HashMap<TabId, Retained<WKWebView>>;

#[derive(Default)]
pub struct Book {
    pub layout: ProfileLayout,
    tabs: HashMap<TabId, Retained<ExtensionTab>>,
    windows: HashMap<WindowId, Retained<ExtensionWindow>>,
    activated: HashMap<WindowId, TabId>,
    focused: Option<WindowId>,
}

#[derive(Clone, Default, PartialEq, Eq)]
struct Report {
    url: Option<String>,
    title: Option<String>,
    loading: bool,
}

pub struct TabIvars {
    host: Weak<Host>,
    tab: TabId,
    web: objc2::rc::Weak<WKWebView>,
    reported: RefCell<Report>,
}

pub struct WindowIvars {
    host: Weak<Host>,
    window: WindowId,
}

pub fn current_url(web: &WKWebView) -> Option<String> {
    unsafe { web.URL() }
        .and_then(|url| url.absoluteString())
        .map(|text| text.to_string())
}

fn report_of(web: &WKWebView) -> Report {
    Report {
        url: current_url(web),
        title: unsafe { web.title() }.map(|title| title.to_string()),
        loading: unsafe { web.isLoading() },
    }
}

fn changes(before: &Report, after: &Report) -> WKWebExtensionTabChangedProperties {
    let mut changed = WKWebExtensionTabChangedProperties::None;
    for (differs, property) in [
        (
            before.url != after.url,
            WKWebExtensionTabChangedProperties::URL,
        ),
        (
            before.title != after.title,
            WKWebExtensionTabChangedProperties::Title,
        ),
        (
            before.loading != after.loading,
            WKWebExtensionTabChangedProperties::Loading,
        ),
    ] {
        if differs {
            changed |= property;
        }
    }
    changed
}

fn visible_on_screen(web: &WKWebView) -> bool {
    unsafe {
        let window: *mut AnyObject = msg_send![web, window];
        let hidden: bool = msg_send![web, isHiddenOrHasHiddenAncestor];
        !window.is_null() && !hidden
    }
}

fn as_tab(tab: &Retained<ExtensionTab>) -> &ProtocolObject<dyn WKWebExtensionTab> {
    ProtocolObject::from_ref(&**tab)
}

fn as_window(window: &Retained<ExtensionWindow>) -> &ProtocolObject<dyn WKWebExtensionWindow> {
    ProtocolObject::from_ref(&**window)
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ArdiaGpuiExtensionTab"]
    #[ivars = TabIvars]
    pub struct ExtensionTab;

    unsafe impl NSObjectProtocol for ExtensionTab {}

    unsafe impl WKWebExtensionTab for ExtensionTab {
        #[unsafe(method_id(webViewForWebExtensionContext:))]
        unsafe fn web_view(&self, context: &WKWebExtensionContext) -> Option<Retained<WKWebView>> {
            self.accepted(context).map(|(_, web)| web)
        }

        #[unsafe(method_id(windowForWebExtensionContext:))]
        unsafe fn window(
            &self,
            context: &WKWebExtensionContext,
        ) -> Option<Retained<ProtocolObject<dyn WKWebExtensionWindow>>> {
            self.accepted(context)
                .and_then(|(host, _)| host.window_adapter_of(&self.ivars().tab))
                .map(ProtocolObject::from_retained)
        }

        #[unsafe(method_id(urlForWebExtensionContext:))]
        unsafe fn url(&self, context: &WKWebExtensionContext) -> Option<Retained<NSURL>> {
            self.accepted(context)
                .and_then(|(_, web)| unsafe { web.backForwardList().currentItem() })
                .map(|item| unsafe { item.URL() })
        }

        #[unsafe(method_id(titleForWebExtensionContext:))]
        unsafe fn title(&self, context: &WKWebExtensionContext) -> Option<Retained<NSString>> {
            self.accepted(context)
                .and_then(|(_, web)| unsafe { web.title() })
        }

        #[unsafe(method(isLoadingCompleteForWebExtensionContext:))]
        unsafe fn loading_complete(&self, context: &WKWebExtensionContext) -> bool {
            self.accepted(context)
                .is_some_and(|(_, web)| !unsafe { web.isLoading() })
        }

        #[unsafe(method(isSelectedForWebExtensionContext:))]
        unsafe fn selected(&self, context: &WKWebExtensionContext) -> bool {
            self.accepted(context)
                .is_some_and(|(host, _)| host.is_selected(&self.ivars().tab))
        }

        #[unsafe(method(sizeForWebExtensionContext:))]
        unsafe fn size(&self, context: &WKWebExtensionContext) -> NSSize {
            self.accepted(context)
                .map_or(NSSize::new(0.0, 0.0), |(_, web)| web.bounds().size)
        }

        #[unsafe(method(indexInWindowForWebExtensionContext:))]
        unsafe fn index_in_window(&self, context: &WKWebExtensionContext) -> usize {
            self.accepted(context)
                .and_then(|(host, _)| host.index_of(&self.ivars().tab))
                .unwrap_or(0)
        }

        #[unsafe(method(shouldBypassPermissionsForWebExtensionContext:))]
        unsafe fn bypasses_permissions(&self, _context: &WKWebExtensionContext) -> bool {
            false
        }

        #[unsafe(method(shouldGrantPermissionsOnUserGestureForWebExtensionContext:))]
        unsafe fn grants_on_gesture(&self, context: &WKWebExtensionContext) -> bool {
            self.gesture_allowed(context)
        }
    }
);

impl ExtensionTab {
    fn make(
        mtm: MainThreadMarker,
        host: &Rc<Host>,
        tab: TabId,
        web: &Retained<WKWebView>,
    ) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(TabIvars {
            host: Rc::downgrade(host),
            tab,
            web: objc2::rc::Weak::from_retained(web),
            reported: RefCell::new(report_of(web)),
        });
        unsafe { msg_send![super(this), init] }
    }

    pub fn tab(&self) -> &TabId {
        &self.ivars().tab
    }

    pub fn web(&self) -> Option<Retained<WKWebView>> {
        self.ivars().web.load()
    }

    fn live(&self) -> Option<(Rc<Host>, Retained<WKWebView>)> {
        let host = self.ivars().host.upgrade()?;
        let web = self.web()?;
        (host.holds(self) && host.takes(&web)).then_some((host, web))
    }

    fn accepted(&self, context: &WKWebExtensionContext) -> Option<(Rc<Host>, Retained<WKWebView>)> {
        self.live().filter(|(host, _)| host.owns(context))
    }

    pub fn on_screen(&self) -> bool {
        self.live()
            .is_some_and(|(host, web)| host.is_shown(&self.ivars().tab) && visible_on_screen(&web))
    }

    pub fn is_live(&self) -> bool {
        self.live().is_some()
    }

    pub fn gesture_allowed(&self, context: &WKWebExtensionContext) -> bool {
        let Some((host, web)) = self.accepted(context) else {
            return false;
        };
        let committed = unsafe { web.backForwardList().currentItem() }
            .and_then(|item| unsafe { item.URL() }.absoluteString())
            .map(|text| text.to_string());
        let (Some(committed), Some(shown)) = (committed, current_url(&web)) else {
            return false;
        };
        self.on_screen()
            && committed == shown
            && allows(&shown, &host.granted_origins(context), host.test())
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ArdiaGpuiExtensionWindow"]
    #[ivars = WindowIvars]
    pub struct ExtensionWindow;

    unsafe impl NSObjectProtocol for ExtensionWindow {}

    unsafe impl WKWebExtensionWindow for ExtensionWindow {
        #[unsafe(method_id(tabsForWebExtensionContext:))]
        unsafe fn tabs(
            &self,
            context: &WKWebExtensionContext,
        ) -> Retained<NSArray<ProtocolObject<dyn WKWebExtensionTab>>> {
            let tabs: Vec<Retained<ProtocolObject<dyn WKWebExtensionTab>>> = self
                .accepted(context)
                .map(|host| host.tabs_of(&self.ivars().window))
                .unwrap_or_default()
                .into_iter()
                .map(ProtocolObject::from_retained)
                .collect();
            NSArray::from_retained_slice(&tabs)
        }

        #[unsafe(method_id(activeTabForWebExtensionContext:))]
        unsafe fn active_tab(
            &self,
            context: &WKWebExtensionContext,
        ) -> Option<Retained<ProtocolObject<dyn WKWebExtensionTab>>> {
            self.accepted(context)
                .and_then(|host| host.active_tab_of(&self.ivars().window, context))
                .map(ProtocolObject::from_retained)
        }

        #[unsafe(method(isPrivateForWebExtensionContext:))]
        unsafe fn private(&self, _context: &WKWebExtensionContext) -> bool {
            false
        }

        #[unsafe(method(windowTypeForWebExtensionContext:))]
        unsafe fn kind(&self, _context: &WKWebExtensionContext) -> WKWebExtensionWindowType {
            WKWebExtensionWindowType::Normal
        }
    }
);

impl ExtensionWindow {
    fn make(mtm: MainThreadMarker, host: &Rc<Host>, window: WindowId) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(WindowIvars {
            host: Rc::downgrade(host),
            window,
        });
        unsafe { msg_send![super(this), init] }
    }

    pub fn window_id(&self) -> &WindowId {
        &self.ivars().window
    }

    fn accepted(&self, context: &WKWebExtensionContext) -> Option<Rc<Host>> {
        self.ivars()
            .host
            .upgrade()
            .filter(|host| host.owns(context))
    }
}

impl Host {
    pub fn takes(&self, web: &WKWebView) -> bool {
        unsafe { web.configuration().webExtensionController() }
            .is_some_and(|controller| std::ptr::eq(&*controller, &*self.controller))
    }

    pub fn holds(&self, tab: &ExtensionTab) -> bool {
        self.book()
            .borrow()
            .tabs
            .get(tab.tab())
            .is_some_and(|held| std::ptr::eq(&**held, tab))
    }

    pub fn tab_adapter(&self, tab: &TabId) -> Option<Retained<ExtensionTab>> {
        self.book().borrow().tabs.get(tab).cloned()
    }

    pub fn adapters(&self) -> Vec<Retained<ExtensionTab>> {
        self.book().borrow().tabs.values().cloned().collect()
    }

    pub fn window_adapter(&self, window: &WindowId) -> Option<Retained<ExtensionWindow>> {
        self.book().borrow().windows.get(window).cloned()
    }

    pub fn window_adapter_of(&self, tab: &TabId) -> Option<Retained<ExtensionWindow>> {
        let book = self.book().borrow();
        let window = book.layout.window_of(tab)?;
        book.windows.get(&window.id).cloned()
    }

    pub fn open_windows(&self) -> Vec<Retained<ExtensionWindow>> {
        let book = self.book().borrow();
        book.layout
            .windows
            .iter()
            .filter_map(|window| book.windows.get(&window.id).cloned())
            .collect()
    }

    pub fn focused_window(&self) -> Option<Retained<ExtensionWindow>> {
        let focused = self.book().borrow().focused.clone()?;
        self.window_adapter(&focused)
    }

    pub fn tabs_of(&self, window: &WindowId) -> Vec<Retained<ExtensionTab>> {
        let book = self.book().borrow();
        book.layout
            .window(window)
            .map(|window| {
                window
                    .tabs
                    .iter()
                    .filter_map(|tab| book.tabs.get(tab).cloned())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn index_of(&self, tab: &TabId) -> Option<usize> {
        let window = self.book().borrow().layout.window_of(tab)?.id.clone();
        self.tabs_of(&window)
            .iter()
            .position(|found| found.tab() == tab)
    }

    fn is_selected(&self, tab: &TabId) -> bool {
        self.book()
            .borrow()
            .layout
            .window_of(tab)
            .is_some_and(|window| window.active.as_ref() == Some(tab))
    }

    pub fn is_shown(&self, tab: &TabId) -> bool {
        self.book()
            .borrow()
            .layout
            .window_of(tab)
            .is_some_and(|window| window.shows_profile && window.active.as_ref() == Some(tab))
    }

    fn active_tab_of(
        &self,
        window: &WindowId,
        context: &WKWebExtensionContext,
    ) -> Option<Retained<ExtensionTab>> {
        if let Some(target) = self.popup_target(context)
            && self
                .book()
                .borrow()
                .layout
                .window_of(target.tab())
                .is_some_and(|found| found.id == *window)
            && target.on_screen()
        {
            return Some(target);
        }
        let active = self.book().borrow().layout.window(window)?.active.clone();
        active
            .and_then(|tab| self.tab_adapter(&tab))
            .or_else(|| self.tabs_of(window).into_iter().next())
    }

    fn detach(&self, tabs: &[TabId], closing: &dyn Fn(&WindowId) -> bool) {
        for tab in tabs {
            let (adapter, window) = {
                let mut book = self.book().borrow_mut();
                let window = book.layout.window_of(tab).map(|window| window.id.clone());
                book.activated.retain(|_, active| active != tab);
                (book.tabs.remove(tab), window)
            };
            let Some(adapter) = adapter else {
                continue;
            };
            self.tab_left(&adapter);
            for context in self.contexts() {
                unsafe { context.clearUserGestureInTab(as_tab(&adapter)) };
            }
            let window_closing = window.is_some_and(|window| closing(&window));
            unsafe {
                self.controller
                    .didCloseTab_windowIsClosing(as_tab(&adapter), window_closing);
            }
        }
    }

    fn close_windows(&self, kept: &dyn Fn(&WindowId) -> bool) {
        let closed: Vec<Retained<ExtensionWindow>> = {
            let mut book = self.book().borrow_mut();
            let gone: Vec<WindowId> = book
                .windows
                .keys()
                .filter(|window| !kept(window))
                .cloned()
                .collect();
            gone.iter()
                .filter_map(|window| {
                    book.activated.remove(window);
                    book.windows.remove(window)
                })
                .collect()
        };
        for window in closed {
            unsafe { self.controller.didCloseWindow(as_window(&window)) };
        }
    }

    pub fn sync(self: &Rc<Self>, mut layout: ProfileLayout, mut webs: Webs) {
        if self.gone() {
            return;
        }
        webs.retain(|_, web| self.takes(web));
        for window in &mut layout.windows {
            window.tabs.retain(|tab| webs.contains_key(tab));
            window.active = window.active.take().filter(|tab| window.tabs.contains(tab));
        }
        layout.windows.retain(|window| !window.tabs.is_empty());
        layout.focused = layout
            .focused
            .take()
            .filter(|focused| layout.windows.iter().any(|window| window.id == *focused));
        let stale: Vec<TabId> = {
            let book = self.book().borrow();
            book.tabs
                .iter()
                .filter(|(tab, adapter)| {
                    let same_page = adapter.web().is_some_and(|held| {
                        webs.get(*tab)
                            .is_some_and(|now| std::ptr::eq(&*held, &**now))
                    });
                    let same_window = book.layout.window_of(tab).map(|window| &window.id)
                        == layout.window_of(tab).map(|window| &window.id);
                    !same_page || !same_window
                })
                .map(|(tab, _)| tab.clone())
                .collect()
        };
        self.detach(&stale, &|window| layout.window(window).is_none());
        self.book().borrow_mut().layout = layout.clone();
        for window in &layout.windows {
            if self.window_adapter(&window.id).is_none() {
                let adapter = ExtensionWindow::make(self.mtm, self, window.id.clone());
                self.book()
                    .borrow_mut()
                    .windows
                    .insert(window.id.clone(), adapter.clone());
                unsafe { self.controller.didOpenWindow(as_window(&adapter)) };
            }
        }
        for tab in layout.tabs() {
            if self.tab_adapter(tab).is_some() {
                continue;
            }
            let Some(web) = webs.get(tab) else {
                continue;
            };
            let adapter = ExtensionTab::make(self.mtm, self, tab.clone(), web);
            self.book()
                .borrow_mut()
                .tabs
                .insert(tab.clone(), adapter.clone());
            unsafe { self.controller.didOpenTab(as_tab(&adapter)) };
            self.tab_arrived(&adapter);
        }
        self.close_windows(&|window| layout.window(window).is_some());
        self.report_activations(&layout);
        self.report_focus(layout.focused);
        self.dismiss_popup_left_behind();
        self.pages_moved();
    }

    fn report_activations(&self, layout: &ProfileLayout) {
        for window in &layout.windows {
            let Some(active) = &window.active else {
                continue;
            };
            let (adapter, previous) = {
                let mut book = self.book().borrow_mut();
                if book.activated.get(&window.id) == Some(active) {
                    continue;
                }
                let Some(adapter) = book.tabs.get(active).cloned() else {
                    continue;
                };
                let previous = book
                    .activated
                    .insert(window.id.clone(), active.clone())
                    .and_then(|tab| book.tabs.get(&tab).cloned());
                (adapter, previous)
            };
            unsafe {
                self.controller.didActivateTab_previousActiveTab(
                    as_tab(&adapter),
                    previous.as_ref().map(as_tab),
                );
                self.controller
                    .didSelectTabs(&NSArray::from_retained_slice(&[
                        ProtocolObject::from_retained(adapter),
                    ]));
                if let Some(previous) = previous {
                    self.controller
                        .didDeselectTabs(&NSArray::from_retained_slice(&[
                            ProtocolObject::from_retained(previous),
                        ]));
                }
            }
        }
    }

    fn report_focus(&self, focused: Option<WindowId>) {
        {
            let mut book = self.book().borrow_mut();
            if book.focused == focused {
                return;
            }
            book.focused.clone_from(&focused);
        }
        let adapter = focused.and_then(|window| self.window_adapter(&window));
        unsafe {
            self.controller
                .didFocusWindow(adapter.as_ref().map(as_window));
        }
    }

    pub fn changed(&self, tab: &TabId) {
        let Some(adapter) = self.tab_adapter(tab) else {
            return;
        };
        let Some((_, web)) = adapter.live() else {
            return;
        };
        let now = report_of(&web);
        let before = adapter.ivars().reported.replace(now.clone());
        let changed = changes(&before, &now);
        if changed.is_empty() {
            return;
        }
        if before.url != now.url {
            self.tab_navigated(&adapter);
        }
        unsafe {
            self.controller
                .didChangeTabProperties_forTab(changed, as_tab(&adapter));
        }
        self.pages_moved();
    }

    pub fn closed(&self, web: &WKWebView) {
        let tabs: Vec<TabId> = self
            .adapters()
            .iter()
            .filter(|adapter| adapter.web().is_none_or(|held| std::ptr::eq(&*held, web)))
            .map(|adapter| adapter.tab().clone())
            .collect();
        if tabs.is_empty() {
            return;
        }
        let left = |window: &WindowId| {
            self.book()
                .borrow()
                .layout
                .window(window)
                .is_some_and(|found| found.tabs.iter().all(|tab| tabs.contains(tab)))
        };
        self.detach(&tabs, &left);
        let kept: Vec<WindowId> = {
            let mut book = self.book().borrow_mut();
            for window in &mut book.layout.windows {
                window.tabs.retain(|tab| !tabs.contains(tab));
                window.active = window.active.take().filter(|tab| window.tabs.contains(tab));
            }
            book.layout.windows.retain(|window| !window.tabs.is_empty());
            book.layout
                .windows
                .iter()
                .map(|window| window.id.clone())
                .collect()
        };
        self.close_windows(&|window| kept.contains(window));
        self.pages_moved();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_differs_is_reported_as_changed() {
        let before = Report {
            url: Some("https://a.test/".into()),
            title: Some("A".into()),
            loading: false,
        };
        assert!(changes(&before, &before.clone()).is_empty());
        let loading = Report {
            loading: true,
            ..before.clone()
        };
        assert_eq!(
            changes(&before, &loading),
            WKWebExtensionTabChangedProperties::Loading
        );
        let moved = Report {
            url: Some("https://b.test/".into()),
            title: None,
            loading: false,
        };
        assert_eq!(
            changes(&before, &moved),
            WKWebExtensionTabChangedProperties::URL | WKWebExtensionTabChangedProperties::Title
        );
    }
}
