use std::rc::Rc;
use std::time::Duration;

use ardia_state::TabId;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2_app_kit::{NSPopover, NSPopoverBehavior, NSPopoverDelegate};
use objc2_foundation::{NSPoint, NSRect, NSRectEdge, NSSize};
use objc2_web_kit::{WKWebExtensionAction, WKWebExtensionContext, WKWebView};

use super::host::Host;
use super::tabs::ExtensionTab;
use super::{POPUP_CLOSED, Shown};

pub const READY_WAIT: Duration = Duration::from_secs(15);
pub type ShownPopup = (Retained<NSPopover>, Retained<WKWebView>);
const NEEDS_TAB: &str =
    "Select an approved WebKit page in this profile before opening the extension.";
pub const OPEN_FROM_TAB: &str = "Open this extension from its selected, approved WebKit tab.";
const NOT_READY: &str = "The extension popup did not become ready.";
const HIDDEN: &str = "Extension popups are not presented by background test instances.";

pub struct Popup {
    token: u64,
    context: Retained<WKWebExtensionContext>,
    action: Retained<WKWebExtensionAction>,
    pub tab: Retained<ExtensionTab>,
    reply: Option<Shown>,
    popover: Option<Retained<NSPopover>>,
}

fn same<A: ?Sized, B: ?Sized>(left: &A, right: &B) -> bool {
    std::ptr::addr_eq(std::ptr::from_ref(left), std::ptr::from_ref(right))
}

impl Host {
    pub fn show(self: &Rc<Self>, id: &str, tab: &TabId, done: Shown) {
        let found = self
            .context(id)
            .filter(|context| self.owns(context))
            .zip(self.tab_adapter(tab))
            .filter(|(context, adapter)| adapter.gesture_allowed(context));
        let Some((context, adapter)) = found else {
            return done(Err(NEEDS_TAB.to_owned()));
        };
        self.close_popup(POPUP_CLOSED);
        let proto = ProtocolObject::from_ref(&*adapter);
        let Some(action) = (unsafe { context.actionForTab(Some(proto)) }) else {
            return done(Err(NEEDS_TAB.to_owned()));
        };
        if !unsafe { action.presentsPopup() } {
            unsafe { context.performActionForTab(Some(proto)) };
            return done(Ok(false));
        }
        let token = self.next_popup();
        self.popup().borrow_mut().replace(Popup {
            token,
            context: context.clone(),
            action,
            tab: adapter.clone(),
            reply: Some(done),
            popover: None,
        });
        unsafe { context.performActionForTab(Some(ProtocolObject::from_ref(&*adapter))) };
        let host = Rc::downgrade(self);
        self.spawn(async move {
            let _ = crate::control_ops::targets::timer(READY_WAIT).await;
            let Some(host) = host.upgrade() else {
                return;
            };
            let waiting = host
                .popup()
                .borrow()
                .as_ref()
                .is_some_and(|popup| popup.token == token && popup.reply.is_some());
            if waiting {
                host.close_popup(NOT_READY);
            }
        });
    }

    pub fn close_popup(&self, reason: &str) {
        let Some(popup) = self.popup().borrow_mut().take() else {
            return;
        };
        if let Some(popover) = &popup.popover {
            popover.setDelegate(None);
        }
        unsafe { popup.action.closePopup() };
        if let Some(reply) = popup.reply {
            reply(Err(reason.to_owned()));
        }
    }

    pub fn dismiss_popup(&self) {
        self.close_popup(POPUP_CLOSED);
    }

    pub fn popover_closed(&self, closed: Option<&AnyObject>) {
        let ours = self.popup().borrow().as_ref().is_some_and(|popup| {
            popup
                .popover
                .as_ref()
                .zip(closed)
                .is_some_and(|(popover, closed)| same(&**popover, closed))
        });
        if ours {
            self.close_popup(POPUP_CLOSED);
        }
    }

    pub fn shown_popup(&self) -> Option<ShownPopup> {
        let popup = self.popup().borrow();
        let popup = popup.as_ref()?;
        let popover = popup.popover.clone()?;
        let web = unsafe { popup.action.popupWebView() }?;
        Some((popover, web))
    }

    pub fn popup_target(&self, context: &WKWebExtensionContext) -> Option<Retained<ExtensionTab>> {
        self.popup()
            .borrow()
            .as_ref()
            .filter(|popup| same(&*popup.context, context))
            .map(|popup| popup.tab.clone())
    }

    pub fn popup_open_on(&self, tab: &ExtensionTab) -> bool {
        self.popup()
            .borrow()
            .as_ref()
            .is_some_and(|popup| same(&*popup.tab, tab))
    }

    pub fn dismiss_popup_left_behind(&self) {
        let tab = self
            .popup()
            .borrow()
            .as_ref()
            .map(|popup| popup.tab.clone());
        if tab.is_some_and(|tab| !self.is_shown(tab.tab())) {
            self.dismiss_popup();
        }
    }

    pub fn present(
        self: &Rc<Self>,
        action: &WKWebExtensionAction,
        context: &WKWebExtensionContext,
        delegate: &ProtocolObject<dyn NSPopoverDelegate>,
    ) -> Result<(), String> {
        let held = self
            .popup()
            .borrow()
            .as_ref()
            .filter(|popup| same(&*popup.action, action))
            .map(|popup| {
                let waiting = same(&*popup.context, context) && popup.reply.is_some();
                waiting.then(|| popup.tab.clone())
            });
        let ours = held.is_some();
        let target = held.flatten().filter(|tab| {
            self.owns(context)
                && tab.gesture_allowed(context)
                && unsafe { action.associatedTab() }.is_some_and(|found| same(&*found, &**tab))
        });
        let shown = target
            .and_then(|tab| tab.web())
            .and_then(|web| unsafe { action.popupPopover() }.map(|popover| (web, popover)));
        let Some((web, popover)) = shown else {
            if ours {
                self.close_popup(OPEN_FROM_TAB);
            } else {
                unsafe { action.closePopup() };
            }
            return Err(OPEN_FROM_TAB.to_owned());
        };
        if self.background() {
            self.close_popup(HIDDEN);
            return Err(HIDDEN.to_owned());
        }
        popover.setBehavior(NSPopoverBehavior::Transient);
        popover.setAnimates(false);
        let bounds = web.bounds();
        let anchor = NSRect::new(
            NSPoint::new((bounds.origin.x + bounds.size.width - 44.0).max(0.0), 0.0),
            NSSize::new(32.0, 1.0),
        );
        let reply = {
            let mut popup = self.popup().borrow_mut();
            let Some(popup) = popup.as_mut() else {
                return Err(POPUP_CLOSED.to_owned());
            };
            popup.popover = Some(popover.clone());
            popup.reply.take()
        };
        popover.setDelegate(Some(delegate));
        popover.showRelativeToRect_ofView_preferredEdge(anchor, &web, NSRectEdge::MaxY);
        if let Some(reply) = reply {
            reply(Ok(true));
        }
        Ok(())
    }
}
