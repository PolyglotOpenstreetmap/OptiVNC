# OptiVNC

A VNC and SFTP client written in Rust: a desktop GUI, an embeddable library and a
Flutter mobile client (see [mobile/README.md](mobile/README.md)).

## Build

    cargo build --release

Macro recording, playback and editing are an optional module. It has to be
built in and then switched on in `modules.toml`
(see [docs/MODULES.md](docs/MODULES.md)):

    cargo build --release --features macros

The Rust crates are `optivnc`, `optivnc_core`, `optivnc_ssh` and `optivnc_ffi`.

## Documentation

- [docs/SFTP.md](docs/SFTP.md): SFTP, the saved host list shared with VNC and
  switching between VNC and SFTP
- [docs/RULES.md](docs/RULES.md): rules for ports and default accounts
- [docs/HOSTS.md](docs/HOSTS.md): hosts supplied by another program
- [docs/MULTI_HOST.md](docs/MULTI_HOST.md): several VNC sessions at once
- [docs/MODULES.md](docs/MODULES.md): optional modules (macros, MCP), off by default
- [docs/MCP.md](docs/MCP.md): the MCP server for AI assistants

## License

MPL-2.0, see [LICENSE](LICENSE). Third-party dependencies and the fonts
bundled by egui keep their own licenses.
