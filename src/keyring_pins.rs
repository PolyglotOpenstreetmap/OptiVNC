//! OS-keyring backed [`PinStore`] for TLS certificate pins. Service name and
//! `host:port` entry keys are unchanged, so pins saved by earlier versions
//! keep working.

use std::sync::Arc;

use optivnc_core::vnc::{PinStore, set_pin_store};

const KEYRING_SERVICE: &str = "optivnc_tls";

pub struct KeyringPinStore;

impl PinStore for KeyringPinStore {
    fn get(&self, target: &str) -> Option<String> {
        keyring::Entry::new(KEYRING_SERVICE, target)
            .ok()
            .and_then(|e| e.get_password().ok())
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

/// Make the OS keyring the store for all TLS pins in this process. Safe to
/// call from every entry point; only the first call installs.
pub fn install() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| set_pin_store(Arc::new(KeyringPinStore)));
}
