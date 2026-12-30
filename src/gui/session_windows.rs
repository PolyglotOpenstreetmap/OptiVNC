//! Thin egui layer: one OS window (immediate viewport) per *detached*
//! session of a [`SessionManager`]. All bookkeeping stays in the manager;
//! this only draws and reports what the user asked for.

use egui::{Context, Ui, ViewportBuilder, ViewportClass, ViewportCommand, ViewportId};

use crate::session_manager::{Placement, SessionId, SessionManager};

/// What the user did to detached windows this frame.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct DetachedOutcome {
    /// Windows whose close button was pressed: the caller re-docks them
    /// (nothing is lost) or closes the session, as it sees fit.
    pub close_requested: Vec<SessionId>,
    /// The session in whose window the user clicked or typed, if any.
    pub focused: Option<SessionId>,
}

/// Stable viewport id for a session. `namespace` identifies the caller's
/// manager: session numbers are per manager, so two managers in one egui
/// context (e.g. an embedder's own sessions plus the embedded VNC ones) would
/// otherwise map the same number to the same viewport. Use a distinct,
/// constant namespace per manager.
pub fn viewport_id(namespace: &str, id: SessionId) -> ViewportId {
    ViewportId::from_hash_of(("optivnc_session", namespace, id.0))
}

/// Whether the user clicked, typed or switched to the current window on this
/// frame. Having the focus is not enough: a session can be made the focused
/// one just before its window comes to the front.
pub fn in_use(ctx: &Context) -> bool {
    ctx.input(|i| {
        i.events.iter().any(|event| {
            matches!(
                event,
                egui::Event::PointerButton { pressed: true, .. }
                    | egui::Event::Key { pressed: true, .. }
                    | egui::Event::WindowFocused(true)
            )
        })
    })
}

/// Show every detached session in its own window, calling `ui_fn` to fill
/// each one. With a backend that has no multi-viewport support egui embeds
/// the window inside the main one automatically.
pub fn show_detached<T>(
    ctx: &Context,
    namespace: &str,
    manager: &mut SessionManager<T>,
    inner_size: [f32; 2],
    mut ui_fn: impl FnMut(&mut Ui, SessionId, &mut T),
) -> DetachedOutcome {
    let mut out = DetachedOutcome::default();
    for id in manager.detached_ids() {
        let raise = manager.take_raise_request(id);
        let Some(s) = manager.get_mut(id) else { continue };
        if s.placement != Placement::Detached {
            continue;
        }
        let builder = ViewportBuilder::default()
            .with_title(if s.window_title.is_empty() {
                s.title.clone()
            } else {
                s.window_title.clone()
            })
            .with_inner_size(inner_size)
            .with_min_inner_size([480.0, 320.0]);
        let vp = viewport_id(namespace, id);
        let mut closed = false;
        ctx.show_viewport_immediate(vp, builder, |ui, class| {
            if raise {
                ui.ctx().send_viewport_cmd_to(vp, ViewportCommand::Focus);
            }
            ui_fn(ui, id, &mut s.state);
            if ui.ctx().input(|i| i.viewport().close_requested()) {
                closed = true;
            }
            // Embedded windows all have the same input: it says nothing there.
            if class != ViewportClass::EmbeddedWindow && in_use(ui.ctx()) {
                out.focused = Some(id);
            }
        });
        if closed {
            out.close_requested.push(id);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewport_ids_are_namespaced_and_stable() {
        let a = SessionId(1);
        assert_eq!(viewport_id("sftp", a), viewport_id("sftp", a));
        assert_ne!(viewport_id("sftp", a), viewport_id("vnc", a));
        assert_ne!(viewport_id("sftp", a), viewport_id("sftp", SessionId(2)));
    }
}
