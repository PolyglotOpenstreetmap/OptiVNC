//! Flutter Rust Bridge bindings for VNC and SFTP.
//! The public surface lives in [`api`]; `frb_generated` is produced by
//! `flutter_rust_bridge_codegen generate`.

pub mod api;
mod frb_generated;
mod input;
mod pin;
mod pump;

#[cfg(test)]
mod tests;
