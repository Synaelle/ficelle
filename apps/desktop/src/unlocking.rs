// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where this computer keeps what opens the notes without their password:
//! the system's key store, and Windows Hello in front of it.

use app_core::commands::vault::Keys;
use app_core::keystore::{KeyStore, OsKeyStore};

/// The system's key store, `None` when it does not answer, as on a Linux
/// desktop with no secret service.
fn device() -> Option<&'static dyn KeyStore> {
    OsKeyStore
        .get("availability-probe")
        .is_ok()
        .then_some(&OsKeyStore as &dyn KeyStore)
}

/// Both of them, for what the core does with a vault. It asks the system: not
/// for each frame.
pub fn keys() -> Keys<'static> {
    Keys {
        device: device(),
        #[cfg(windows)]
        guarded: Some(app_core::keystore::GuardedKeyStore::new(
            &crate::hello::WindowsHello,
            &OsKeyStore,
        )),
        #[cfg(not(windows))]
        guarded: None,
    }
}
