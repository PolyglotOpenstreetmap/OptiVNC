//! Persistent storage for pinned TLS certificate fingerprints (trust on first
//! use). The core only defines the interface; each platform plugs in what it
//! has (desktop: the OS keyring, mobile: its secure store).
//!
//! The default store is in-memory, so pins last for the process. A store
//! installed with [`set_pin_store`] is used for every later connection.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, RwLock};

/// What [`PinStore::get`] returns when the store cannot be read. It matches no
/// fingerprint, so the server is refused until the user confirms it.
pub const STORE_UNAVAILABLE: &str = "pin-store-unavailable";

/// Keyed by `host:port`; values are SHA-256 certificate fingerprints (hex).
pub trait PinStore: Send + Sync {
    /// The pin, `None` if there is none, or [`STORE_UNAVAILABLE`].
    fn get(&self, target: &str) -> Option<String>;
    fn set(&self, target: &str, fingerprint: &str) -> Result<(), String>;
    /// Remove the pin. Removing a pin that does not exist is not an error.
    fn clear(&self, target: &str) -> Result<(), String>;
}

/// Process-lifetime store; the default when nothing else is installed.
#[derive(Default)]
pub struct MemoryPinStore {
    pins: Mutex<HashMap<String, String>>,
}

impl MemoryPinStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl PinStore for MemoryPinStore {
    fn get(&self, target: &str) -> Option<String> {
        self.pins.lock().ok()?.get(target).cloned()
    }

    fn set(&self, target: &str, fingerprint: &str) -> Result<(), String> {
        self.pins
            .lock()
            .map_err(|_| "pin store poisoned".to_string())?
            .insert(target.to_string(), fingerprint.to_string());
        Ok(())
    }

    fn clear(&self, target: &str) -> Result<(), String> {
        self.pins
            .lock()
            .map_err(|_| "pin store poisoned".to_string())?
            .remove(target);
        Ok(())
    }
}

fn slot() -> &'static RwLock<Arc<dyn PinStore>> {
    static STORE: OnceLock<RwLock<Arc<dyn PinStore>>> = OnceLock::new();
    STORE.get_or_init(|| RwLock::new(Arc::new(MemoryPinStore::new())))
}

/// Install the store used for all subsequent TLS connections.
pub fn set_pin_store(store: Arc<dyn PinStore>) {
    if let Ok(mut s) = slot().write() {
        *s = store;
    }
}

/// The currently installed store.
pub fn pin_store() -> Arc<dyn PinStore> {
    match slot().read() {
        Ok(s) => Arc::clone(&s),
        Err(e) => Arc::clone(&e.into_inner()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_store_round_trip() {
        let s = MemoryPinStore::new();
        assert_eq!(s.get("h:1"), None);
        s.set("h:1", "ab").unwrap();
        assert_eq!(s.get("h:1").as_deref(), Some("ab"));
        s.clear("h:1").unwrap();
        assert_eq!(s.get("h:1"), None);
    }
}
