# Multi-host sessions

## Generic core (implemented)
* `src/session_manager.rs` - `SessionManager<T>`: pure logic, no egui. Unique never-reused
  `SessionId`, `open`, `open_or_focus(key, ..)`, `find_by_key`, `get/get_mut`, `iter`,
  `docked_ids/detached_ids`, `focus` (docked: becomes active tab; detached: one-shot raise
  request), `detach`/`dock`, `remove`/`close`. Payload `T` is owned; closing or dropping the
  manager drops every payload, so tunnels/workers stop in their own `Drop`
  (`ssh::PortForward` aborts its tasks on drop).
* `src/gui/session_windows.rs` - `show_detached(ctx, namespace, &mut mgr, size, |ui, id, &mut T|)`:
  `namespace` is a constant unique to each manager, so two managers never share a window. One
  immediate viewport (`Context::show_viewport_immediate`, egui 0.37) per detached session;
  reports `close_requested` (the app re-docks or closes). Backends without multi-viewport
  support embed the window automatically.
* Policy (ports, credentials, device types, labels) stays in the embedding app, which
  supplies `T` and the key/title.

## VNC (implemented)
Each connection has its own VncSession with a bridge, framebuffer, input,
macro recording and playback (with the `macros` feature), overlays, and connection dialogs. OptiVncApp
owns the session manager, the host list shared with SFTP, and shared preferences.

Use + to create a new tab and the window button to detach the active tab.
Select a detached session from the strip to raise it. Close its window or
click the dock button to return it to the tab strip. Closing a tab drops its
connection. The viewer polls all sessions, including inactive tabs.

Embedding apps can call open_session(host, port) to open or focus a session
by endpoint. The current_host, set_host_port, and connect_if_ready methods
operate on the focused session.
