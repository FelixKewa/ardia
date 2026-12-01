use std::sync::Arc;

use ardia_state::model::PageEngine;
use ardia_state::webkit_extensions::{WebKitGrants, WebKitInspection};
use ardia_state::windows::WindowKind;
use ardia_state::{Action, ProfileId};
use gpui::{Modifiers, SharedString, TestAppContext, VisualTestContext, WindowHandle};
use serde_json::{Value, json};

use crate::host_data::ExtensionItem;
use crate::mock::{HostCall, MockUiHost};
use crate::msg::{MenuTarget, Msg};
use crate::settings::SettingsWindowView;
use crate::settings::data::{SettingsCall, SettingsQuery};
use crate::settings::webkit_extensions as webkit;
use crate::tests::support::Browser;
use crate::{UiHost, bind_global_keybindings, open_settings_window};

type Handle = WindowHandle<SettingsWindowView>;

const PATH: &str = "/fixtures/kimchi";

fn fingerprint() -> String {
    "a".repeat(64)
}

fn package(origins: &[&str]) -> Value {
    json!({
        "path": PATH, "fingerprint": fingerprint(), "name": "Kimchi", "version": "1.0",
        "requestedPermissions": ["storage", "tabs", "tabCapture"],
        "supportedPermissions": ["storage", "tabs"],
        "requestedOrigins": origins,
        "errors": ["tabCapture is unsupported"],
    })
}

fn usual_package() -> Value {
    package(&[
        "https://www.netflix.com/*",
        "https://*.example.com/*",
        "<all_urls>",
    ])
}

fn installed(enabled: bool, permissions: &[&str], origins: &[&str]) -> Value {
    json!({
        "id": "kimchi", "name": "Kimchi", "version": "1.0", "path": PATH,
        "fingerprint": fingerprint(), "enabled": enabled, "loaded": enabled,
        "requestedPermissions": ["storage"], "requestedOrigins": ["https://www.netflix.com/*"],
        "grantedPermissions": permissions, "grantedOrigins": origins, "errors": [],
    })
}

fn default_profile(host: &MockUiHost) -> ProfileId {
    ProfileId::from(host.store().snapshot().settings.default_profile_id.clone())
}

fn list(host: &MockUiHost, profile: &ProfileId, available: bool, rows: Vec<Value>) {
    host.set_settings_value(
        SettingsQuery::WebKitExtensions(profile.clone()),
        json!({"available": available, "extensions": rows}),
    );
}

fn settings(
    cx: &mut TestAppContext,
    offered: bool,
    prepare: impl FnOnce(&MockUiHost),
) -> (Arc<MockUiHost>, Handle) {
    cx.update(bind_global_keybindings);
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, Some("https://example.com"))
        .expect("a main window");
    host.set_webkit(offered, false, false);
    list(&host, &default_profile(&host), true, Vec::new());
    prepare(&host);
    let shared: Arc<dyn UiHost> = host.clone();
    let handle = cx
        .update(|cx| open_settings_window(shared, cx))
        .expect("settings open")
        .downcast::<SettingsWindowView>()
        .expect("a settings window");
    cx.run_until_parked();
    click(cx, handle, "settings-pane:Profiles");
    handle
        .update(cx, |view, _, cx| view.reveal(webkit::ROW_ID, cx))
        .expect("open");
    cx.run_until_parked();
    (host, handle)
}

fn click(cx: &mut TestAppContext, handle: Handle, selector: &'static str) {
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is on screen"));
    visual.simulate_click(bounds.center(), Modifiers::none());
    visual.run_until_parked();
}

fn shown(cx: &mut TestAppContext, handle: Handle, selector: &'static str) -> bool {
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    visual.debug_bounds(selector).is_some()
}

fn send(cx: &mut TestAppContext, handle: Handle, rest: &str) {
    let command = SharedString::from(format!("settings:sub:webkitExtensions:{rest}"));
    handle
        .update(cx, |view, window, cx| {
            view.handle(Msg::Command(command), window, cx)
        })
        .expect("open");
    cx.run_until_parked();
}

fn review(
    cx: &mut TestAppContext,
    handle: Handle,
) -> Option<(WebKitInspection, WebKitGrants, bool)> {
    handle
        .read_with(cx, |view, _| {
            view.sub
                .webkit
                .review
                .as_ref()
                .map(|r| (r.package.clone(), r.grants.clone(), r.busy))
        })
        .expect("open")
}

fn problem(cx: &mut TestAppContext, handle: Handle, profile: &ProfileId) -> Option<String> {
    handle
        .read_with(cx, |view, _| {
            view.sub.webkit.error(profile).map(str::to_owned)
        })
        .expect("open")
}

fn type_host(cx: &mut TestAppContext, handle: Handle, text: &str) -> bool {
    let input = handle
        .read_with(cx, |view, _| view.sub.webkit.host_input.clone())
        .expect("open")
        .expect("the host field");
    let text = text.to_owned();
    cx.update(|cx| input.update(cx, |input, cx| input.set_text(text, false, cx)));
    cx.run_until_parked();
    send(cx, handle, "addHost");
    handle
        .read_with(cx, |view, _| !view.sub.webkit.host_error)
        .expect("open")
}

fn inspect(cx: &mut TestAppContext, host: &MockUiHost, handle: Handle, package: Value) {
    host.reply_to_settings("ChooseWebKitExtension", json!({"path": PATH}));
    host.reply_to_settings("InspectWebKitExtension", package);
    send(cx, handle, "load");
}

fn webkit_calls(host: &MockUiHost) -> Vec<SettingsCall> {
    host.settings_calls()
        .into_iter()
        .filter(|call| format!("{call:?}").contains("WebKitExtension"))
        .collect()
}

fn loads(host: &MockUiHost) -> Vec<WebKitGrants> {
    host.settings_calls()
        .into_iter()
        .filter_map(|call| match call {
            SettingsCall::LoadWebKitExtension { grants, .. } => Some(grants),
            _ => None,
        })
        .collect()
}

fn owned(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

#[gpui::test]
fn the_section_shows_only_where_webkit_is_offered(cx: &mut TestAppContext) {
    let (_, handle) = settings(cx, false, |_| {});
    assert!(!shown(cx, handle, "setting:profiles.webKitExtensions"));
}

#[gpui::test]
fn an_older_macos_is_told_so_and_cannot_load(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx, true, |host| {
        list(host, &default_profile(host), false, Vec::new());
    });
    assert!(shown(cx, handle, "setting:profiles.webKitExtensions"));
    assert_eq!(
        handle
            .read_with(cx, |view, _| webkit::section_description(view))
            .expect("open"),
        webkit::UNAVAILABLE
    );
    click(cx, handle, "webkit-load");
    send(cx, handle, "load");
    assert_eq!(webkit_calls(&host), Vec::new());
}

#[gpui::test]
fn load_folder_inspects_first_and_starts_with_every_grant_off(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx, true, |_| {});
    let profile = default_profile(&host);
    host.reply_to_settings("ChooseWebKitExtension", json!({"path": PATH}));
    host.reply_to_settings("InspectWebKitExtension", usual_package());
    click(cx, handle, "webkit-load");
    assert_eq!(
        webkit_calls(&host),
        vec![
            SettingsCall::ChooseWebKitExtension(profile.clone()),
            SettingsCall::InspectWebKitExtension {
                profile,
                path: PATH.into()
            },
        ]
    );
    let (package, grants, busy) = review(cx, handle).expect("a review");
    assert_eq!(package.name, "Kimchi");
    assert_eq!(grants, WebKitGrants::default());
    assert!(!busy);
    assert!(shown(cx, handle, "webkit-review"));
}

#[gpui::test]
fn a_cancelled_folder_choice_inspects_nothing(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx, true, |_| {});
    host.reply_to_settings("ChooseWebKitExtension", json!({}));
    send(cx, handle, "load");
    assert_eq!(webkit_calls(&host).len(), 1);
    assert_eq!(review(cx, handle).map(|r| r.0), None);
    assert!(
        !handle
            .read_with(cx, |view, _| view.sub.webkit.choosing)
            .expect("open")
    );
}

#[gpui::test]
fn only_grantable_choices_are_taken_and_trust_comes_before_loading(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx, true, |host| host.set_confirm_answer(true));
    inspect(cx, &host, handle, usual_package());
    send(cx, handle, "permission:true:tabs");
    send(cx, handle, "permission:true:tabCapture");
    send(cx, handle, "permission:true:cookies");
    send(cx, handle, "origin:true:<all_urls>");
    send(cx, handle, "origin:true:https://*.example.com/*");
    send(cx, handle, "origin:true:https://other.invalid:8443/*");
    send(cx, handle, "origin:true:https://www.netflix.com/*");
    assert!(type_host(cx, handle, "player.example.com"));
    assert!(!type_host(cx, handle, "*.example.com"));
    assert!(!type_host(cx, handle, "player.example.com:443"));
    assert!(!type_host(cx, handle, "https://player.example.com/private"));
    host.take_calls();
    send(cx, handle, "accept");
    let calls = host.take_calls();
    let asked = calls
        .iter()
        .position(|call| matches!(call, HostCall::Confirm { .. }))
        .expect("asked to trust");
    let loaded = calls
        .iter()
        .position(|call| {
            matches!(
                call,
                HostCall::Settings(SettingsCall::LoadWebKitExtension { .. })
            )
        })
        .expect("loaded");
    assert!(asked < loaded);
    let HostCall::Confirm { question, .. } = &calls[asked] else {
        unreachable!()
    };
    assert_eq!(question.title, "Trust Kimchi 1.0?");
    assert_eq!(question.confirm, "Trust and Load");
    for part in [
        "background code",
        "retains this extension's saved data",
        "URLs of all WebKit tabs in this profile",
        "Site access: www.netflix.com, player.example.com.",
        "not just a URL path",
    ] {
        assert!(
            question.message.contains(part),
            "{part}: {}",
            question.message
        );
    }
    let HostCall::Settings(SettingsCall::LoadWebKitExtension {
        fingerprint: sent,
        path,
        ..
    }) = &calls[loaded]
    else {
        unreachable!()
    };
    assert_eq!(
        (sent.as_str(), path.as_str()),
        (fingerprint().as_str(), PATH)
    );
    assert_eq!(
        loads_from(&calls),
        vec![WebKitGrants {
            permissions: owned(&["tabs"]),
            origins: owned(&["https://www.netflix.com/*", "https://player.example.com/*"]),
        }]
    );
    assert!(review(cx, handle).is_none(), "an accepted review closes");
}

fn loads_from(calls: &[HostCall]) -> Vec<WebKitGrants> {
    calls
        .iter()
        .filter_map(|call| match call {
            HostCall::Settings(SettingsCall::LoadWebKitExtension { grants, .. }) => {
                Some(grants.clone())
            }
            _ => None,
        })
        .collect()
}

#[gpui::test]
fn a_checkbox_click_grants_that_permission_only(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx, true, |_| {});
    inspect(cx, &host, handle, usual_package());
    VisualTestContext::from_window(handle.into(), cx)
        .simulate_resize(gpui::size(gpui::px(820.), gpui::px(1600.)));
    click(cx, handle, "webkit-permission:storage");
    assert_eq!(
        review(cx, handle).expect("a review").1.permissions,
        owned(&["storage"])
    );
}

#[gpui::test]
fn all_websites_is_offered_only_when_requested_and_never_as_all_urls(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx, true, |host| host.set_confirm_answer(true));
    inspect(cx, &host, handle, package(&["https://*.example.com/*"]));
    assert!(!shown(cx, handle, "webkit-origin:https://*/*"));
    send(cx, handle, "origin:true:https://*/*");
    assert_eq!(review(cx, handle).expect("a review").1.origins, owned(&[]));
    send(cx, handle, "cancel");
    inspect(cx, &host, handle, package(&["<all_urls>"]));
    assert!(shown(cx, handle, "webkit-origin:https://*/*"));
    assert!(shown(cx, handle, "webkit-origin:http://*/*"));
    send(cx, handle, "origin:true:<all_urls>");
    send(cx, handle, "origin:true:https://*/*");
    assert_eq!(
        review(cx, handle).expect("a review").1.origins,
        owned(&["https://*/*"])
    );
    host.take_calls();
    send(cx, handle, "accept");
    let calls = host.take_calls();
    assert!(calls.iter().any(|call| matches!(
        call,
        HostCall::Confirm { question, .. }
            if question.message.contains("Site access: every HTTPS website.")
    )));
}

#[gpui::test]
fn declining_trust_loads_nothing_and_keeps_the_review(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx, true, |_| {});
    inspect(cx, &host, handle, usual_package());
    send(cx, handle, "accept");
    assert_eq!(loads(&host), Vec::new());
    assert!(!review(cx, handle).expect("still reviewing").2);
}

#[gpui::test]
fn a_review_starts_from_the_saved_grants_of_the_same_folder(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx, true, |host| {
        list(
            host,
            &default_profile(host),
            true,
            vec![installed(
                false,
                &["storage", "tabCapture", "dropped"],
                &[
                    "https://gone.invalid:1/*",
                    "https://www.netflix.com/*",
                    "<all_urls>",
                ],
            )],
        );
    });
    assert!(shown(cx, handle, "webkit-extension:kimchi"));
    assert!(!shown(cx, handle, "webkit-disable:kimchi"));
    host.reply_to_settings("InspectWebKitExtension", usual_package());
    send(cx, handle, "review:kimchi");
    assert_eq!(
        webkit_calls(&host),
        vec![SettingsCall::InspectWebKitExtension {
            profile: default_profile(&host),
            path: PATH.into()
        }],
        "reviewing a saved folder asks for no folder and loads nothing"
    );
    assert_eq!(
        review(cx, handle).expect("a review").1,
        WebKitGrants {
            permissions: owned(&["storage"]),
            origins: owned(&["https://www.netflix.com/*"]),
        }
    );
}

#[gpui::test]
fn switching_profiles_during_inspection_drops_the_review(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx, true, |host| {
        host.dispatch(Action::CreateProfile {
            name: "Other".into(),
            color: None,
            icon: None,
        });
    });
    let other = host.store().snapshot().profile_order[1].clone();
    list(&host, &other, true, Vec::new());
    let held = host.hold_settings("InspectWebKitExtension");
    host.reply_to_settings("ChooseWebKitExtension", json!({"path": PATH}));
    send(cx, handle, "load");
    cx.update(|cx| crate::settings::request_profile_settings(other.clone(), cx));
    cx.run_until_parked();
    held.send(Ok(usual_package())).expect("still waiting");
    cx.run_until_parked();
    assert!(review(cx, handle).is_none());
    assert_eq!(loads(&host), Vec::new());
}

#[gpui::test]
fn leaving_the_pane_while_trust_is_pending_loads_nothing(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx, true, |_| {});
    inspect(cx, &host, handle, usual_package());
    let trust = host.hold_confirm();
    send(cx, handle, "accept");
    assert!(review(cx, handle).expect("waiting for trust").2);
    click(cx, handle, "settings-pane:General");
    trust.send(true).expect("still asking");
    cx.run_until_parked();
    assert_eq!(loads(&host), Vec::new());
    click(cx, handle, "settings-pane:Profiles");
    assert!(review(cx, handle).is_none(), "coming back starts over");
}

#[gpui::test]
fn leaving_after_trust_lets_the_load_finish_and_disables_nothing(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx, true, |host| host.set_confirm_answer(true));
    inspect(cx, &host, handle, usual_package());
    let load = host.hold_settings("LoadWebKitExtension");
    send(cx, handle, "accept");
    click(cx, handle, "settings-pane:General");
    load.send(Ok(json!({}))).expect("the load is still running");
    cx.run_until_parked();
    assert_eq!(loads(&host).len(), 1);
    assert!(
        !webkit_calls(&host)
            .iter()
            .any(|call| matches!(call, SettingsCall::DisableWebKitExtension { .. }))
    );
    assert!(review(cx, handle).is_none());
}

#[gpui::test]
fn a_refused_load_says_why_and_disables_nothing(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx, true, |host| host.set_confirm_answer(true));
    let profile = default_profile(&host);
    inspect(cx, &host, handle, usual_package());
    host.refuse_settings("LoadWebKitExtension", "Extension changed since inspection");
    send(cx, handle, "accept");
    assert_eq!(
        problem(cx, handle, &profile).as_deref(),
        Some("Extension changed since inspection")
    );
    assert!(shown(cx, handle, "webkit-error"));
    assert!(!review(cx, handle).expect("still reviewing").2);
    assert_eq!(webkit_calls(&host).len(), 3);
}

#[gpui::test]
fn disable_asks_the_host_to_disable_that_extension(cx: &mut TestAppContext) {
    let (host, handle) = settings(cx, true, |host| {
        list(
            host,
            &default_profile(host),
            true,
            vec![installed(
                true,
                &["storage"],
                &["https://www.netflix.com/*"],
            )],
        );
    });
    click(cx, handle, "webkit-disable:kimchi");
    assert_eq!(
        webkit_calls(&host),
        vec![SettingsCall::DisableWebKitExtension {
            profile: default_profile(&host),
            id: "kimchi".into()
        }]
    );
}

fn webkit_item(id: &str) -> ExtensionItem {
    ExtensionItem {
        id: id.into(),
        name: id.to_uppercase(),
        enabled: true,
        pinned: true,
        webkit: true,
        ..ExtensionItem::default()
    }
}

fn switch_to_webkit(cx: &mut TestAppContext, browser: &Browser) {
    let tab = browser.active();
    browser.act(
        cx,
        Action::SetEngine {
            tab,
            engine: Some(PageEngine::Webkit),
        },
    );
}

fn menu(cx: &mut TestAppContext, browser: &Browser, target: MenuTarget) {
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.handle(
                Msg::Menu(Some((target, gpui::point(gpui::px(400.), gpui::px(60.))))),
                window,
                cx,
            )
        })
        .expect("open");
    browser.redraw(cx);
}

#[gpui::test]
fn a_webkit_page_lists_its_extensions_and_the_webkit_manage_entry(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |host| {
        host.set_extensions(vec![webkit_item("kimchi")]);
    });
    switch_to_webkit(cx, &browser);
    for target in [
        MenuTarget::Extensions,
        MenuTarget::Extension("kimchi".into()),
    ] {
        menu(cx, &browser, target);
        assert!(browser.bounds(cx, "menu-extension:kimchi").is_some());
        assert!(browser.bounds(cx, "menu-manage").is_some());
        for absent in ["menu-add", "menu-pin", "menu-remove"] {
            assert!(browser.bounds(cx, absent).is_none(), "{absent}");
        }
        browser.keys(cx, "escape");
    }
}

#[gpui::test]
fn a_webkit_page_without_extensions_still_offers_to_manage_them(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    switch_to_webkit(cx, &browser);
    menu(cx, &browser, MenuTarget::Extensions);
    assert!(browser.bounds(cx, "menu-manage").is_some());
    assert!(browser.bounds(cx, "menu-add").is_none());
}
