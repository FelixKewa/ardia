use std::ptr::NonNull;
use std::rc::{Rc, Weak};
use std::time::Duration;

use ardia_state::webkit_extensions::allows;
use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send};
use objc2_app_kit::NSPopoverDelegate;
use objc2_foundation::{
    NSArray, NSDate, NSDictionary, NSError, NSLocalizedDescriptionKey, NSNotification, NSObject,
    NSObjectProtocol, NSSet, NSString, NSURL,
};
use objc2_web_kit::{
    WKWebExtensionAction, WKWebExtensionContext, WKWebExtensionController,
    WKWebExtensionControllerDelegate, WKWebExtensionMatchPattern, WKWebExtensionPermission,
    WKWebExtensionTab, WKWebExtensionTabConfiguration, WKWebExtensionWindow,
};

use super::host::Host;
use super::tabs::ExtensionTab;
use super::{TabRequest, popup};
use crate::counted::Counted;

pub const ADOPTION_WAIT: Duration = Duration::from_secs(10);
const NEEDS_POPUP: &str =
    "Opening extension tabs requires its active popup and an approved HTTPS destination.";
const NOT_ADOPTED: &str = "The new WebKit tab was not adopted by this profile.";
const GONE_BEFORE_READY: &str = "The extension closed before its new tab was ready.";
const CLOSED_BEFORE_READY: &str = "The new tab was closed before it was ready.";

type TabAnswer = DynBlock<dyn Fn(*mut ProtocolObject<dyn WKWebExtensionTab>, *mut NSError)>;

pub struct PendingTab {
    context: Retained<WKWebExtensionContext>,
    web: Retained<objc2_web_kit::WKWebView>,
    answer: RcBlock<dyn Fn(*mut ProtocolObject<dyn WKWebExtensionTab>, *mut NSError)>,
    discard: Box<dyn FnOnce()>,
}

fn problem(message: &str) -> Retained<NSError> {
    let description = NSString::from_str(message);
    let info: Retained<NSDictionary<NSString, AnyObject>> = NSDictionary::from_slices(
        &[unsafe { NSLocalizedDescriptionKey }],
        &[AsRef::<AnyObject>::as_ref(&*description)],
    );
    unsafe {
        NSError::errorWithDomain_code_userInfo(
            &NSString::from_str("ardia.webkit.extensions"),
            1,
            Some(&info),
        )
    }
}

fn refuse(answer: &TabAnswer, message: &str) {
    let error = problem(message);
    answer.call((std::ptr::null_mut(), Retained::as_ptr(&error).cast_mut()));
}

pub struct DelegateIvars {
    host: Weak<Host>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ArdiaGpuiExtensionDelegate"]
    #[ivars = DelegateIvars]
    pub struct ControllerDelegate;

    unsafe impl NSObjectProtocol for ControllerDelegate {}

    unsafe impl WKWebExtensionControllerDelegate for ControllerDelegate {
        #[unsafe(method_id(webExtensionController:openWindowsForExtensionContext:))]
        unsafe fn open_windows(
            &self,
            _controller: &WKWebExtensionController,
            context: &WKWebExtensionContext,
        ) -> Retained<NSArray<ProtocolObject<dyn WKWebExtensionWindow>>> {
            let windows: Vec<Retained<ProtocolObject<dyn WKWebExtensionWindow>>> = self
                .host(context)
                .map(|host| host.windows_for(context))
                .unwrap_or_default();
            NSArray::from_retained_slice(&windows)
        }

        #[unsafe(method_id(webExtensionController:focusedWindowForExtensionContext:))]
        unsafe fn focused(
            &self,
            _controller: &WKWebExtensionController,
            context: &WKWebExtensionContext,
        ) -> Option<Retained<ProtocolObject<dyn WKWebExtensionWindow>>> {
            self.host(context).and_then(|host| host.focus_for(context))
        }

        #[unsafe(method(webExtensionController:openNewTabUsingConfiguration:forExtensionContext:completionHandler:))]
        unsafe fn open_new_tab(
            &self,
            _controller: &WKWebExtensionController,
            configuration: &WKWebExtensionTabConfiguration,
            context: &WKWebExtensionContext,
            answer: &TabAnswer,
        ) {
            match self.host(context) {
                Some(host) => host.open_tab(configuration, context, answer),
                None => refuse(answer, NEEDS_POPUP),
            }
        }

        #[unsafe(method(webExtensionController:promptForPermissions:inTab:forExtensionContext:completionHandler:))]
        unsafe fn permissions(
            &self,
            _controller: &WKWebExtensionController,
            asked: &NSSet<WKWebExtensionPermission>,
            tab: Option<&ProtocolObject<dyn WKWebExtensionTab>>,
            context: &WKWebExtensionContext,
            answer: &DynBlock<dyn Fn(NonNull<NSSet<WKWebExtensionPermission>>, *mut NSDate)>,
        ) {
            let approved = self
                .host(context)
                .filter(|host| host.permits_tab(tab, context))
                .map(|host| host.granted_permissions(context))
                .unwrap_or_default();
            let granted: Vec<Retained<NSString>> = asked
                .iter()
                .filter(|permission| approved.contains(&permission.to_string()))
                .collect();
            let granted = NSSet::from_retained_slice(&granted);
            answer.call((NonNull::from(&*granted), std::ptr::null_mut()));
        }

        #[unsafe(method(webExtensionController:promptForPermissionMatchPatterns:inTab:forExtensionContext:completionHandler:))]
        unsafe fn patterns(
            &self,
            _controller: &WKWebExtensionController,
            asked: &NSSet<WKWebExtensionMatchPattern>,
            tab: Option<&ProtocolObject<dyn WKWebExtensionTab>>,
            context: &WKWebExtensionContext,
            answer: &DynBlock<dyn Fn(NonNull<NSSet<WKWebExtensionMatchPattern>>, *mut NSDate)>,
        ) {
            let approved = self
                .host(context)
                .filter(|host| host.permits_tab(tab, context))
                .map(|host| host.granted_origins(context))
                .unwrap_or_default();
            let granted: Vec<Retained<WKWebExtensionMatchPattern>> = asked
                .iter()
                .filter(|pattern| approved.contains(&unsafe { pattern.string() }.to_string()))
                .collect();
            let granted = NSSet::from_retained_slice(&granted);
            answer.call((NonNull::from(&*granted), std::ptr::null_mut()));
        }

        #[unsafe(method(webExtensionController:promptForPermissionToAccessURLs:inTab:forExtensionContext:completionHandler:))]
        unsafe fn addresses(
            &self,
            _controller: &WKWebExtensionController,
            asked: &NSSet<NSURL>,
            tab: Option<&ProtocolObject<dyn WKWebExtensionTab>>,
            context: &WKWebExtensionContext,
            answer: &DynBlock<dyn Fn(NonNull<NSSet<NSURL>>, *mut NSDate)>,
        ) {
            let host = self
                .host(context)
                .filter(|host| host.permits_tab(tab, context));
            let granted: Vec<Retained<NSURL>> = asked
                .iter()
                .filter(|url| {
                    host.as_ref()
                        .is_some_and(|host| host.allows_address(url, context))
                })
                .collect();
            let granted = NSSet::from_retained_slice(&granted);
            answer.call((NonNull::from(&*granted), std::ptr::null_mut()));
        }

        #[unsafe(method(webExtensionController:presentPopupForAction:forExtensionContext:completionHandler:))]
        unsafe fn present(
            &self,
            _controller: &WKWebExtensionController,
            action: &WKWebExtensionAction,
            context: &WKWebExtensionContext,
            answer: &DynBlock<dyn Fn(*mut NSError)>,
        ) {
            let presented = match self.host(context) {
                Some(host) => host.present(action, context, ProtocolObject::from_ref(self)),
                None => {
                    unsafe { action.closePopup() };
                    Err(popup::OPEN_FROM_TAB.to_owned())
                }
            };
            match presented {
                Ok(()) => answer.call((std::ptr::null_mut(),)),
                Err(message) => {
                    let error = problem(&message);
                    answer.call((Retained::as_ptr(&error).cast_mut(),));
                }
            }
        }
    }

    unsafe impl NSPopoverDelegate for ControllerDelegate {
        #[unsafe(method(popoverDidClose:))]
        unsafe fn popover_did_close(&self, notification: &NSNotification) {
            if let Some(host) = self.ivars().host.upgrade() {
                let closed = notification.object();
                host.popover_closed(closed.as_deref());
            }
        }
    }
);

impl ControllerDelegate {
    pub fn make(mtm: MainThreadMarker, host: &Rc<Host>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(DelegateIvars {
            host: Rc::downgrade(host),
        });
        unsafe { msg_send![super(this), init] }
    }

    fn host(&self, context: &WKWebExtensionContext) -> Option<Rc<Host>> {
        self.ivars()
            .host
            .upgrade()
            .filter(|host| host.owns(context))
    }
}

impl Host {
    fn windows_for(
        &self,
        context: &WKWebExtensionContext,
    ) -> Vec<Retained<ProtocolObject<dyn WKWebExtensionWindow>>> {
        let first = self
            .popup_target(context)
            .and_then(|tab| self.window_adapter_of(tab.tab()));
        let mut windows = self.open_windows();
        if let Some(first) = &first {
            windows.sort_by_key(|window| !std::ptr::eq(&**window, &**first));
        }
        windows
            .into_iter()
            .map(ProtocolObject::from_retained)
            .collect()
    }

    fn focus_for(
        &self,
        context: &WKWebExtensionContext,
    ) -> Option<Retained<ProtocolObject<dyn WKWebExtensionWindow>>> {
        self.popup_target(context)
            .filter(|tab| tab.on_screen())
            .and_then(|tab| self.window_adapter_of(tab.tab()))
            .or_else(|| self.focused_window())
            .map(ProtocolObject::from_retained)
    }

    fn permits_tab(
        &self,
        tab: Option<&ProtocolObject<dyn WKWebExtensionTab>>,
        context: &WKWebExtensionContext,
    ) -> bool {
        let Some(tab) = tab else {
            return true;
        };
        self.owns(context)
            && self.adapters().iter().any(|held| {
                std::ptr::addr_eq(Retained::as_ptr(held), std::ptr::from_ref(tab)) && held.is_live()
            })
    }

    pub fn allows_address(&self, url: &NSURL, context: &WKWebExtensionContext) -> bool {
        url.absoluteString().is_some_and(|text| {
            self.owns(context)
                && allows(
                    &text.to_string(),
                    &self.granted_origins(context),
                    self.test(),
                )
        })
    }

    fn open_tab(
        self: &Rc<Self>,
        configuration: &WKWebExtensionTabConfiguration,
        context: &WKWebExtensionContext,
        answer: &TabAnswer,
    ) {
        let target = self
            .popup_target(context)
            .filter(|tab| tab.gesture_allowed(context));
        let Some(target) = target else {
            return refuse(answer, NEEDS_POPUP);
        };
        let url = unsafe { configuration.url() }.filter(|url| self.allows_address(url, context));
        let here = unsafe { configuration.window() }.is_none_or(|wanted| {
            self.window_adapter_of(target.tab()).is_some_and(|window| {
                std::ptr::addr_eq(Retained::as_ptr(&window), Retained::as_ptr(&wanted))
            })
        });
        let plain = unsafe {
            !configuration.shouldBePinned()
                && !configuration.shouldBeMuted()
                && !configuration.shouldReaderModeBeActive()
        };
        let Some(url) = url
            .and_then(|url| url.absoluteString())
            .filter(|_| here && plain)
        else {
            return refuse(answer, NEEDS_POPUP);
        };
        let request = TabRequest {
            profile: self.profile().to_owned(),
            opener: target.tab().clone(),
            url: url.to_string(),
            background: !unsafe { configuration.shouldBeActive() },
        };
        let Some(opened) = self.open_requested(request) else {
            return refuse(answer, NOT_ADOPTED);
        };
        let web = opened.web.clone();
        self.pending().borrow_mut().push(Counted::new(PendingTab {
            context: context.retain(),
            web: opened.web,
            answer: answer.copy(),
            discard: opened.discard,
        }));
        let host = Rc::downgrade(self);
        self.spawn(async move {
            let _ = crate::control_ops::targets::timer(ADOPTION_WAIT).await;
            if let Some(host) = host.upgrade() {
                host.give_up_on(|pending| std::ptr::eq(&*pending.web, &*web), NOT_ADOPTED);
            }
        });
    }

    fn take_pending(&self, matches: impl Fn(&PendingTab) -> bool) -> Vec<Counted<PendingTab>> {
        let mut pending = self.pending().borrow_mut();
        let (taken, kept) = std::mem::take(&mut *pending)
            .into_iter()
            .partition(|pending| matches(pending.get()));
        *pending = kept;
        taken
    }

    fn give_up_on(&self, matches: impl Fn(&PendingTab) -> bool, reason: &str) {
        for pending in self.take_pending(matches) {
            pending.run(|pending| {
                (pending.discard)();
                refuse(&pending.answer, reason);
            });
        }
    }

    pub fn cancel_pending(&self, context: Option<&WKWebExtensionContext>) {
        self.give_up_on(
            |pending| context.is_none_or(|context| std::ptr::eq(&*pending.context, context)),
            GONE_BEFORE_READY,
        );
    }

    pub fn tab_arrived(&self, tab: &Retained<ExtensionTab>) {
        let Some(web) = tab.web() else {
            return;
        };
        for pending in self.take_pending(|pending| std::ptr::eq(&*pending.web, &*web)) {
            pending.run(|pending| {
                if self.owns(&pending.context) {
                    let tab: &ProtocolObject<dyn WKWebExtensionTab> =
                        ProtocolObject::from_ref(&**tab);
                    pending
                        .answer
                        .call((std::ptr::from_ref(tab).cast_mut(), std::ptr::null_mut()));
                } else {
                    refuse(&pending.answer, GONE_BEFORE_READY);
                }
            });
        }
    }

    pub fn page_gone(&self, web: &objc2_web_kit::WKWebView) {
        for pending in self.take_pending(|pending| std::ptr::eq(&*pending.web, web)) {
            pending.run(|pending| refuse(&pending.answer, CLOSED_BEFORE_READY));
        }
    }

    pub fn granted_permissions(&self, context: &WKWebExtensionContext) -> Vec<String> {
        self.record_of(context)
            .map(|record| record.permissions)
            .unwrap_or_default()
    }

    pub fn granted_origins(&self, context: &WKWebExtensionContext) -> Vec<String> {
        self.record_of(context)
            .map(|record| record.origins)
            .unwrap_or_default()
    }
}
