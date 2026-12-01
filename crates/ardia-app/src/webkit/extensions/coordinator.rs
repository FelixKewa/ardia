use std::rc::Rc;

use ardia_state::ProfileId;

use super::{Environment, NO_SUCH_PROFILE, UNSUPPORTED_SYSTEM};
use crate::coordinator::AppCoordinator;

impl AppCoordinator {
    pub(crate) fn prepare_webkit_extensions(&self) -> bool {
        if !self.offers_webkit() || !super::available() {
            return false;
        }
        let Some(data_dir) = self.config.data_dir.clone() else {
            return false;
        };
        let me = self.weak();
        super::init(Environment {
            data_dir,
            test: crate::cli::test_hooks_allowed(self.config.scratch),
            spawn: Rc::new(move |task| {
                if let Some(me) = me.upgrade() {
                    me.spawn(task);
                }
            }),
        });
        true
    }

    pub(crate) fn webkit_extension_profile(&self, profile: &ProfileId) -> Result<String, String> {
        if !self.prepare_webkit_extensions() {
            return Err(UNSUPPORTED_SYSTEM.to_owned());
        }
        let state = self.store().snapshot();
        if profile.is_incognito() || state.profile(profile.as_str()).is_none() {
            return Err(NO_SUCH_PROFILE.to_owned());
        }
        Ok(state.engine_profile(profile))
    }

    pub(crate) fn forget_webkit_extensions(&self, key: &str) {
        if !self.prepare_webkit_extensions() {
            return;
        }
        super::forget_profile(
            key,
            Box::new(|removed| {
                if !removed {
                    log::warn!("a deleted profile's WebKit extension data may remain");
                }
            }),
        );
    }
}
