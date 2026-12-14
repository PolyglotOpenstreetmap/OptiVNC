# Host rules

Some sites run many devices behind one relay host and tell them apart by
port, with each device's VNC and SSH ports derived from the same digits.
A rules file teaches OptiVNC such conventions, so switching between VNC
and SFTP (see [SFTP.md](SFTP.md)) finds the right port and account even for
hosts you have not saved. The source contains no site rules; you supply
them.

## Location

OptiVNC reads `rules.toml` at startup from its settings folder, the same
folder that holds its other settings:

| System  | Path |
|---------|------|
| Linux   | `$XDG_DATA_HOME/optivnc/rules.toml`, by default `~/.local/share/optivnc/rules.toml` |
| macOS   | `~/Library/Application Support/OptiVNC/rules.toml` |
| Windows | `%APPDATA%\OptiVNC\data\rules.toml` |

**Import rules…** in the top bar picks a file, validates it and copies it
there. It asks before replacing an existing file and applies the new rules
immediately. A file that does not validate is not copied.

A missing file means no rules. If the file cannot be read or is invalid,
OptiVNC starts without rules and shows the error in the top bar; hover
over it for the full message.

## Format

```toml
[[rule]]
name = "Example relay"                 # shown in messages
hosts = ["relay.example.com", "*.relay.example.net"]
vnc_port  = "5####"
sftp_port = "4####"

[[rule.account]]
username = "user"
remote_dir = "/"
local_dir = "~/Documents/Devices"

[[rule.account]]
username = "technician"
remote_dir = "/home/technician"
```

Each `[[rule]]` has:

- `name` (required): a label for the rule.
- `hosts` (required, not empty): host names, compared without regard to
  case. `*` matches any run of characters, so `*.relay.example.net`
  matches `eu.relay.example.net` but not `relay.example.net`.
- `vnc_port` and `sftp_port` (optional): port patterns, see below.
- `vnc_file_marker` (optional): how the name of a `.vnc` file tells which
  device it is for, see below.
- `[[rule.account]]` entries (optional): `username`, an optional absolute
  `remote_dir` and an optional `local_dir`.

Unknown keys are errors, so a misspelled key is reported instead of being
ignored.

## Port patterns

A pattern has 1 to 5 characters, each a digit or `#`. Literal digits must
match the port exactly. Each `#` captures one digit, and the captured
digits fill the other pattern's `#` places in the same order. With the
example rule, VNC port 51234 on `relay.example.com` maps to SFTP port
41234, and SFTP port 41234 maps back to VNC port 51234. VNC port 61234 or
5900 does not match the rule.

A pattern without `#` is a fixed port: `sftp_port = "2222"` (or
`sftp_port = 2222`) gives 2222 for every matching VNC port.

- When both patterns contain `#`, they must contain the same number.
- A mapping into a pattern with `#` needs a source pattern with `#`; a
  fixed target always works.
- An omitted key matches any port as a source and leaves that direction
  unmapped as a target. With only `sftp_port = 2222`, every VNC port on
  the rule's hosts maps to SFTP port 2222, and SFTP does not map back.
- A result that would start with 0 or exceed 65535 is not mapped.

For each direction the first rule whose hosts and source pattern match
and which produces a port wins. Later rules can provide broader fallbacks.

## Telling a device from the name of its `.vnc` file

A `.vnc` file may hold another address of a device you already saved, for
example its address on a private network while the saved host is its port
on a relay. If the file's name carries the device's number, a rule can make
the link:

```toml
[[rule]]
name = "Example relay"
hosts = ["relay.example.com"]
vnc_port  = "5####"
vnc_file_marker = "SN"
```

`vnc_file_marker` is the text that precedes the number in the file name. It
is compared without regard to case, and separators (spaces, `-`, `_`, …)
may sit between it and the number. The number goes into the `#`s of
`vnc_port`, with leading zeros added or dropped to fit, so
`Tower SN0306.vnc`, `sn-306.vnc` and `Device_SN_0306.vnc` all name VNC port
50306.

When such a file is opened and a saved host has that port on one of the
rule's `hosts`:

- that saved host is shown as selected, and the connection goes to the
  address in the file;
- once the connection succeeds, the file's address is added to the saved
  host as [another address](SFTP.md#several-addresses-for-one-host), so it
  shares the host's nickname and SFTP accounts. Nothing is added if the
  connection fails or goes elsewhere.

If no saved host has that port, the file opens as any other. The marker
must be letters only, and the rule needs a `vnc_port` with `#`. A name with
more digits than the pattern has `#`s names no device.

## Accounts

When a saved host has no SFTP accounts, or when you switch to SFTP for a
host that is not saved, OptiVNC uses the accounts of the first rule that
matches the host and the VNC port (when that rule has a VNC pattern).
The first account is filled in; the others appear in the account list,
marked "from rules", for as long as the form stays on that server and SFTP
port. Saving such an account stores it on the host.

An account's `remote_dir` is the remote folder opened after connecting
(blank means `/`) and its `local_dir` the folder shown in the local pane
(blank keeps the current one). `local_dir` is a full path, or starts with
`~/` for a folder in your home folder, so one rules file can be shared
between people. Folders saved with an account on a host take precedence
over the rule's.

If you type an unsaved server and port in the SFTP form yourself, the
account list offers the accounts of the first rule that matches the host
and the SFTP port (when that rule has an SFTP pattern). That can be a
different rule than the VNC switch would use.

## Precedence

A saved host's own settings always win: its VNC port, and its SFTP port
when one is stored. Rules apply only where the host list has no answer,
and port 22 (SFTP) or 5900 (VNC) applies when neither does.

## Errors

Validation reports the rule number and name, for example:

- `rule 2 ("Example relay"): vnc_port "5####" has 4 '#' but sftp_port "4###" has 3; they must have the same number`
- `rule 1 ("Lab"): hosts is empty`
- `rule 1 ("Lab"): vnc_port: "5x###" is not a port pattern: …`
- TOML syntax errors and unknown keys, with line and column.
