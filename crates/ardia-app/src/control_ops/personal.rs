use serde_json::{Value, json};

use super::table::{Run, SocketMethod};
use super::targets::profile_arg;
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;

const TEST_ONLY: &str = "Only a test instance answers this.";

fn state(c: &AppCoordinator, _connection: u64, params: &Value) -> Result<Value, ControlError> {
    if !crate::cli::test_hooks_allowed(c.config.scratch) {
        return Err(ControlError::new("refused", TEST_ONLY));
    }
    let snapshot = c.store().snapshot();
    let profile = profile_arg(&snapshot, params.get("profile"))?;
    answer(&snapshot.engine_profile(&profile))
}

#[cfg(target_os = "macos")]
fn answer(engine_profile: &str) -> Result<Value, ControlError> {
    use crate::webkit::page::{extension_store_id, uuid_string};

    let status = crate::personal::status();
    let imported: Vec<Value> = crate::personal::imported_stores::mapped()
        .iter()
        .map(|found| json!({ "profile": found.profile, "storeId": uuid_string(&found.store) }))
        .collect();
    Ok(json!({
        "launch": crate::personal::current().name(),
        "mockKeychain": status.mock_keychain,
        "webCrypto": status.web_crypto,
        "importedStores": imported,
        "storeId": extension_store_id(engine_profile),
    }))
}

#[cfg(not(target_os = "macos"))]
fn answer(_engine_profile: &str) -> Result<Value, ControlError> {
    Err(ControlError::new(
        "failed",
        "Only the Mac app answers this.",
    ))
}

pub const METHODS: &[SocketMethod] = &[SocketMethod {
    name: "personal.state",
    mutates: false,
    description: "Test instances only: how this build was authorised, its keychain state and the website data stores it maps",
    params: || json!({ "type": "object", "properties": { "profile": { "type": "string", "description": "A regular profile id; the default profile without it" } }, "additionalProperties": false }),
    result: "{launch, mockKeychain, webCrypto, importedStores, storeId}",
    run: Run::Now(state),
    wait: None,
}];
