// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where this computer keeps what opens the notes without their password:
//! the system's key store, and Windows Hello in front of it.

use app_core::commands::vault::Keys;
use app_core::keystore::{KeyStore, OsKeyStore};

/// A build made to try things, whose notes are encrypted and reset often.
pub fn is_trial() -> bool {
    ["dev-", "preview-"]
        .iter()
        .any(|own| app_brand::VERSION.starts_with(own))
}

/// The shortest password taken, for the notes and for a backup.
pub fn least_password() -> usize {
    if is_trial() { 1 } else { 8 }
}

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
    #[cfg(feature = "driver")]
    if std::env::var_os("KEYS").is_some() {
        return tried::keys();
    }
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

/// What a script that runs the window has in the place of the system's: a
/// test never makes a credential on the computer it runs on. `KEYS=yes` says
/// yes to whatever Windows Hello would ask, and anything else no.
#[cfg(feature = "driver")]
mod tried {
    use std::sync::LazyLock;

    use app_core::commands::vault::Keys;
    use app_core::error::{Error, Result};
    use app_core::keystore::{Authenticator, GuardedKeyStore, MemoryKeyStore};
    use zeroize::Zeroizing;

    struct Answers;

    impl Answers {
        fn turned(bytes: &[u8]) -> Result<Vec<u8>> {
            if std::env::var("KEYS").as_deref() == Ok("yes") {
                Ok(bytes.iter().map(|byte| byte ^ 0x5a).collect())
            } else {
                Err(Error::Cancelled)
            }
        }
    }

    impl Authenticator for Answers {
        fn available(&self) -> bool {
            true
        }
        fn seal(&self, _: &str, secret: &[u8]) -> Result<Vec<u8>> {
            Self::turned(secret)
        }
        fn open(&self, _: &str, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
            Self::turned(sealed).map(Zeroizing::new)
        }
        fn remove(&self, _: &str) -> Result<()> {
            Ok(())
        }
    }

    static STORE: LazyLock<MemoryKeyStore> = LazyLock::new(MemoryKeyStore::default);

    pub fn keys() -> Keys<'static> {
        Keys {
            device: Some(&*STORE),
            guarded: Some(GuardedKeyStore::new(&Answers, &*STORE)),
        }
    }
}
