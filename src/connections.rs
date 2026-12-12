use serde::{Deserialize, Serialize};

/// A saved VNC connection profile. The password is never stored here — it
/// lives in the OS keyring, keyed by `host:port` (see `gui::app`), the same
/// way a connection typed in manually already works.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SavedConnection {
    pub nickname: String,
    pub host: String,
    pub port: u16,
}
