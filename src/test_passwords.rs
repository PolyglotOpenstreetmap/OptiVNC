//! A password store in memory. The process has only one store, so all tests
//! that need one share this; they use hosts of their own.

use std::collections::HashMap;
use std::sync::{Mutex, Once};

static SAVED: Mutex<Option<HashMap<String, Vec<u8>>>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut HashMap<String, Vec<u8>>) -> R) -> R {
    f(SAVED.lock().unwrap().get_or_insert_default())
}

/// Use this store instead of the computer's own.
pub(crate) fn install() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| keyring::set_default_credential_builder(Box::new(Store)));
}

/// OptiVNC's password for `key`.
pub(crate) fn saved(key: &str) -> Option<String> {
    with(|all| all.get(&format!("optivnc/{key}")).cloned())
        .map(|bytes| String::from_utf8(bytes).unwrap())
}

#[derive(Debug)]
struct Entry(String);

impl keyring::credential::CredentialApi for Entry {
    fn set_secret(&self, secret: &[u8]) -> keyring::Result<()> {
        with(|all| all.insert(self.0.clone(), secret.to_vec()));
        Ok(())
    }
    fn get_secret(&self) -> keyring::Result<Vec<u8>> {
        with(|all| all.get(&self.0).cloned()).ok_or(keyring::Error::NoEntry)
    }
    fn delete_credential(&self) -> keyring::Result<()> {
        with(|all| all.remove(&self.0));
        Ok(())
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

struct Store;

impl keyring::credential::CredentialBuilderApi for Store {
    fn build(
        &self,
        _: Option<&str>,
        service: &str,
        user: &str,
    ) -> keyring::Result<Box<keyring::Credential>> {
        Ok(Box::new(Entry(format!("{service}/{user}"))))
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}
