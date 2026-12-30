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
send_input = true     # ... and click, type and press keys on it
run_macros = true     # ... and run the macros in the macros folder
edit_macros = true    # ... and read, add and change the macros in that folder
read_files = true     # ... and list, read and download files over SFTP
write_files = true    # ... and upload files over SFTP
```

Each key is its own permission; leave out what you do not want to allow.

Then add OptiVNC to your assistant's MCP servers as a command, for example:

```json
{
  "mcpServers": {
    "optivnc": { "command": "optivnc", "args": ["mcp"] }
  }
}
```

These permissions apply to every saved host, unless you make exceptions
for single hosts: see [Per host](#per-host).

With the server off, `optivnc mcp` stops with a message naming the file.
A change to `modules.toml` applies the next time the server is started.

## Tools

| Tool | Needs | What it does |
|------|-------|--------------|
| `list_hosts` | `enabled` | Saved hosts: nickname, every address with its VNC and SFTP port, SFTP account names. |
| `screen_info` | `view_screens` | Connects to a saved host over VNC and reports the desktop name and resolution. |
| `screenshot` | `view_screens` | Connects to a saved host over VNC and returns its screen as a PNG image. |

| `click` | `send_input` | Left, right or double click at a pixel position. |
| `type_text` | `send_input` | Types text (up to 2000 characters). A line break in it presses Enter, a tab presses Tab. |
| `press_key` | `send_input` | One key, optionally with modifiers: `Enter`, `F5`, `Ctrl+c`, `Alt+F4`. With `times` (up to 100) it is pressed that often in one call. |
| `list_macros` | `run_macros` or `edit_macros` | Names of the macros in the macros folder. |
| `run_macro` | `run_macros` | Runs one of those macros on a saved host. |
| `read_macro` | `edit_macros` | Returns one of those macros: its steps and subroutines. |
| `save_macro` | `edit_macros` | Adds a macro to the macros folder, or replaces one there. |
| `save_recording` | `edit_macros` and `send_input` | Saves the input sent to a host in this session as a macro. |
| `list_files` | `read_files` | Lists a remote folder: names, sizes, folders, modification times. |
| `read_text_file` | `read_files` | Returns the text of a remote file of up to 256 KiB. |
| `download_file` | `read_files` | Copies a remote file into the exchange folder. |
| `upload_file` | `write_files` | Copies a file from the exchange folder to the host. |

Every tool that touches a host takes `host`, a nickname from `list_hosts`,
and optionally `address` (`name:vnc_port`) to pick one of that host's other
addresses. A tool whose permission is off is not offered, and a call to it
is refused.

The first three only read. The input and macro tools change what the host
is doing, and are marked for the assistant's host program as not read-only
and possibly destructive, so it can ask you before each use. With
`view_screens` they also return the screen as it is about 0.6 seconds after
the action (or only what changed, see below); without it the assistant acts
blind and only gets a confirmation. Text given to `type_text` is not repeated in the answer.

No tool deletes or renames a file, on the host or on your computer, and
none changes a setting. The only file a tool can overwrite is a macro in
the macros folder, with `edit_macros` (see [Macros](#macros)).

## Working on one screen

The server keeps a host's VNC connection open for two minutes after a
call, so a series of calls signs in once instead of every time. The
connection is a shared one: other viewers of the host stay connected.
`keep_connected` under `[mcp]` sets the number of seconds; `0` closes
the connection after every call.

```toml
[mcp]
keep_connected = 600
```

After `click`, `type_text`, `press_key` and `run_macro` the server waits
until the screen has stopped changing (at most four seconds) before it
reads it, and says so in words when nothing changed at all.

`click`, `type_text` and `press_key` take `only_if_unchanged: true`. The
input is then sent only if the screen still looks as in the last picture
the assistant was shown of that host; a clock or a blinking cursor does
not count as a change, another page does. If it changed, or no picture
was shown yet, nothing is sent. It needs `view_screens` on that host.

## Per host

A `[mcp.hosts.<nickname>]` table says what is different on one saved host.
A key you leave out follows `[mcp]`, and a host without a table follows
`[mcp]` entirely.

```toml
[mcp]
enabled = true
view_screens = true          # looking is allowed on every host ...

[mcp.hosts.Testbox]
send_input = true            # ... clicking and typing only on Testbox,
read_files = true            # and reading files only there

[mcp.hosts."Kerk Noord"]     # quotes for a nickname with spaces or dots
view_screens = false         # this screen stays private

[mcp.hosts.Safe]
addresses = ["10.1.2.3:5900"]   # this machine, whatever it is called
hidden = true                # the assistant never learns this host exists
```

- The keys are `view_screens`, `send_input`, `run_macros`, `read_files`
  and `write_files`, each `true` or `false`, then `hidden` and
  `addresses`. `enabled` and `edit_macros` are not about a host and belong
  in `[mcp]` only.
- A table can allow more than `[mcp]` does as well as less. So you can
  leave everything off in `[mcp]` and allow things on a few hosts, or
  allow things everywhere and take them away on a few.
- A hidden host is left out of `list_hosts`, and every tool answers as if
  it were not saved, whatever else its table says.
- A tool is offered to the assistant when at least one host allows it. On
  the other hosts a call is refused before the host is contacted, with a
  message naming the key. Once there is any host table, `list_hosts` also
  says for each host what is allowed on it.
- Two hosts saved under the same nickname share one table.

### Which host a table is about

Without `addresses`, a table is about the host saved under the table's
name: the nickname shown in OptiVNC, where upper and lower case do not
matter. That is easy to write, but it follows the name, not the machine.
If you rename the host, the table no longer applies to it. OptiVNC can
also rename a host itself: when you save another machine under a nickname
that is taken, the first one may become "Tower (2)", and the table called
Tower is from then on about the new machine.

With `addresses`, a table is about the machines at those addresses,
whatever nickname they are saved under; the table's name is then only a
label. Write each address as `host:port` with the VNC port, or as the
host alone for every port. An IPv6 address with a port goes in brackets,
`"[2001:db8::1]:5900"`; without brackets it is always a host alone. A
saved host with several addresses is covered when any one of them is
listed.

**Use `addresses` for every table that hides a host or takes something
away**, so that the protection stays with the machine.

When several tables are about one host, a table that takes a permission
away wins over one that gives it, and the host is hidden if any of them
hides it.

When it starts, the server checks the tables against the saved hosts and
says on standard error:

- which tables are about no saved host, because a misspelled nickname or
  address leaves its host with the general permissions;
- which saved hosts are named like a table followed by a number, such as
  "Tower (2)" next to a table called Tower, because that host may be the
  machine the table was written for.

Whether you get to see these messages depends on your assistant's host
program; running `optivnc mcp` once in a terminal shows them.

## Files

The file tools log in over SFTP as one of the accounts saved for the host
(`account`, by default the first), on the SFTP port of the address in use.
Two things must already be in place, both of which happen when you connect
to that account once in OptiVNC:

- the server's key was accepted, so the password only goes to the server
  you approved; if the key has changed since, the tools refuse until you
  accept the new one in OptiVNC;
- the account's password is stored.

On your computer the tools touch one folder only, `exchange` inside the
settings folder (next to `modules.toml`):

- `download_file` saves into `exchange/<host nickname>/` under the file's
  own name and never replaces a file that is already there.
- `upload_file` sends only a file that is inside `exchange`. A path that
  leads out of it is refused, and a remote file that already exists is not
  replaced.

So with `read_files` the assistant can copy files from your hosts to that
folder, and what `read_text_file` returns goes to the assistant itself.
With `write_files` it can put new files on a host, but only ones you (or
it, if its host program lets it write there) placed in the exchange folder.
Remote paths are always full paths starting with `/`.

## Smaller pictures

An assistant pays for a picture by its number of pixels, so every tool that
returns the screen (`screenshot` and, with `view_screens`, the input and
macro tools) takes three optional settings:

- `changes_only` (true or false): return only the areas that changed since
  the last picture the server sent of that host, each with its position
  and size, or a note that nothing changed. Up to four areas are returned;
  more are joined. The whole screen comes back when there is nothing to
  compare with yet, the resolution changed, or most of the screen changed.
  A changed dialog costs a fraction of a full screen, and "nothing changed"
  costs almost nothing while telling the assistant its action had no
  visible effect.
- `format`: `png` (default, exact) or `jpeg`, which is several times
  smaller to transfer for photographic screens and slightly blurred.
- `scale`: a number from 0.25 to 1 to shrink the picture. Half size is a
  quarter of the pixels, at the cost of small text. Positions for `click`
  always stay in real screen pixels.

The server remembers the last picture per host address only while it runs,
in memory. A full screenshot (without `changes_only`) is always available
and resets the comparison.

## Macros

`run_macros` and `edit_macros` need the macro module as well: a build with
macros and `macros = true` (see [MODULES.md](MODULES.md)). Otherwise the
macro tools are not offered and the server says why on standard error.

The macro tools work on one folder only: the `.json` files directly inside
the `macros` folder of the settings folder (next to `modules.toml`). Save a
macro there from the macro panel, or copy one in. The file name without
`.json` is the macro's name, whatever name is stored inside the file. A
link in that folder to a file outside it does not count as a macro. The
assistant cannot run, read or write a macro anywhere else.

With `run_macros` alone the assistant can run those macros and nothing
more: it cannot read, add or change one. A macro may run for up to ten
minutes.

With `edit_macros` the assistant can read those macros and save its own:

- `save_macro` writes a whole macro: a name, the steps, and optionally
  subroutines and the screen size the positions belong to. To change a
  macro the assistant reads it, and sends it back changed.
- A new macro never lands on an existing one. An existing macro is only
  replaced when the assistant says so explicitly (`replace`), and then the
  old version is gone: keep a copy elsewhere of macros you care about.
- No macro can be deleted or renamed.
- A macro with a screenshot step is refused, because that step writes a
  file on your computer. So is one that is not a valid macro, or that
  calls a subroutine or jumps to a label it does not contain.
- A macro file may be up to 1 MiB.

Two things to keep in mind before turning `edit_macros` on:

- Together with `run_macros` it lets the assistant send any input to a
  host, even with `send_input` off, since it can write a macro and run it.
- A macro the assistant wrote or changed sits in the folder like your own.
  Look at it before you play it yourself.

### From what was done to a macro

With `edit_macros` on, the server remembers the clicks and keys the
assistant sends to each host (the latest 200). `save_recording` writes
them as a macro, so a route that was found once, call by call, is one
`run_macro` call the next time.

- Where the assistant may see the screen, each recorded click is preceded
  by a check that the spot around it (64×40 pixels) still looks as it did.
  If it does not within five seconds, the macro stops there instead of
  clicking something else.
- Text sent with `type_text` is left out and a comment marks its place,
  since it may be a password. `with_typed_text: true` stores it.
- `last` saves only the latest actions. Saving forgets what was saved;
  macros run in between are not part of a recording.

A macro that says which screen size it was recorded at, as recordings do,
is fitted to the screen it is played on: positions and checked areas are
scaled, also by `optivnc play`. The pictures of image checks are compared
after resizing, which may fail between sizes where text is drawn
differently; such a check then needs a new picture at that size.

## What the assistant cannot do

- **See or supply a password.** Connections use the password stored in the
  system keyring for that address. A host without a stored password cannot
  be looked at until you have connected to it once in OptiVNC. A macro is
  an exception to watch: text you typed while recording one is in its file
  as it is, so `read_macro` shows it, also when it is a password.
- **Reach a host you did not save.** The screen tools accept nicknames
  only, and only addresses saved for that host (including those from a
  [hosts file](HOSTS.md)). An address typed by the assistant is refused.
- **Change your settings.** The server reads the settings folder and
  writes only to its `exchange` folder (downloads) and, with
  `edit_macros`, its `macros` folder.

Connections follow the encryption setting you chose in OptiVNC, and are
kept for two minutes after a call (see
[Working on one screen](#working-on-one-screen)). A host that accepts only
one viewer at a time may therefore drop your own session while the
assistant is using it, and until those two minutes are over. The host list is read afresh on
every call, so changes made in OptiVNC show up without a restart.

Keep in mind what `view_screens` shares: a screenshot goes to the assistant
and so to its provider. Leave it off for hosts whose screens show things
that must stay private. A macro run there with `run_macros` does not say why it
stopped, but whether it finished can still tell something about the screen,
for example when it waits for a pixel. `send_input` lets the assistant do on a host
whatever you could do at its screen, and `read_files` lets it read whatever
the saved accounts can read. All of them apply to every saved host unless
you [set them per host](#per-host).

## Extensions

A program built on the OptiVNC library can add tools of its own to this
server: it implements `optivnc::mcp::Extension` and starts the server with
`optivnc::mcp::run(vec![Box::new(its_extension)])` in place of `optivnc mcp`.
`optivnc mcp` itself has no extensions.

A tool of an extension turns its arguments into a list of clicks, typed
text, key presses and waits for one saved host. The server does the rest as
for its own input tools:

- it adds `host` and `address` to the tool's arguments, and the picture
  options where the assistant may look. Those names are the server's:
  a tool with a property called `host`, `address`, `changes_only`, `format`
  or `scale` is left out;
- it offers the tool only with `send_input`, and refuses a call for a host
  where `send_input` is off;
- it sends the inputs on one connection, at most 2000 of them, with a wait
  of at most ten seconds each. After every wait it fetches the host's
  whole screen, which adds the time that takes, so that a click after it
  is checked against the screen size of that moment. It answers with what
  was done and, where `view_screens` is on for that host, the screen
  afterwards;
- it gives one call ten minutes (600 seconds) in all. A call that runs out of time, or
  whose input fails halfway, ends with an error; the inputs before that
  have reached the host and the later ones have not, so a tool should say
  on which screen it starts and be safe to look at again before retrying.

What a tool of an extension sends is not remembered for `save_recording`,
just as a macro that was run is not: a saved recording holds only the
assistant's own clicks, text and keys.

The interface passes an extension only its tool's arguments; the server
keeps passwords, connections and screens out of the call. That is not a
barrier against the extension itself: its code runs inside the server's
process with all that process may do, so build in only extensions you
trust. An extension cannot replace one of the server's own tools: a tool
with such a name is left out.
