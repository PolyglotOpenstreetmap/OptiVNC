# Standalone SFTP

Select **SFTP** in the standalone OptiVNC window and enter a server, SSH port
and username. On the first connection compare the SHA-256 fingerprint with
the one from your server administrator before choosing **Trust and connect**.
OptiVNC remembers the verified fingerprint for that host and port and refuses
a later mismatch. **Save profile** stores the endpoint and remote path. To
store the password separately in the operating system keyring, select
**Remember password** before connecting.

Use the local and remote path fields or double-click a folder to navigate.
Select files and folders with the mouse (Ctrl/Command and Shift extend the
selection). Use **Upload** for local files and **Download** for remote files
and folder trees. Remote deletion asks for confirmation and only removes
folders when they are empty. Transfers show progress by selected item.

Each connection has a tab, a worker, and its own file selection. Tabs can be
detached and docked. VNC and SFTP sessions remain open when switching
workspaces.

## Flutter integration

Desktop and Flutter share the `optivnc_ssh` crate. The desktop and
CommCenterII can continue importing the transport through `optivnc::ssh`.

The Flutter bindings expose an opaque `SftpSession`. Call `connect` with
the stored fingerprint for the server's host and port. On first connection,
pass no pin and show the `HostKeyUnknown` fingerprint for comparison with a
trusted source. Retry with that pin only after approval. Treat
`HostKeyChanged` as a connection failure that requires investigation. Rust
checks the server key before sending the password and does not persist
credentials or pins.

A connected handle lists directories, uploads and downloads files, creates
folders, removes files and empty folders, and disconnects. Uploads create
or replace the remote file and can leave an incomplete remote file on error.
Downloads publish a new local file only once the transfer completes and
refuse to overwrite an existing destination. Both mobile transfer
operations stream the contents and return the byte count on success.

Regenerate the Rust and Dart bindings from the repository root with Flutter
Rust Bridge 2.13.0 on PATH:

```sh
nice flutter_rust_bridge_codegen generate --config-file flutter_rust_bridge.yaml
```

The [mobile app](../mobile/README.md) provides Local and Remote views. It
imports picked files into app-owned storage and uses the platform share
sheet to export downloads. It stores verified fingerprints and opt-in
passwords in Android or iOS secure storage.
