# MCP server

The Model Context Protocol (MCP) lets an AI assistant use tools that a
program offers. `optivnc mcp` is such a server: the assistant's host
program starts it and talks to it over standard input and output.

It is an optional module and off by default. Nothing runs until you turn it
on in `modules.toml` (see [MODULES.md](MODULES.md)), and each thing the
assistant may do beyond reading your host list is a separate permission.

## Turning it on

```toml
[mcp]
enabled = true        # the assistant may read the list of saved hosts
view_screens = true   # ... and look at a saved host's screen
```

Then add OptiVNC to your assistant's MCP servers as a command, for example:

```json
{
  "mcpServers": {
    "optivnc": { "command": "optivnc", "args": ["mcp"] }
  }
}
```

With the server off, `optivnc mcp` stops with a message naming the file.
A change to `modules.toml` applies the next time the server is started.

## Tools

| Tool | Needs | What it does |
|------|-------|--------------|
| `list_hosts` | `enabled` | Saved hosts: nickname, every address with its VNC and SFTP port, SFTP account names. |
| `screen_info` | `view_screens` | Connects to a saved host over VNC and reports the desktop name and resolution. |
| `screenshot` | `view_screens` | Connects to a saved host over VNC and returns its screen as a PNG image. |

`screen_info` and `screenshot` take `host`, a nickname from `list_hosts`,
and optionally `address` (`name:vnc_port`) to pick one of that host's other
addresses. Without `view_screens` they are not offered, and a call is
refused.

All three only read. No tool sends keys or mouse input, transfers files or
changes a setting.

## What the assistant cannot do

- **See or supply a password.** Connections use the password stored in the
  system keyring for that address. A host without a stored password cannot
  be looked at until you have connected to it once in OptiVNC.
- **Reach a host you did not save.** The screen tools accept nicknames
  only, and only addresses saved for that host (including those from a
  [hosts file](HOSTS.md)). An address typed by the assistant is refused.
- **Change your settings.** The server reads the settings folder and
  writes nothing to it.

Connections follow the encryption setting you chose in OptiVNC, and each
tool call makes its own short connection. The host list is read afresh on
every call, so changes made in OptiVNC show up without a restart.

Keep in mind what `view_screens` shares: a screenshot goes to the assistant
and so to its provider. Leave it off for hosts whose screens show things
that must stay private; there is no per-host setting yet.
