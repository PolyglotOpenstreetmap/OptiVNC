//! Whether the system's password store (the OS keyring) works. When it does
//! not, nothing can be remembered: the user enters the password every time and
//! confirms each server's certificate, instead of OptiVNC trusting either.

use std::sync::atomic::{AtomicBool, Ordering};

static UNAVAILABLE: AtomicBool = AtomicBool::new(false);

/// Shown wherever a password is asked for while the store is unavailable.
pub const NOTICE: &str = "OptiVNC cannot use your system's password store, so it cannot save \
                          passwords. Enter the password each time you connect.";

/// Take note of what a keyring call returned. An entry that does not exist is
/// an answer too: the store works.
pub fn noted<T>(result: Result<T, keyring::Error>) -> Result<T, keyring::Error> {
    let failed = matches!(&result, Err(error) if !matches!(error, keyring::Error::NoEntry));
    UNAVAILABLE.store(failed, Ordering::Relaxed);
    result
}

/// Whether the last keyring call failed.
pub fn unavailable() -> bool {
    UNAVAILABLE.load(Ordering::Relaxed)
}

/// Show [`NOTICE`] while it applies.
pub fn notice(ui: &mut egui::Ui) {
    if unavailable() {
        ui.colored_label(ui.visuals().warn_fg_color, NOTICE);
    }
}
