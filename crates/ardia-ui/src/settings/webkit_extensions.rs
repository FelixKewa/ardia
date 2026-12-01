use std::collections::HashMap;

use ardia_state::ProfileId;
use ardia_state::webkit_extensions::{
    ALL_WEBSITES, WebKitChoice, WebKitExtensionList, WebKitExtensionRow, WebKitGrants,
    WebKitInspection, carried_grants, exact_host, grantable, typed_host,
};
use gpui::{
    AnyElement, Context, Entity, IntoElement, ParentElement, SharedString, Styled, Subscription,
    Window, div, prelude::*,
};
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::host::Confirmation;
use crate::msg::Msg;
use crate::primitives::controls::{ButtonKind, Checkbox, PushButton, text_field_box};
use crate::primitives::list::Row;
use crate::primitives::text_input::{InputEvent, TextInput, text_field_style};
use crate::primitives::tokens::{line_height, type_size};
use crate::scale::px;
use crate::settings::SettingsWindowView;
use crate::settings::data::{SettingsCall, SettingsQuery};
use crate::settings::panes;
use crate::settings::rows::Pane;
use crate::settings::subpages::COMMAND;

pub const PREFIX: &str = "webkitExtensions:";
pub const ROW_ID: &str = "profiles.webKitExtensions";
pub const SECTION_DESCRIPTION: &str = "Load a trusted extension folder for this profile's WebKit tabs. Private windows are excluded. While a page it runs on is open, an extension's background stays awake. Loading an extension again reloads those pages. After disabling one, reload its pages yourself: injected scripts remain until then.";
pub const UNAVAILABLE: &str = "WebKit extensions require macOS 15.4 or later.";
pub const REVIEW_NOTE: &str = "Loading runs extension code, including background code. Updated code keeps its existing extension data. Choose only the access you want to allow, then review the trust confirmation.";
pub const EXACT_HOST_NOTE: &str =
    "Read and change all HTTPS pages on this exact host. URL paths do not limit access.";
pub const BROAD_RULE_NOTE: &str =
    "This broad rule remains denied. Add only the exact HTTPS hosts you want to allow below.";
pub const NARROWABLE_NOTE: &str = "This rule can't be allowed as written. Use an all-websites choice below, or add exact HTTPS hosts.";
pub const HOST_HINT: &str = "For a broad requested rule, add individual hosts. Each host must be covered by the extension's request; this is checked before the extension loads.";
pub const HOST_ERROR: &str =
    "Enter a host covered by the extension's request, without wildcards, a port, or a page path.";
pub const NO_ACCESS_NOTE: &str = "No special permissions requested.";
pub const NO_WINDOW: &str = "Open a browser window to confirm.";
const UNREADABLE: &str = "The browser's answer couldn't be read.";
const HOST_FIELD_WIDTH: f32 = 180.0;
const ICON_SIDE: f32 = 24.0;

pub fn permission_detail(permission: &str) -> &str {
    match permission {
        "activeTab" => "Access the current tab when you click the extension",
        "scripting" => "Run scripts on sites you allow",
        "storage" => "Save extension settings and data",
        "unlimitedStorage" => "Store extension data without the usual quota",
        "contextMenus" => "Add items to page context menus",
        "tabs" => "Read titles and URLs of all WebKit tabs in this profile",
        other => other,
    }
}

fn every_website(pattern: &str) -> Option<&'static str> {
    match pattern {
        "https://*/*" => Some("All websites over HTTPS"),
        "http://*/*" => Some("All websites over HTTP"),
        _ => None,
    }
}

pub fn site_name(origin: &str) -> String {
    match origin {
        "https://*/*" => "every HTTPS website".to_owned(),
        "http://*/*" => "every HTTP website".to_owned(),
        _ => {
            let host = origin.strip_prefix("https://").unwrap_or(origin);
            host.strip_suffix("/*").unwrap_or(host).to_owned()
        }
    }
}

fn listed(names: Vec<String>, separator: &str) -> String {
    if names.is_empty() {
        "None".to_owned()
    } else {
        names.join(separator)
    }
}

pub fn row_description(row: &WebKitExtensionRow) -> String {
    let status = if row.enabled && row.loaded {
        let sites = row.granted_origins.iter().map(|o| site_name(o)).collect();
        format!("Enabled. Sites: {}.", listed(sites, ", "))
    } else if row.enabled {
        "Not loaded.".to_owned()
    } else {
        "Disabled.".to_owned()
    };
    std::iter::once(status)
        .chain(row.errors.iter().cloned())
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn trust_question(package: &WebKitInspection, grants: &WebKitGrants) -> Confirmation {
    let permissions = grants
        .permissions
        .iter()
        .map(|p| permission_detail(p).to_owned())
        .collect();
    let sites = grants.origins.iter().map(|o| site_name(o)).collect();
    Confirmation {
        title: format!("Trust {} {}?", package.name, package.version),
        message: format!(
            "This loads extension code and starts its background code in this profile. Only continue if you trust its source. Updated code retains this extension's saved data. If it already ran, the open pages it runs on will reload.\n\nPermissions: {}.\n\nSite access: {}. Access covers all HTTPS pages on each selected host, not just a URL path. Private windows are excluded.",
            listed(permissions, "; "),
            listed(sites, ", "),
        ),
        confirm: "Trust and Load".to_owned(),
        destructive: false,
    }
}

#[derive(Default)]
pub struct State {
    ticket: u64,
    target: Option<ProfileId>,
    pub choosing: bool,
    pub review: Option<Review>,
    errors: HashMap<ProfileId, String>,
    pub host_input: Option<Entity<TextInput>>,
    pub host_error: bool,
    watches: Vec<Subscription>,
}

#[derive(Clone, Debug)]
pub struct Review {
    pub profile: ProfileId,
    pub package: WebKitInspection,
    pub grants: WebKitGrants,
    pub busy: bool,
}

impl State {
    pub fn error(&self, profile: &ProfileId) -> Option<&str> {
        self.errors.get(profile).map(String::as_str)
    }
}

fn command(rest: impl std::fmt::Display) -> Msg {
    Msg::Command(SharedString::from(format!("{COMMAND}{PREFIX}{rest}")))
}

pub fn list(view: &SettingsWindowView, profile: &ProfileId) -> Option<WebKitExtensionList> {
    view.host
        .settings_value(&SettingsQuery::WebKitExtensions(profile.clone()))
        .and_then(|value| serde_json::from_value(value).ok())
}

pub fn section_description(view: &SettingsWindowView) -> &'static str {
    let unavailable = panes::selected_profile(view)
        .and_then(|profile| list(view, &profile))
        .is_some_and(|list| !list.available);
    if unavailable {
        UNAVAILABLE
    } else {
        SECTION_DESCRIPTION
    }
}

fn on_screen(view: &SettingsWindowView, profile: &ProfileId) -> bool {
    view.pane == Pane::Profiles
        && view.sub.detail.is_none()
        && panes::selected_profile(view).as_ref() == Some(profile)
}

fn current(view: &SettingsWindowView, ticket: u64, profile: &ProfileId) -> bool {
    view.sub.webkit.ticket == ticket && on_screen(view, profile)
}

pub fn cancel(view: &mut SettingsWindowView, cx: &mut Context<SettingsWindowView>) {
    let state = &mut view.sub.webkit;
    state.ticket += 1;
    state.target = None;
    state.choosing = false;
    state.review = None;
    state.host_input = None;
    state.host_error = false;
    state.watches.clear();
    cx.notify();
}

fn leave_if_gone(view: &mut SettingsWindowView, cx: &mut Context<SettingsWindowView>) {
    let gone = view
        .sub
        .webkit
        .target
        .as_ref()
        .is_some_and(|profile| !on_screen(view, profile));
    if gone {
        cancel(view, cx);
    }
}

async fn answer<T: DeserializeOwned>(reply: crate::settings::data::CallReply) -> Result<T, String> {
    let value: Value = reply
        .await
        .unwrap_or_else(|_| Err("the browser didn't answer".to_owned()))?;
    serde_json::from_value(value).map_err(|_| UNREADABLE.to_owned())
}

pub fn review(
    view: &mut SettingsWindowView,
    saved_path: Option<String>,
    window: &mut Window,
    cx: &mut Context<SettingsWindowView>,
) {
    let Some(profile) = panes::selected_profile(view) else {
        return;
    };
    let busy = view.sub.webkit.review.as_ref().is_some_and(|r| r.busy);
    let available = list(view, &profile).is_some_and(|list| list.available);
    if busy || !available || !on_screen(view, &profile) {
        return;
    }
    cancel(view, cx);
    let state = &mut view.sub.webkit;
    state.target = Some(profile.clone());
    state.choosing = true;
    state.errors.remove(&profile);
    let ticket = state.ticket;
    state.watches.push(cx.observe_self(leave_if_gone));
    let host = view.host.clone();
    cx.spawn_in(window, async move |this, cx| {
        let still_wanted = |this: &gpui::WeakEntity<SettingsWindowView>,
                            cx: &mut gpui::AsyncWindowContext| {
            this.update(cx, |view, _| current(view, ticket, &profile))
                .unwrap_or(false)
        };
        let inspected = async {
            let path = match saved_path {
                Some(path) => path,
                None => {
                    let reply =
                        host.settings_call(SettingsCall::ChooseWebKitExtension(profile.clone()));
                    match answer::<WebKitChoice>(reply).await?.path {
                        Some(path) => path,
                        None => return Ok(None),
                    }
                }
            };
            if !still_wanted(&this, cx) {
                return Ok(None);
            }
            let reply = host.settings_call(SettingsCall::InspectWebKitExtension {
                profile: profile.clone(),
                path,
            });
            answer::<WebKitInspection>(reply).await.map(Some)
        }
        .await;
        let _ = this.update_in(cx, |view, window, cx| {
            if !current(view, ticket, &profile) {
                return;
            }
            view.sub.webkit.choosing = false;
            match inspected {
                Ok(Some(package)) => open_review(view, profile, package, window, cx),
                Ok(None) => view.sub.webkit.target = None,
                Err(problem) => {
                    view.sub.webkit.target = None;
                    view.sub.webkit.errors.insert(profile, problem);
                }
            }
            cx.notify();
        });
    })
    .detach();
    cx.notify();
}

fn open_review(
    view: &mut SettingsWindowView,
    profile: ProfileId,
    package: WebKitInspection,
    window: &mut Window,
    cx: &mut Context<SettingsWindowView>,
) {
    let installed = list(view, &profile).and_then(|list| {
        list.extensions
            .into_iter()
            .find(|row| row.path == package.path)
    });
    let grants = carried_grants(installed.as_ref(), &package);
    let style = text_field_style(&view.look);
    let input =
        cx.new(|cx| TextInput::new("www.netflix.com", cx).labelled("Allow an exact HTTPS host"));
    input.update(cx, |input, cx| input.set_style(style, cx));
    view.sub.webkit.watches.push(cx.subscribe_in(
        &input,
        window,
        |view, _, event: &InputEvent, _, cx| match event {
            InputEvent::Submit(_) => add_host(view, cx),
            InputEvent::Changed { .. } => {
                view.sub.webkit.host_error = false;
                cx.notify();
            }
            _ => {}
        },
    ));
    view.sub.webkit.host_input = Some(input);
    view.sub.webkit.review = Some(Review {
        profile,
        package,
        grants,
        busy: false,
    });
}

fn editable(view: &mut SettingsWindowView) -> Option<&mut Review> {
    view.sub
        .webkit
        .review
        .as_mut()
        .filter(|review| !review.busy)
}

pub fn select_permission(
    view: &mut SettingsWindowView,
    permission: &str,
    on: bool,
    cx: &mut Context<SettingsWindowView>,
) {
    let Some(review) = editable(view) else {
        return;
    };
    let offered = |list: &[String]| list.iter().any(|entry| entry == permission);
    if !offered(&review.package.requested_permissions)
        || !offered(&review.package.supported_permissions)
    {
        return;
    }
    select(&mut review.grants.permissions, permission, on);
    cx.notify();
}

pub fn select_origin(
    view: &mut SettingsWindowView,
    origin: &str,
    on: bool,
    cx: &mut Context<SettingsWindowView>,
) {
    let Some(review) = editable(view) else {
        return;
    };
    if !grantable(origin, &review.package.requested_origins, false) {
        return;
    }
    select(&mut review.grants.origins, origin, on);
    cx.notify();
}

fn select(chosen: &mut Vec<String>, value: &str, on: bool) {
    chosen.retain(|entry| entry != value);
    if on {
        chosen.push(value.to_owned());
    }
}

pub fn add_host(view: &mut SettingsWindowView, cx: &mut Context<SettingsWindowView>) {
    let Some(input) = view.sub.webkit.host_input.clone() else {
        return;
    };
    let typed = input.read(cx).text().to_owned();
    if typed.trim().is_empty() {
        return;
    }
    let Some(review) = editable(view) else {
        return;
    };
    match typed_host(&typed, &review.package.requested_origins) {
        Some(pattern) => {
            if !review.grants.origins.contains(&pattern) {
                review.grants.origins.push(pattern);
            }
            view.sub.webkit.host_error = false;
            input.update(cx, |input, cx| input.set_text("", false, cx));
        }
        None => view.sub.webkit.host_error = true,
    }
    cx.notify();
}

pub fn accept(view: &mut SettingsWindowView, cx: &mut Context<SettingsWindowView>) {
    let ticket = view.sub.webkit.ticket;
    let Some(review) = view.sub.webkit.review.clone().filter(|r| !r.busy) else {
        return;
    };
    if !current(view, ticket, &review.profile) {
        return;
    }
    let Some(window) = view.state.main_window_for(None).cloned() else {
        view.sub
            .webkit
            .errors
            .insert(review.profile, NO_WINDOW.to_owned());
        cx.notify();
        return;
    };
    set_busy(view, true);
    let question = trust_question(&review.package, &review.grants);
    let confirmed = view.host.confirm_in_window(window, question);
    let host = view.host.clone();
    cx.spawn(async move |this, cx| {
        let confirmed = confirmed.await.unwrap_or(false);
        let go = this
            .update(cx, |view, cx| {
                let go = confirmed && current(view, ticket, &review.profile);
                if !go && view.sub.webkit.ticket == ticket {
                    set_busy(view, false);
                    cx.notify();
                }
                go
            })
            .unwrap_or(false);
        if !go {
            return;
        }
        let reply = host.settings_call(SettingsCall::LoadWebKitExtension {
            profile: review.profile.clone(),
            path: review.package.path.clone(),
            fingerprint: review.package.fingerprint.clone(),
            grants: review.grants.clone(),
        });
        let loaded = reply
            .await
            .unwrap_or_else(|_| Err("the browser didn't answer".to_owned()));
        let _ = this.update(cx, |view, cx| {
            if !current(view, ticket, &review.profile) {
                return;
            }
            match loaded {
                Ok(_) => {
                    view.sub.webkit.errors.remove(&review.profile);
                    cancel(view, cx);
                }
                Err(problem) => {
                    view.sub.webkit.errors.insert(review.profile, problem);
                    set_busy(view, false);
                    cx.notify();
                }
            }
        });
    })
    .detach();
    cx.notify();
}

fn set_busy(view: &mut SettingsWindowView, busy: bool) {
    if let Some(review) = view.sub.webkit.review.as_mut() {
        review.busy = busy;
    }
}

pub fn disable(view: &mut SettingsWindowView, id: String, cx: &mut Context<SettingsWindowView>) {
    let Some(profile) = panes::selected_profile(view) else {
        return;
    };
    cancel(view, cx);
    let reply = view
        .host
        .settings_call(SettingsCall::DisableWebKitExtension {
            profile: profile.clone(),
            id,
        });
    cx.spawn(async move |this, cx| {
        let disabled = reply
            .await
            .unwrap_or_else(|_| Err("the browser didn't answer".to_owned()));
        let _ = this.update(cx, |view, cx| {
            match disabled {
                Ok(_) => view.sub.webkit.errors.remove(&profile),
                Err(problem) => view.sub.webkit.errors.insert(profile, problem),
            };
            cx.notify();
        });
    })
    .detach();
}

pub fn run(
    view: &mut SettingsWindowView,
    rest: &str,
    window: &mut Window,
    cx: &mut Context<SettingsWindowView>,
) {
    let (verb, argument) = rest.split_once(':').unwrap_or((rest, ""));
    match verb {
        "load" => review(view, None, window, cx),
        "review" => {
            let path = panes::selected_profile(view)
                .and_then(|profile| list(view, &profile))
                .and_then(|list| list.extensions.into_iter().find(|row| row.id == argument))
                .map(|row| row.path);
            if path.is_some() {
                review(view, path, window, cx);
            }
        }
        "disable" => disable(view, argument.to_owned(), cx),
        "permission" | "origin" => {
            let Some((on, value)) = argument.split_once(':') else {
                return;
            };
            if verb == "permission" {
                select_permission(view, value, on == "true", cx);
            } else {
                select_origin(view, value, on == "true", cx);
            }
        }
        "addHost" => add_host(view, cx),
        "cancel" => {
            if view.sub.webkit.review.as_ref().is_none_or(|r| !r.busy) {
                cancel(view, cx);
            }
        }
        "accept" => accept(view, cx),
        _ => {}
    }
}

fn button(view: &SettingsWindowView, id: String, label: &str, msg: Msg) -> PushButton {
    PushButton::new(
        gpui::ElementId::Name(id.into()),
        label.to_owned(),
        &view.look.p,
    )
    .on_click(view.emit.click(msg))
}

fn tagged(selector: String, element: impl IntoElement) -> AnyElement {
    div()
        .debug_selector(move || selector)
        .child(element)
        .into_any_element()
}

pub fn load_button(view: &SettingsWindowView) -> AnyElement {
    let state = &view.sub.webkit;
    let available = panes::selected_profile(view)
        .and_then(|profile| list(view, &profile))
        .is_some_and(|list| list.available);
    let busy = state.review.as_ref().is_some_and(|r| r.busy);
    let label = if state.choosing {
        "Inspecting…"
    } else {
        "Load Folder…"
    };
    tagged(
        "webkit-load".to_owned(),
        button(view, "webkit-load".to_owned(), label, command("load"))
            .disabled(!available || state.choosing || busy),
    )
}

fn caption(view: &SettingsWindowView, text: impl Into<SharedString>, warns: bool) -> gpui::Div {
    let p = view.look.p;
    div()
        .text_size(px(type_size::caption()))
        .line_height(px(line_height::caption()))
        .text_color(if warns {
            p.destructive
        } else {
            p.text_secondary
        })
        .child(text.into())
}

fn block(child: impl IntoElement) -> gpui::Div {
    div().px(px(12.)).py(px(8.)).child(child)
}

fn choice(
    view: &SettingsWindowView,
    id: String,
    title: String,
    note: String,
    checked: bool,
    disabled: bool,
    msg: impl Fn(bool) -> Msg + 'static,
) -> AnyElement {
    let emit = view.emit.clone();
    let selector = id.clone();
    block(
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(
                div().self_start().debug_selector(move || selector).child(
                    Checkbox::new(SharedString::from(id), checked, title, &view.look.p)
                        .disabled(disabled)
                        .on_toggle(move |on, window, cx| emit.send(msg(on), window, cx)),
                ),
            )
            .child(caption(view, note, false).pl(px(22.))),
    )
    .into_any_element()
}

fn installed_row(view: &SettingsWindowView, row: WebKitExtensionRow, held: bool) -> AnyElement {
    let p = view.look.p;
    let icon = row
        .icon
        .as_deref()
        .and_then(crate::primitives::favicon::decode_data_uri);
    let image = match icon {
        Some(image) => gpui::img(image).size(px(ICON_SIDE)).into_any_element(),
        None => crate::primitives::icons::icon(
            crate::primitives::icons::Icon::PuzzleExtension,
            ICON_SIDE * 0.6,
            p.text_secondary,
        )
        .into_any_element(),
    };
    let review_label = if row.enabled {
        "Review Access…"
    } else {
        "Review and Enable…"
    };
    let id = row.id.clone();
    let mut controls = div().flex().gap(px(8.)).child(tagged(
        format!("webkit-review:{id}"),
        button(
            view,
            format!("webkit-review:{id}"),
            review_label,
            command(format!("review:{id}")),
        )
        .disabled(held),
    ));
    if row.enabled {
        controls = controls.child(tagged(
            format!("webkit-disable:{id}"),
            button(
                view,
                format!("webkit-disable:{id}"),
                "Disable",
                command(format!("disable:{id}")),
            ),
        ));
    }
    tagged(
        format!("webkit-extension:{id}"),
        Row::new(
            gpui::ElementId::Name(format!("webkit-extension:{id}").into()),
            &p,
        )
        .native(true)
        .icon(div().flex_none().size(px(ICON_SIDE)).child(image))
        .title_element(
            div()
                .text_size(px(type_size::body()))
                .line_height(px(line_height::body()))
                .child(format!("{} · {}", row.name, row.version)),
        )
        .description(row_description(&row))
        .child(controls),
    )
}

fn review_parts(view: &SettingsWindowView, review: &Review) -> Vec<AnyElement> {
    let p = view.look.p;
    let package = &review.package;
    let grants = &review.grants;
    let busy = review.busy;
    let mut parts = vec![tagged(
        "webkit-review".to_owned(),
        block(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(type_size::body()))
                        .line_height(px(line_height::body()))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(format!("Review {} · {}", package.name, package.version)),
                )
                .child(caption(view, REVIEW_NOTE, false)),
        ),
    )];
    for permission in &package.requested_permissions {
        let supported = package.supported_permissions.contains(permission);
        let note = if supported {
            permission.clone()
        } else {
            format!("{permission} is unsupported and will remain denied.")
        };
        let name = permission.clone();
        parts.push(choice(
            view,
            format!("webkit-permission:{permission}"),
            permission_detail(permission).to_owned(),
            note,
            grants.permissions.contains(permission),
            busy || !supported,
            move |on| command(format!("permission:{on}:{name}")),
        ));
    }
    let every: Vec<&str> = ALL_WEBSITES
        .iter()
        .copied()
        .filter(|pattern| grantable(pattern, &package.requested_origins, false))
        .collect();
    let mut origins: Vec<&str> = package
        .requested_origins
        .iter()
        .map(String::as_str)
        .collect();
    for pattern in every
        .iter()
        .copied()
        .chain(grants.origins.iter().map(String::as_str))
    {
        if !origins.contains(&pattern) {
            origins.push(pattern);
        }
    }
    for origin in origins {
        let allowed = grantable(origin, &package.requested_origins, false);
        let (title, note) = match every_website(origin) {
            Some(title) if allowed => (
                title.to_owned(),
                format!("Read and change every page on {}.", site_name(origin)),
            ),
            _ => {
                let note = if allowed && exact_host(origin, false) {
                    EXACT_HOST_NOTE
                } else if every.is_empty() {
                    BROAD_RULE_NOTE
                } else {
                    NARROWABLE_NOTE
                };
                (origin.to_owned(), note.to_owned())
            }
        };
        let pattern = origin.to_owned();
        parts.push(choice(
            view,
            format!("webkit-origin:{origin}"),
            title,
            note,
            grants.origins.iter().any(|granted| granted == origin),
            busy || !allowed,
            move |on| command(format!("origin:{on}:{pattern}")),
        ));
    }
    if package.requested_permissions.is_empty() && package.requested_origins.is_empty() {
        parts.push(block(caption(view, NO_ACCESS_NOTE, false)).into_any_element());
    }
    if !package.requested_origins.is_empty() {
        let state = &view.sub.webkit;
        let note = if state.host_error {
            HOST_ERROR
        } else {
            HOST_HINT
        };
        parts.push(
            block(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(type_size::body()))
                            .line_height(px(line_height::body()))
                            .child("Allow an exact HTTPS host"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                text_field_box(&p, state.host_error)
                                    .debug_selector(|| "webkit-host".into())
                                    .w(px(HOST_FIELD_WIDTH))
                                    .children(
                                        state
                                            .host_input
                                            .clone()
                                            .map(|input| div().flex_1().min_w_0().child(input)),
                                    ),
                            )
                            .child(tagged(
                                "webkit-add-host".to_owned(),
                                button(
                                    view,
                                    "webkit-add-host".to_owned(),
                                    "Add",
                                    command("addHost"),
                                )
                                .disabled(busy),
                            )),
                    )
                    .child(caption(view, note, state.host_error)),
            )
            .into_any_element(),
        );
    }
    for message in &package.errors {
        parts.push(block(caption(view, message.clone(), false)).into_any_element());
    }
    let accept_label = if busy {
        "Loading…"
    } else {
        "Review and Load…"
    };
    parts.push(
        block(
            div()
                .flex()
                .justify_end()
                .gap(px(8.))
                .child(tagged(
                    "webkit-cancel".to_owned(),
                    button(
                        view,
                        "webkit-cancel".to_owned(),
                        "Cancel",
                        command("cancel"),
                    )
                    .disabled(busy),
                ))
                .child(tagged(
                    "webkit-accept".to_owned(),
                    button(
                        view,
                        "webkit-accept".to_owned(),
                        accept_label,
                        command("accept"),
                    )
                    .kind(ButtonKind::Primary)
                    .disabled(busy),
                )),
        )
        .into_any_element(),
    );
    parts
}

pub fn parts(view: &SettingsWindowView) -> Vec<AnyElement> {
    let Some(profile) = panes::selected_profile(view) else {
        return Vec::new();
    };
    let state = &view.sub.webkit;
    let held = state.choosing || state.review.as_ref().is_some_and(|r| r.busy);
    let mut parts: Vec<AnyElement> = list(view, &profile)
        .map(|list| list.extensions)
        .unwrap_or_default()
        .into_iter()
        .map(|row| installed_row(view, row, held))
        .collect();
    if let Some(problem) = state.error(&profile) {
        parts.push(tagged(
            "webkit-error".to_owned(),
            block(caption(view, problem.to_owned(), true)),
        ));
    }
    if let Some(review) = state.review.as_ref().filter(|r| r.profile == profile) {
        parts.extend(review_parts(view, review));
    }
    parts
}
