//! Keyboard shortcut capture and matching helpers.

use super::*;

pub(super) fn capture_shortcut_key(ctx: &egui::Context) -> Option<Option<String>> {
    let is_modifier_key = |key: egui::Key| {
        matches!(
            key,
            egui::Key::ShiftLeft
                | egui::Key::ShiftRight
                | egui::Key::ControlLeft
                | egui::Key::ControlRight
                | egui::Key::AltLeft
                | egui::Key::AltRight
                | egui::Key::SuperLeft
                | egui::Key::SuperRight
        )
    };
    let mut caught: Option<Option<String>> = None;
    ctx.input_mut(|input| {
        let events = std::mem::take(&mut input.events);
        let mut kept = Vec::with_capacity(events.len());
        for event in events {
            match &event {
                // Swallow typed characters so they do not leak into the app
                // or focus navigation while the shortcut field is listening.
                egui::Event::Text(_) => {}
                egui::Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } if caught.is_none() && !is_modifier_key(*key) => {
                    let plain = !modifiers.ctrl && !modifiers.alt && !modifiers.shift
                        && !modifiers.command;
                    if *key == egui::Key::Escape && plain {
                        caught = Some(None);
                    } else {
                        let mut parts = Vec::new();
                        if modifiers.ctrl || modifiers.command {
                            parts.push("Ctrl");
                        }
                        if modifiers.alt {
                            parts.push("Alt");
                        }
                        if modifiers.shift {
                            parts.push("Shift");
                        }
                        parts.push(key.name());
                        caught = Some(Some(normalize_shortcut(&parts.join("+"))));
                    }
                }
                _ => kept.push(event),
            }
        }
        input.events = kept;
    });
    caught
}

pub(super) fn shortcut_to_egui(accelerator: &str) -> Option<(egui::Modifiers, egui::Key)> {
    let normalized = normalize_shortcut(accelerator);
    if normalized.is_empty() {
        return None;
    }
    let parts: Vec<&str> = normalized.split('+').collect();
    let key = egui::Key::from_name(parts.last()?)?;
    let mut modifiers = egui::Modifiers::NONE;
    for part in &parts[..parts.len().saturating_sub(1)] {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" => modifiers.ctrl = true,
            "alt" => modifiers.alt = true,
            "shift" => modifiers.shift = true,
            _ => {}
        }
    }
    Some((modifiers, key))
}

pub(super) fn shortcut_pressed(ctx: &egui::Context, accelerator: &str) -> bool {
    let Some((modifiers, key)) = shortcut_to_egui(accelerator) else {
        return false;
    };
    ctx.input(|input| {
        input.modifiers.ctrl == modifiers.ctrl
            && input.modifiers.alt == modifiers.alt
            && input.modifiers.shift == modifiers.shift
            && input.key_pressed(key)
    })
}
