//! Keyboard shortcut overlay, generated from the command registry.

use rune::{El, col, row, text};

use crate::commands::REGISTRY;
use crate::state::State;
use crate::theme::{font, radius, space};

use super::{dismiss, keycaps, overlay};

pub fn view(s: &State) -> [El; 2] {
    let t = &s.theme;
    let rows: Vec<El> = REGISTRY
        .iter()
        .map(|command| {
            row()
                .key(format!("cheat-row-{:?}", command.id))
                .w_full()
                .h(30.0)
                .center_y()
                .child(text(command.title).font(font::UI).color(t.text).grow(1.0))
                .child(keycaps(t, command.id))
        })
        .collect();
    let panel = col()
        .key("cheat-sheet")
        .role("dialog")
        .label("Keyboard shortcuts")
        .w(460.0)
        .gap(space::SM)
        .padding(space::LG)
        .radius(radius::LG)
        .fill(t.surface_raised)
        .border(1.0, t.border)
        .modal(true, dismiss)
        .child(text("Keyboard shortcuts").font(font::TITLE).color(t.text))
        .children(rows);
    overlay(t, "cheat", panel)
}
