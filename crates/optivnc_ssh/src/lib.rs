//! Generic SSH / SFTP / port-forward transport.
//!
//! Pure mechanism, shared by every app built on this crate: no UI types, no
//! application policy (port rules, device types, which passwords to try in
//! which order, which remote files matter). Callers pass plain parameters.
//!
//! Design rules:
//! * Everything is a per-session object. There are no globals or statics, so
//!   any number of sessions (hosts) can be alive at once, in any threads.
//! * The API is `async` and runtime-agnostic: the caller owns the Tokio
//!   runtime (a throw-away `Runtime::block_on` for one-shot jobs, or a
//!   long-lived one for sessions that must stay open, e.g. a [`PortForward`]).
//!   All session types are `Send + Sync`.
//! * Errors are human-readable `String`s (they are shown to users verbatim).

mod keys;
mod session;
mod sftp;
mod tunnel;

pub use keys::{KeyError, SshKey};
pub use russh::keys::HashAlg;
pub use session::{
    AcceptAllHostKeys, ClientHandler, HostKeyPolicy, PublicKey, SshConnectOptions, SshSession,
};
pub use sftp::{
    DownloadSummary, Sftp, SftpConnection, SftpEntry, SkippedDownload, TreeDownload,
    local_file_times, set_local_file_times,
};
pub use tunnel::PortForward;
