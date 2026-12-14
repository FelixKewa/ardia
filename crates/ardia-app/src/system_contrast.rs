use std::sync::Arc;

use gpui::App;

use crate::coordinator::{AppCoordinator, ShellEffect};

pub fn install(cx: &mut App, coordinator: &Arc<AppCoordinator>) {
    let weak = Arc::downgrade(coordinator);
    observe(move || {
        if let Some(coordinator) = weak.upgrade() {
            coordinator.effect(ShellEffect::SystemContrast(increase_contrast()));
            coordinator.effect(ShellEffect::SystemReduceMotion(reduce_motion()));
        }
    });
    ardia_ui::look::set_system_increase_contrast(increase_contrast(), cx);
    cx.set_reduce_motion(reduce_motion());
}

#[cfg(target_os = "macos")]
fn increase_contrast() -> bool {
    use objc2::msg_send;
    use objc2_app_kit::NSWorkspace;
    let workspace = NSWorkspace::sharedWorkspace();
    unsafe { msg_send![&*workspace, accessibilityDisplayShouldIncreaseContrast] }
}

#[cfg(not(target_os = "macos"))]
fn increase_contrast() -> bool {
    false
}

#[cfg(target_os = "macos")]
fn reduce_motion() -> bool {
    use objc2::msg_send;
    use objc2_app_kit::NSWorkspace;
    let workspace = NSWorkspace::sharedWorkspace();
    unsafe { msg_send![&*workspace, accessibilityDisplayShouldReduceMotion] }
}

#[cfg(not(target_os = "macos"))]
fn reduce_motion() -> bool {
    false
}

#[cfg(target_os = "macos")]
fn observe(changed: impl Fn() + 'static) {
    use crate::note_center::{Center, Queue, observe_forever};
    let block =
        block2::RcBlock::new(move |_: std::ptr::NonNull<objc2::runtime::AnyObject>| changed());
    observe_forever(
        Center::Workspace,
        "NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification",
        Queue::Main,
        &block,
    );
}

#[cfg(not(target_os = "macos"))]
fn observe(_changed: impl Fn() + 'static) {}
