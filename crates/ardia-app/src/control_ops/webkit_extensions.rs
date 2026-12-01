use std::time::Duration;

use ardia_state::webkit_extensions::WebKitGrants;
use serde::Serialize;
use serde_json::{Value, json};

use super::table::{Done, Run, SocketMethod};
use super::targets::{profile_arg, tab_of};
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;
use crate::webkit::extensions;

const QUICK: Duration = Duration::from_secs(40);
const LOADING: Duration = Duration::from_secs(90);
const TEST_ONLY: &str = "Only a test instance answers this; use Settings › Profiles › Extensions.";

fn text(params: &Value, key: &str) -> String {
    params
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn strings(params: &Value, key: &str) -> Vec<String> {
    params
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

fn grants(params: &Value) -> WebKitGrants {
    WebKitGrants {
        permissions: strings(params, "permissions"),
        origins: strings(params, "origins"),
    }
}

fn answer<T: Serialize>(found: Result<T, String>) -> Result<Value, ControlError> {
    let found = found.map_err(|problem| ControlError::new("failed", problem))?;
    serde_json::to_value(found).map_err(|problem| ControlError::new("failed", problem.to_string()))
}

fn profile_key(c: &AppCoordinator, params: &Value) -> Result<String, ControlError> {
    let profile = profile_arg(&c.store().snapshot(), params.get("profile"))?;
    c.webkit_extension_profile(&profile)
        .map_err(|problem| ControlError::new("failed", problem))
}

fn test_only(c: &AppCoordinator) -> Result<(), ControlError> {
    crate::cli::test_hooks_allowed(c.config.scratch)
        .then_some(())
        .ok_or_else(|| ControlError::new("refused", TEST_ONLY))
}

fn list(c: &AppCoordinator, _connection: u64, params: Value, done: Done) {
    match profile_key(c, &params) {
        Ok(profile) => extensions::list(&profile, Box::new(move |list| done(answer(Ok(list))))),
        Err(problem) => done(Err(problem)),
    }
}

fn disable(c: &AppCoordinator, _connection: u64, params: Value, done: Done) {
    match profile_key(c, &params) {
        Ok(profile) => extensions::disable(
            &profile,
            &text(&params, "id"),
            Box::new(move |change| done(answer(change))),
        ),
        Err(problem) => done(Err(problem)),
    }
}

fn inspect(c: &AppCoordinator, _connection: u64, params: Value, done: Done) {
    if let Err(problem) = test_only(c) {
        return done(Err(problem));
    }
    if !c.prepare_webkit_extensions() {
        return done(Err(ControlError::new(
            "failed",
            extensions::UNSUPPORTED_SYSTEM,
        )));
    }
    extensions::inspect(
        text(&params, "path"),
        Box::new(move |found| done(answer(found))),
    );
}

fn load(c: &AppCoordinator, _connection: u64, params: Value, done: Done) {
    match test_only(c).and_then(|()| profile_key(c, &params)) {
        Ok(profile) => extensions::load(
            &profile,
            text(&params, "path"),
            text(&params, "fingerprint"),
            grants(&params),
            Box::new(move |change| done(answer(change))),
        ),
        Err(problem) => done(Err(problem)),
    }
}

fn grant(c: &AppCoordinator, _connection: u64, params: Value, done: Done) {
    match test_only(c).and_then(|()| profile_key(c, &params)) {
        Ok(profile) => extensions::grant(
            &profile,
            &text(&params, "id"),
            &grants(&params),
            Box::new(move |change| done(answer(change))),
        ),
        Err(problem) => done(Err(problem)),
    }
}

fn show(c: &AppCoordinator, _connection: u64, params: Value, done: Done) {
    let state = c.store().snapshot();
    let found = tab_of(&state, params.get("tab")).and_then(|tab| {
        let listed = state
            .tab(tab.as_str())
            .ok_or_else(|| ControlError::new("failed", extensions::NO_SUCH_PROFILE))?;
        c.webkit_extension_profile(&listed.profile_id)
            .map(|profile| (profile, tab))
            .map_err(|problem| ControlError::new("failed", problem))
    });
    match found {
        Ok((profile, tab)) => extensions::show(
            &profile,
            &text(&params, "id"),
            &tab,
            Box::new(move |shown| done(answer(shown.map(|shown| json!({ "shown": shown }))))),
        ),
        Err(problem) => done(Err(problem)),
    }
}

fn state(c: &AppCoordinator, _connection: u64, params: Value, done: Done) {
    let found = test_only(c)
        .and_then(|()| profile_key(c, &params))
        .and_then(|profile| {
            answer(extensions::snapshot(&profile).map(|found| {
                json!({
                    "keptAwake": found.kept_awake,
                    "tabs": found.tabs,
                    "focusedWindow": found.focused_window,
                })
            }))
        });
    done(found);
}

fn profile_param() -> Value {
    json!({ "type": "string", "description": "A regular profile id; the default profile without it" })
}

fn id_param() -> Value {
    json!({ "type": "string", "description": "An extension id from webkitExtensions.list" })
}

fn list_param(description: &str) -> Value {
    json!({ "type": "array", "items": { "type": "string" }, "maxItems": 256, "description": description })
}

pub const METHODS: &[SocketMethod] = &[
    SocketMethod {
        name: "webkitExtensions.list",
        mutates: false,
        description: "A profile's WebKit extensions, once its saved ones have been restored",
        params: || json!({ "type": "object", "properties": { "profile": profile_param() }, "additionalProperties": false }),
        result: "{available, extensions: [extension]}",
        run: Run::Later(list),
        wait: Some(QUICK),
    },
    SocketMethod {
        name: "webkitExtensions.disable",
        mutates: true,
        description: "Turn a WebKit extension off in a profile, keeping its stored data",
        params: || json!({ "type": "object", "properties": { "profile": profile_param(), "id": id_param() }, "required": ["id"], "additionalProperties": false }),
        result: "{row, pagesReloaded}",
        run: Run::Later(disable),
        wait: Some(QUICK),
    },
    SocketMethod {
        name: "webkitExtensions.show",
        mutates: true,
        description: "Press an extension's toolbar button for the selected WebKit page in a tab",
        params: || json!({ "type": "object", "properties": { "tab": { "type": "string", "description": "The selected tab's id" }, "id": id_param() }, "required": ["tab", "id"], "additionalProperties": false }),
        result: "{shown}",
        run: Run::Later(show),
        wait: Some(QUICK),
    },
    SocketMethod {
        name: "webkitExtensions.state",
        mutates: false,
        description: "Test instances only: the tabs a profile's extensions see and the backgrounds kept awake",
        params: || json!({ "type": "object", "properties": { "profile": profile_param() }, "additionalProperties": false }),
        result: "{keptAwake, tabs, focusedWindow}",
        run: Run::Later(state),
        wait: Some(QUICK),
    },
    SocketMethod {
        name: "webkitExtensions.inspect",
        mutates: false,
        description: "Test instances only: what an unpacked extension folder asks for, and its fingerprint",
        params: || json!({ "type": "object", "properties": { "path": { "type": "string", "description": "An absolute folder path" } }, "required": ["path"], "additionalProperties": false }),
        result: "{path, fingerprint, name, version, requestedPermissions, requestedOrigins, supportedPermissions, errors}",
        run: Run::Later(inspect),
        wait: Some(LOADING),
    },
    SocketMethod {
        name: "webkitExtensions.load",
        mutates: true,
        description: "Test instances only: load an inspected folder with the grants given",
        params: || {
            json!({ "type": "object", "properties": {
                "profile": profile_param(),
                "path": { "type": "string", "description": "The inspected folder" },
                "fingerprint": { "type": "string", "description": "The inspection's fingerprint" },
                "permissions": list_param("Extension APIs to allow"),
                "origins": list_param("Website patterns to allow")
            }, "required": ["path", "fingerprint"], "additionalProperties": false })
        },
        result: "{row, pagesReloaded}",
        run: Run::Later(load),
        wait: Some(LOADING),
    },
    SocketMethod {
        name: "webkitExtensions.grant",
        mutates: true,
        description: "Test instances only: replace a loaded extension's grants",
        params: || {
            json!({ "type": "object", "properties": {
                "profile": profile_param(),
                "id": id_param(),
                "permissions": list_param("Extension APIs to allow"),
                "origins": list_param("Website patterns to allow")
            }, "required": ["id"], "additionalProperties": false })
        },
        result: "{row, pagesReloaded}",
        run: Run::Later(grant),
        wait: Some(QUICK),
    },
];
