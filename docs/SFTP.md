# Standalone SFTP

Select **SFTP** in the standalone OptiVNC window and enter a server, SSH port
and username, or pick a saved host and account (see below). On the first
connection compare the SHA-256 fingerprint with the one from your server
administrator before choosing **Trust and connect**. OptiVNC remembers the
verified fingerprint for that host and port and refuses a later mismatch.
To store the password separately in the operating system keyring, select
**Remember password** before connecting. Connecting with it cleared removes the
password stored for that login earlier.

If the keyring is locked or missing, OptiVNC says so and saves no passwords:
enter the password each time you connect. For encrypted VNC connections it then
also asks you to confirm the server's certificate, as it cannot tell whether it
is the same as before. On the command line, pass the fingerprint from the error
message with `--trust-certificate`.

Use the local and remote path fields or double-click a folder to navigate.
A folder download leaves out what it cannot save and tells you which items: names
with `:` or a backslash, links to folders, broken links, devices and pipes, and
names that differ only in case if your disk does not tell them apart.

Select files and folders with the mouse (Ctrl/Command and Shift extend the
selection). Use **Upload** for local files and **Download** for remote files
and folder trees. Remote deletion asks for confirmation and only removes
folders when they are empty. Transfers show progress by selected item.

Only files can be uploaded, not folders. If you disconnect during an upload,
the file being sent is finished in the background and no other is started.
Until then that tab cannot connect again, and no other upload can write that
file.
Closing OptiVNC or losing the network can still leave part of a file on the
server. A transfer over a link that no longer answers fails after about half a
minute to a minute, with "the server did not answer in time" or "Connection
lost". The remote pane does not show names with `:` or a backslash, but says how
many it leaves out.

Each connection has a tab, a worker, and its own file selection. Tabs can be
detached and docked. VNC and SFTP sessions remain open when switching
workspaces.

## Saved hosts

The VNC and SFTP workspaces share one list of saved hosts. A host has a
nickname, a host name, a VNC port, an optional SFTP port and any number of
SFTP accounts. Each account has a username, a remote folder that opens after
connecting and an optional local folder for the local pane.

- **VNC**: **Saved connections** fills the host and VNC port. **Save as…**
  stores the host under a nickname; overwriting a nickname changes only its
  VNC address and keeps its SFTP accounts. If the host name changes, the
  SFTP port and accounts stay with the old host name, on a new entry for
  the old address (for example "Office (2)").
- **SFTP**: **Saved hosts** fills the server, the SFTP port and the host's
  first account; **Account** switches between its accounts, offers accounts
  from your [rules](RULES.md), and starts a **New account…**. Edit
  **Remote folder** and **Local folder** (or take both from the panes with
  **Use current folders**), then **Save** to store the account on the host.
  Folders are kept exactly as typed, including leading or trailing spaces;
  a blank remote folder means `/`. Save adds the account to the selected host
  only if that host already uses this server and SFTP port (or has no SFTP
  port or accounts yet); otherwise it goes to the saved host using that
  server and port, or to a new host. Saving never changes the SFTP port
  of a host that already has accounts.
  **Remove account** removes the selected username from the host, and is
  available while the form shows that host's server and SFTP port.
- A host without an SFTP port uses the port from the rules, else 22.

Deleting a host (🗑 in VNC, **Delete host** in SFTP) asks for confirmation
and removes it from both workspaces. Only the host the prompt showed is
deleted: if it was removed, or replaced by another host under the same
nickname, before you confirm, nothing is deleted and a message says so. Saved passwords stay in the system
keyring and trusted host keys are kept, so connecting to the same address
again still works without retyping them.

Passwords are stored as before: VNC passwords under the keyring service
`optivnc` (`host:port`), SFTP passwords under `optivnc_sftp`
(`user@host:port`). The list is stored in the `hosts` setting. On the
first start of this version, the separate lists of earlier versions are
merged into it: every saved VNC connection becomes a host, and every SFTP
profile becomes an account of the first host with the same name (case
ignored) that already reaches that SFTP port, through its own port, your
rules or the default 22. Failing that, it goes to the only host with that
name if it has no SFTP port or accounts yet. Otherwise it becomes a host of
its own with VNC port 5900 (or the port your rules derive). In each case
the profile's SFTP port is stored on the host, so later changes to the
rules do not move migrated accounts. Nothing is dropped, and the merge
happens only once.

Each host has a stable internal id. It stays the same when the host is
renamed, and when a host name change splits the host it stays with the
entry that keeps the SFTP accounts. Open SFTP tabs and delete prompts refer
to hosts by this id. Hosts stored without an id get one when loaded.

The old `saved_connections` setting is still written after every change,
for applications that embed OptiVNC. It lists only hosts with a saved VNC
connection: hosts migrated from `saved_connections` and hosts saved from
the VNC workspace. Hosts created from SFTP (migrated SFTP profiles with no
matching VNC host, or **Save** in SFTP for a new server) appear in the
shared host list but are not exported, because their VNC port is only a
guess; saving a VNC connection under such a host's nickname makes it a
VNC host. Hosts stored by a build without this distinction count as VNC
hosts, as that build exported all of them.

### Several addresses for one host

A machine is often reached in more than one way: directly on the local
network, through a relay, over a VPN, or by a local name. A saved host can
hold those as other addresses beside its main one. Whichever address you
connect to, it is the same entry, with the same nickname and SFTP accounts,
and no second host appears in the list.

- **Add**: pick the host in **Saved connections**, type the other address
  in the form and click **＋ Address of "…"**. An address that already
  belongs to another saved host is refused: one address names one machine.
- **Use**: the other addresses are listed under the host's name in
  **Saved connections**; picking one fills the form with it.
- **Make main** turns the address in the form into the one used when the
  host is picked by name; **Forget** removes it from the host.
- Each address has its own ports: the SFTP port follows the
  [rules](RULES.md) for that address, else 22. Switching between VNC and
  SFTP stays on the address you are connected to.

Passwords are stored per address, as before, so the first connection to a
newly added address asks for the password. The SFTP host list fills in a
host's main address.

## Switching between VNC and SFTP

A connected VNC session offers **Open SFTP to this host**, and selecting
**SFTP** in the top bar does the same while the VNC session is connected.
OptiVNC looks up the saved host for that VNC address and uses its SFTP port
and first account; without a saved host or account it uses the
[rules](RULES.md), then port 22. An SFTP tab already connected to (or set up
for) that address and account is reused; otherwise the empty tab or a new
tab is filled in. If the keyring has a password for the account, the tab
connects at once; otherwise the password field is focused. The host key is
verified as for any connection, including the first-use prompt.

A connected SFTP tab offers **Open VNC to this host**, and selecting **VNC**
in the top bar does the same. OptiVNC uses the VNC port of the saved host
the tab was opened with (from **Saved hosts**, **Save** or the VNC switch)
while that host still uses this server and SFTP port, else the first saved
host that does. If that host was created from SFTP, or there is none, it
uses the rules' reverse mapping, else 5900. A VNC session
already connected to, or connecting to, that address is only brought to the
front. Otherwise an idle VNC tab showing that address is focused, the
current form is filled in if it is idle, or a new VNC tab opens when the
current one is busy. It connects only if the keyring has a password for that
address, or has it marked as needing no password while no password is
typed. Otherwise the password field is focused and a typed password is left
for you to send.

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

## Starting OptiVNC on a host

OptiVNC can be started directly on a host, by other programs or from a
link:

    optivnc sftp://technician@relay.example.com:41234/home/technician
    optivnc vnc://relay.example.com:51234
    optivnc office.vnc

- `sftp://[user@]host[:port][/folder]` opens the SFTP workspace. Without a
  port, the SFTP port of the saved host with that name is used, else 22.
  The user's folders come from the saved host, else from the
  [rules](RULES.md); a folder in the link replaces the remote folder. Without
  a user, the host's first account is filled in. OptiVNC connects at once
  when a password is saved for the account and asks for it otherwise.
- `vnc://host[:port]` opens the VNC workspace and connects, with the saved
  password for that host and port when there is one.
- A `.vnc` file opens the VNC workspace on the host it names.

A link or file that cannot be used is reported in the top bar, and OptiVNC
then does not connect to the last host by itself.

Links never carry a password; one written as `user:password@` is ignored.

On Windows, **Register links** in the top bar (or `optivnc --register`)
makes this copy of OptiVNC open `.vnc` files and `vnc://` and `sftp://`
links for your account, so they can be clicked in a browser, a document or
the Run box. Each start opens its own window.

### One process for all windows

OptiVNC runs once. When it is started again, with or without a target,
the copy already running takes over and the new one ends at once:

- a target that is already open is brought forward;
- otherwise it is opened in the main window when the form or tab there is
  idle, and in a window of its own when that one is in use, so a session
  you are working in is never replaced;
- without a target the main window is brought forward.

All windows therefore share one host list and one set of settings. The
first copy holds a lock file (`instance.lock`) in the settings folder and
listens on a loopback port; later copies read the port and a random token
from `instance.addr` there, a file only the user can read. Only the target
is passed on, never a password: one written into a link is left out.

`optivnc --new-instance …` starts a separate copy anyway. Separate copies
each keep their own view of the host list, and the one that saves last
wins.
