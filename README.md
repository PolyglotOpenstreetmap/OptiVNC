# OptiVNC

A VNC and SFTP client written in Rust: a desktop GUI, an embeddable library and a
Flutter mobile client (see [mobile/README.md](mobile/README.md)).

## Build

    cargo build --release

Macro recording, playback and editing are an optional module:

    cargo build --release --features macros

The Rust crates are `optivnc`, `optivnc_core`, `optivnc_ssh` and `optivnc_ffi`.

## License

MPL-2.0, see [LICENSE](LICENSE). Third-party dependencies and the fonts
bundled by egui keep their own licenses.
