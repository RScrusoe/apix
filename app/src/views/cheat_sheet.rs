//! Keyboard shortcut overlay, generated from the command registry.

use rune::{El, col, row, text};

use crate::commands::REGISTRY;
use crate::state::State;

use super::{dismiss, keycaps, overlay};

pub fn view(s: &State, max_height: f32) -> [El; 2] {
    let t = &s.theme;
    let rows: Vec<El> = REGISTRY
        .iter()
        .filter(|command| !(s.prefs.ai_disabled && command.id.is_ai()))
        .map(|command| {
            row()
                .key(format!("cheat-row-{:?}", command.id))
                .w_full()
                .h(30.0)
                .center_y()
                .child(text(command.title).font(t.fonts.ui).color(t.text).grow(1.0))
                .child(keycaps(t, command.id))
        })
        .collect();
    let list = col()
        .key("cheat-list")
        .w_full()
        .max_h((max_height - 44.0).max(120.0))
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .children(rows);
    let panel = col()
        .key("cheat-sheet")
        .role("dialog")
        .label("Keyboard shortcuts")
        .w(460.0)
        .gap(t.spacing.small)
        .padding(t.spacing.large)
        .radius(t.radii.large)
        .fill(t.surface_raised)
        .border(1.0, t.border)
        .modal(true, dismiss)
        .child(text("Keyboard shortcuts").font(t.fonts.title).color(t.text))
        .child(list);
    overlay(t, "cheat", panel, max_height)
}
