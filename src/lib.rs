pub mod automation;
pub mod bridge;
pub mod connections;
pub mod credentials;
pub mod gui;
#[cfg(test)]
mod hostile_file_tests;
pub mod hosts;
pub mod keyring_pins;
pub mod launch;
#[cfg(feature = "macros")]
pub mod macro_engine;
#[cfg(feature = "macros")]
pub mod ocr;
pub mod mcp;
pub mod mcp_picture;
pub mod modules;
pub mod provided_hosts;
pub mod rules;
pub mod session_manager;
mod settings_file;
pub mod single_instance;
#[cfg(test)]
mod test_passwords;
pub mod vnc_file;

// The headless core lives in `optivnc_core`; re-exported so existing
// `crate::vnc::…`, `crate::error::…` paths keep working.
pub use optivnc_core::{error, framebuffer, input, session, vnc};
pub use optivnc_ssh as ssh;

pub use gui::OptiVncApp;
