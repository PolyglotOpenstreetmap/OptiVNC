# Hosts file

A program that manages a site's machines can tell OptiVNC about them, so
they are in the host list before you ever connect: a name for each machine
and every address it is reached at. OptiVNC only reads this file. It never
writes it, and you normally do not write it by hand either; use **Save
as…** and **＋ Address of "…"** for hosts of your own (see
[SFTP.md](SFTP.md#several-addresses-for-one-host)).

## Location

`hosts.toml` in OptiVNC's settings folder, next to `rules.toml` (see
[RULES.md](RULES.md#location)). It is read at startup, and again when
another copy of OptiVNC hands a link or file to the running one, if the
file changed in the meantime.

## Format

```toml
[[host]]
name = "Tower north"

[[host.address]]            # the first address is the main one
host = "relay.example.com"
vnc_port = 50306
sftp_port = 40306           # optional: else from the rules, else 22

[[host.address]]
host = "10.1.2.3"
vnc_port = 5900
```

Each `[[host]]` needs a `name` and at least one `[[host.address]]` with a
`host` and a `vnc_port`. Unknown keys are errors. The file holds no
passwords; those stay in the system keyring, per address.

## How it is merged

- A host in the file that shares an address with a saved host **is** that
  saved host. It keeps the nickname you gave it and gains the addresses it
  did not have yet.
- A host that shares no address with any saved host is added under its
  name; if the name is taken it gets a number, as in "Tower north (2)".
- An address that already belongs to a different saved host stays there.
- Nothing is removed or renamed. A host or address that disappears from the
  file stays in your list until you delete it, and deleting a host that is
  still in the file brings it back at the next start.

## Errors

A file that cannot be used is skipped as a whole and the problem is shown
in the toolbar, with the host it concerns, for example
`host 3 ("Tower north"): it has no address`.

## When the saved list is damaged

Your own servers are kept in `app.ron` in the same folder. OptiVNC keeps the
last good copy of it as `app.ron.bak` and puts that back when `app.ron` is
damaged, for example by a power cut. The damaged file stays there as
`app.ron.damaged`. A good copy that cannot be read or put back is kept as
`app.ron.good-1` (or a higher number). When only one server in the list cannot be read, the
others stay. The toolbar tells you in both cases.
