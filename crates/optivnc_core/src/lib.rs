//! Headless VNC (RFB) core: protocol client, framebuffer, input mapping and a
//! session API. No GUI, OCR or OS credential-store dependencies.

pub mod error;
pub mod framebuffer;
#[cfg(any(test, feature = "test-util"))]
pub mod hostile;
pub mod input;
pub mod session;
pub mod vnc;

pub use session::Session;
