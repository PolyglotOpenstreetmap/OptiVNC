# Optional modules

Without further configuration OptiVNC is a plain VNC and SFTP client. A
module adds something beyond that and is active only when both are true:

1. the program was built with the module, and
2. a `modules.toml` file turns it on.

## Location

OptiVNC reads `modules.toml` at startup from its settings folder, beside
`rules.toml` (see [RULES.md](RULES.md)):

| System  | Path |
|---------|------|
| Linux   | `$XDG_DATA_HOME/optivnc/modules.toml`, by default `~/.local/share/optivnc/modules.toml` |
| macOS   | `~/Library/Application Support/OptiVNC/modules.toml` |
| Windows | `%APPDATA%\OptiVNC\data\modules.toml` |

A missing file means no modules. If the file cannot be read or is invalid,
every module stays off and the top bar shows the error. Unknown keys are
errors, so a misspelled module name is reported instead of being ignored.

The **⚙ Modules** button in the top bar edits the file for you: it has a
switch for macros and for each on/off key of `[mcp]`. A copy built without
macros leaves the macro switches out. `keep_connected` and the
`[mcp.hosts.…]` tables have no switch: change those in the file by hand.
Saving creates the file if needed, keeps its comments, `keep_connected`
and the `[mcp.hosts.…]` tables, and switches macros on or off at once. A
file with an error is shown with that error and is not rewritten.

A change made to the file by hand takes effect the next time OptiVNC
starts.

## Format

```toml
macros = true

[mcp]
enabled = true
view_screens = true
send_input = true
run_macros = true
edit_macros = true
read_files = true
write_files = true
```

## Modules

### `macros`

Macro recording, playback and editing: the macro toolbar and panel in a VNC
session, and the `play` subcommand on the command line. Build with

    cargo build --release --features macros

If the file turns macros on in a build without them, the top bar says so.
With macros off, `optivnc play …` stops with a message naming the file.

### `[mcp]`

The MCP server, `optivnc mcp`, through which an AI assistant can use
OptiVNC: see [MCP.md](MCP.md). It is part of every build and needs no
feature. `enabled` lets the server run and the assistant read the list of
saved hosts; `view_screens` also lets it look at a saved host's screen,
`send_input` lets it click and type there, `run_macros` lets it run the
macros in the `macros` folder, and `edit_macros` lets it read, add and
change them (both need `macros = true` too).
`read_files` lets it list, read and download files over SFTP and
`write_files` lets it upload new ones. A `[mcp.hosts.<nickname>]` table
changes these for one saved host, or hides it. The GUI is not affected by these
keys.
