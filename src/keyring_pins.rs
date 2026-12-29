//! OS-keyring backed [`PinStore`] for TLS certificate pins. Service name and
//! `host:port` entry keys are unchanged, so pins saved by earlier versions
//! keep working.

use std::sync::Arc;

use optivnc_core::vnc::{PinStore, STORE_UNAVAILABLE, set_pin_store};

use crate::credentials::noted;

const KEYRING_SERVICE: &str = "optivnc_tls";

pub struct KeyringPinStore;

impl PinStore for KeyringPinStore {
    fn get(&self, target: &str) -> Option<String> {
        pin_from(noted(
            keyring::Entry::new(KEYRING_SERVICE, target).and_then(|e| e.get_password()),
        ))
    }

    fn set(&self, target: &str, fingerprint: &str) -> Result<(), String> {
        keyring::Entry::new(KEYRING_SERVICE, target)
            .and_then(|e| e.set_password(fingerprint))
            .map_err(|e| e.to_string())
    }

    fn clear(&self, target: &str) -> Result<(), String> {
        let entry = keyring::Entry::new(KEYRING_SERVICE, target).map_err(|e| e.to_string())?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// Only a keyring that says there is no entry means that there is no pin.
fn pin_from(answer: Result<String, keyring::Error>) -> Option<String> {
    match answer {
        Ok(pin) => Some(pin),
        Err(keyring::Error::NoEntry) => None,
        Err(error) => {
            tracing::warn!("keyring: could not read a saved certificate: {error}");
            Some(STORE_UNAVAILABLE.into())
        }
    }
}

/// Make the OS keyring the store for all TLS pins in this process. Safe to
/// call from every entry point; only the first call installs.
pub fn install() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| set_pin_store(Arc::new(KeyringPinStore)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unreadable_keyring_is_not_a_missing_pin() {
        let locked = keyring::Error::NoStorageAccess("locked".into());
        assert_eq!(pin_from(Err(locked)).as_deref(), Some(STORE_UNAVAILABLE));
        assert_eq!(pin_from(Err(keyring::Error::NoEntry)), None);
        assert_eq!(pin_from(Ok("ab".into())).as_deref(), Some("ab"));
    }
}
