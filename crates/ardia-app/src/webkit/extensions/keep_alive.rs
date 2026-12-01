use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::ptr::NonNull;
use std::sync::Once;
use std::sync::atomic::{AtomicBool, Ordering};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::{
    NSError, NSNotification, NSNotificationCenter, NSRunLoop, NSRunLoopCommonModes, NSString,
    NSTimer,
};
use objc2_web_kit::WKWebExtensionContext;

pub const INTERVAL_SECONDS: f64 = 20.0;
const TOLERANCE_SECONDS: f64 = 2.0;

static GATE: Gate = Gate::new();

pub struct Gate {
    asleep: AtomicBool,
    quitting: AtomicBool,
}

impl Gate {
    const fn new() -> Self {
        Self {
            asleep: AtomicBool::new(false),
            quitting: AtomicBool::new(false),
        }
    }

    pub fn open(&self) -> bool {
        !self.asleep.load(Ordering::Acquire) && !self.quitting.load(Ordering::Acquire)
    }

    fn sleep(&self, asleep: bool) -> bool {
        self.asleep.swap(asleep, Ordering::AcqRel) && !asleep
    }

    fn quit(&self, quitting: bool) -> bool {
        self.quitting.swap(quitting, Ordering::AcqRel) && !quitting
    }
}

pub fn set_asleep(asleep: bool) {
    if GATE.sleep(asleep) {
        super::mac::wake_kept();
    }
}

pub fn set_quitting(quitting: bool) {
    if GATE.quit(quitting) {
        super::mac::wake_kept();
    }
}

pub fn observe_sleep() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let workspace: Option<Retained<AnyObject>> =
            msg_send![class!(NSWorkspace), sharedWorkspace];
        let Some(workspace) = workspace else {
            return;
        };
        let center: Option<Retained<NSNotificationCenter>> =
            msg_send![&*workspace, notificationCenter];
        let Some(center) = center else {
            return;
        };
        for (name, asleep) in [
            ("NSWorkspaceWillSleepNotification", true),
            ("NSWorkspaceDidWakeNotification", false),
        ] {
            let changed = RcBlock::new(move |_: NonNull<NSNotification>| set_asleep(asleep));
            let token = center.addObserverForName_object_queue_usingBlock(
                Some(&NSString::from_str(name)),
                None,
                None,
                &changed,
            );
            std::mem::forget(token);
        }
    });
}

fn wake(context: &WKWebExtensionContext) {
    if !GATE.open() {
        return;
    }
    let ignore = RcBlock::new(|_: *mut NSError| {});
    unsafe { context.loadBackgroundContentWithCompletionHandler(&ignore) };
}

struct Running {
    context: Retained<WKWebExtensionContext>,
    timer: Retained<NSTimer>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.timer.invalidate();
    }
}

fn running(context: Retained<WKWebExtensionContext>) -> Running {
    let kept = objc2::rc::Weak::from_retained(&context);
    let tick = RcBlock::new(move |_: NonNull<NSTimer>| {
        if let Some(context) = kept.load() {
            wake(&context);
        }
    });
    let timer =
        unsafe { NSTimer::timerWithTimeInterval_repeats_block(INTERVAL_SECONDS, true, &tick) };
    timer.setTolerance(TOLERANCE_SECONDS);
    unsafe { NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };
    Running { context, timer }
}

#[derive(Default)]
pub struct KeepAlive {
    running: BTreeMap<String, Running>,
}

impl KeepAlive {
    pub fn keep(&mut self, wanted: BTreeMap<String, Retained<WKWebExtensionContext>>) -> usize {
        self.running.retain(|id, kept| {
            wanted
                .get(id)
                .is_some_and(|context| std::ptr::eq(&**context, &*kept.context))
        });
        let mut started = 0;
        for (id, context) in wanted {
            if let Entry::Vacant(slot) = self.running.entry(id) {
                wake(&context);
                slot.insert(running(context));
                started += 1;
            }
        }
        started
    }

    pub fn stop(&mut self, id: &str) {
        self.running.remove(id);
    }

    pub fn stop_all(&mut self) {
        self.running.clear();
    }

    pub fn wake_all(&self) {
        for kept in self.running.values() {
            wake(&kept.context);
        }
    }

    pub fn ids(&self) -> Vec<String> {
        self.running.keys().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_wakes_while_asleep_or_quitting_and_the_last_of_them_ending_wakes_once() {
        let gate = Gate::new();
        assert!(gate.open());
        assert!(!gate.sleep(true));
        assert!(!gate.quit(true));
        assert!(!gate.open());
        assert!(gate.sleep(false));
        assert!(!gate.open(), "still quitting");
        assert!(gate.quit(false));
        assert!(gate.open());
        assert!(!gate.sleep(false));
        assert!(!gate.quit(false));
    }
}
