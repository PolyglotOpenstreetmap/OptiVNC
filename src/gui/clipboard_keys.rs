//! Ctrl+C, X and V (Cmd on a Mac) as clipboard events.
//!
//! eframe can do this itself, but then says nothing at all about a Ctrl+V
//! with nothing on the clipboard, which the remote must get all the same. So
//! OptiVNC turns that off (`NativeOptions::clipboard_shortcuts`) and does it
//! here: the clipboard is only read for a text field.

use egui::{Event, Key, Modifiers, ViewportCommand, ViewportId};

/// Install with `Context::add_plugin`.
#[derive(Default)]
pub struct ClipboardKeys {
    /// The window whose text field asked for the clipboard.
    paste_into: Option<ViewportId>,
    /// What came, until that window is drawn.
    arrived: Vec<Event>,
}

impl egui::Plugin for ClipboardKeys {
    fn debug_name(&self) -> &'static str {
        "OptiVNC clipboard keys"
    }

    fn on_begin_pass(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let window = ctx.viewport_id();
        // What came for an earlier request, before this pass adds its own.
        let mut reply = vec![];
        if let Some(target) = self.paste_into {
            if window == ViewportId::ROOT && target != window {
                let is_paste =
                    |event: &mut Event| matches!(event, Event::Paste(_) | Event::PasteImage(_));
                ctx.input_mut(|i| self.arrived.extend(i.events.extract_if(.., is_paste)));
            } else if window == target && !self.arrived.is_empty() {
                reply = std::mem::take(&mut self.arrived);
                self.paste_into = None;
            }
        }
        let in_text_field = ctx.egui_wants_keyboard_input();
        let read_clipboard = ctx.input_mut(|i| translate(&mut i.events, in_text_field));
        if read_clipboard {
            self.paste_into = Some(window);
            // For a window that was closed or docked before it got it.
            self.arrived.clear();
            // Only the main window answers this, not one drawn inside its
            // frame, so the text is passed on above.
            ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::RequestPaste);
        }
        ctx.input_mut(|i| i.events.append(&mut reply));
    }
}

/// Replace the shortcuts by the events they stand for. A paste outside a text
/// field is for the remote and carries no text. Returns whether a text field
/// needs the clipboard.
fn translate(events: &mut Vec<Event>, in_text_field: bool) -> bool {
    let mut read_clipboard = false;
    events.retain_mut(|event| {
        let Event::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } = *event
        else {
            return true;
        };
        if is(modifiers, key, Key::Cut, Key::X) || on_windows(modifiers.shift, key, Key::Delete) {
            *event = Event::Cut;
        } else if is(modifiers, key, Key::Copy, Key::C)
            || on_windows(modifiers.ctrl, key, Key::Insert)
        {
            *event = Event::Copy;
        } else if is(modifiers, key, Key::Paste, Key::V)
            || on_windows(modifiers.shift, key, Key::Insert)
        {
            if in_text_field {
                read_clipboard = true;
                return false;
            }
            *event = Event::Paste(String::new());
        }
        true
    });
    read_clipboard
}

/// The key made for it, or Ctrl (Cmd) with the letter.
fn is(modifiers: Modifiers, key: Key, own: Key, letter: Key) -> bool {
    key == own || (modifiers.command_only() && key == letter)
}

/// The older shortcuts with Insert and Delete, which only Windows has.
fn on_windows(modifier: bool, key: Key, wanted: Key) -> bool {
    cfg!(target_os = "windows") && modifier && key == wanted
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(key: Key, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    fn command() -> Modifiers {
        Modifiers::COMMAND
            | if cfg!(target_os = "macos") {
                Modifiers::MAC_CMD
            } else {
                Modifiers::CTRL
            }
    }

    /// Runs one pass of `window`; returns its events and whether the
    /// clipboard was asked for.
    fn pass(
        ctx: &egui::Context,
        window: ViewportId,
        focus: Option<egui::Id>,
        events: Vec<Event>,
    ) -> (Vec<Event>, bool) {
        let mut input = egui::RawInput {
            viewport_id: window,
            events,
            ..Default::default()
        };
        input.viewports.entry(window).or_default().parent = Some(ViewportId::ROOT);
        let mut seen = vec![];
        let mut out = ctx.run_ui(input, |ui| {
            seen = ui.input(|i| i.events.clone());
            if let Some(id) = focus {
                ui.interact(ui.max_rect(), id, egui::Sense::click());
                ui.memory_mut(|m| m.request_focus(id));
            }
        });
        out.textures_delta.clear();
        let asked = out
            .viewport_output
            .values()
            .any(|v| v.commands.contains(&ViewportCommand::RequestPaste));
        (seen, asked)
    }

    #[test]
    fn a_paste_for_the_remote_does_not_need_the_clipboard() {
        let ctx = egui::Context::default();
        ctx.add_plugin(ClipboardKeys::default());
        let command = command();
        let keys = [Key::C, Key::X, Key::V].map(|key| press(key, command));
        let (seen, asked) = pass(&ctx, ViewportId::ROOT, None, keys.to_vec());
        assert_eq!(seen, [Event::Copy, Event::Cut, Event::Paste(String::new())]);
        assert!(!asked);
        // Other combinations are left alone.
        for modifiers in [Modifiers::NONE, command | Modifiers::SHIFT] {
            let (seen, _) = pass(&ctx, ViewportId::ROOT, None, vec![press(Key::B, modifiers)]);
            assert!(
                matches!(seen[..], [Event::Key { key: Key::B, .. }]),
                "{seen:?}"
            );
            let (seen, _) = pass(&ctx, ViewportId::ROOT, None, vec![press(Key::V, modifiers)]);
            assert!(
                matches!(seen[..], [Event::Key { key: Key::V, .. }]),
                "{seen:?}"
            );
        }
    }

    #[test]
    fn a_text_field_gets_the_clipboard_in_whichever_window_it_is() {
        let command = command();
        let field = Some(egui::Id::new("field"));
        for window in [ViewportId::ROOT, ViewportId::from_hash_of("session")] {
            let ctx = egui::Context::default();
            ctx.add_plugin(ClipboardKeys::default());
            pass(&ctx, window, field, vec![]);
            let (seen, asked) = pass(&ctx, window, field, vec![press(Key::V, command)]);
            assert_eq!((seen, asked), (vec![], true));
            // The main window is handed the text.
            let text = vec![Event::Paste("text".into())];
            let (main, _) = pass(&ctx, ViewportId::ROOT, None, text.clone());
            if window == ViewportId::ROOT {
                assert_eq!(main, text);
            } else {
                assert_eq!(main, []);
                assert_eq!(pass(&ctx, window, field, vec![]).0, text);
            }
        }
    }

    /// A paste in a separate window with nothing on the clipboard gets no
    /// answer: the next one, for the remote in the main window, is not it.
    #[test]
    fn an_empty_paste_elsewhere_does_not_take_the_next_one() {
        let ctx = egui::Context::default();
        ctx.add_plugin(ClipboardKeys::default());
        let window = ViewportId::from_hash_of("session");
        let field = Some(egui::Id::new("field"));
        pass(&ctx, window, field, vec![]);
        assert!(pass(&ctx, window, field, vec![press(Key::V, command())]).1);
        pass(&ctx, ViewportId::ROOT, None, vec![]);
        let (main, _) = pass(&ctx, ViewportId::ROOT, None, vec![press(Key::V, command())]);
        assert_eq!(main, [Event::Paste(String::new())]);
    }

    #[test]
    fn text_for_a_window_that_is_gone_is_not_pasted_later() {
        let ctx = egui::Context::default();
        ctx.add_plugin(ClipboardKeys::default());
        let field = Some(egui::Id::new("field"));
        let text = |text: &str| vec![Event::Paste(text.into())];
        let [gone, window] = ["gone", "session"].map(ViewportId::from_hash_of);
        pass(&ctx, gone, field, vec![]);
        pass(&ctx, gone, field, vec![press(Key::V, command())]);
        pass(&ctx, ViewportId::ROOT, None, text("old"));
        pass(&ctx, window, field, vec![]);
        pass(&ctx, window, field, vec![press(Key::V, command())]);
        pass(&ctx, ViewportId::ROOT, None, text("new"));
        assert_eq!(pass(&ctx, window, field, vec![]).0, text("new"));
    }

    /// The second Ctrl+V comes in the same pass as the text of the first.
    #[test]
    fn two_quick_pastes_both_arrive() {
        let ctx = egui::Context::default();
        ctx.add_plugin(ClipboardKeys::default());
        let window = ViewportId::from_hash_of("session");
        let field = Some(egui::Id::new("field"));
        let text = vec![Event::Paste("text".into())];
        pass(&ctx, window, field, vec![]);
        pass(&ctx, window, field, vec![press(Key::V, command())]);
        pass(&ctx, ViewportId::ROOT, None, text.clone());
        let second = pass(&ctx, window, field, vec![press(Key::V, command())]);
        assert_eq!(second, (text.clone(), true));
        pass(&ctx, ViewportId::ROOT, None, text.clone());
        assert_eq!(pass(&ctx, window, field, vec![]).0, text);
    }
}
