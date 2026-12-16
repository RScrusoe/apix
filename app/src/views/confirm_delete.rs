//! "Empty trash?" confirmation. Deleting a single request does not ask: it moves to Trash
//! at once and offers Undo in the toast. Emptying Trash cannot be undone, so it asks first.

use rune::{El, Tx, col, el, row, text};

use crate::effects;
use crate::state::{Action, State};

use super::{dismiss, overlay};

pub fn view(s: &State, max_height: f32) -> [El; 2] {
    let t = &s.theme;
    let count = s.trash_entries.len();
    let detail = if count == 1 {
        "The item in Trash is deleted for good. This cannot be undone."
    } else {
        "Everything in Trash is deleted for good. This cannot be undone."
    };
    let button = |key: &'static str, label: &'static str, fill, on_fill| {
        row()
            .key(key)
            .role("button")
            .label(label)
            .h(32.0)
            .px(t.spacing.large)
            .center()
            .radius(t.radii.medium)
            .fill(fill)
            .hover(fill)
            .focusable(true)
            .focus_ring(2.0, 1.0, t.focus_ring)
            .child(text(label).font(t.fonts.ui_medium).color(on_fill))
    };
    let panel = col()
        .key("confirm-delete")
        .role("alertdialog")
        .label("Confirm empty trash")
        .w(380.0)
        .radius(t.radii.large)
        .fill(t.surface_raised)
        .border(1.0, t.border)
        .padding(t.spacing.large)
        .gap(t.spacing.small)
        .modal(true, dismiss)
        .child(
            text(match count {
                0 => "Empty trash?".to_string(),
                1 => "Empty trash? One item.".to_string(),
                n => format!("Empty trash? {n} items."),
            })
            .font(t.fonts.title)
            .color(t.text),
        )
        .child(text(detail).font(t.fonts.ui).color(t.text_muted))
        .child(
            row()
                .w_full()
                .pt(t.spacing.medium)
                .gap(t.spacing.small)
                .justify_end()
                .child(el().grow(1.0))
                .child(
                    button("confirm-delete-cancel", "Cancel", t.hover, t.text).on_press_tx(
                        |s: &mut State, tx: &mut Tx| effects::dispatch(s, Action::Dismiss, tx),
                    ),
                )
                .child(
                    button("confirm-delete-yes", "Empty trash", t.error, t.on_accent)
                        .default_button()
                        .on_press_tx(|s: &mut State, tx: &mut Tx| {
                            effects::dispatch(s, Action::TrashEmpty, tx)
                        }),
                ),
        );
    overlay(t, "confirm-delete", panel, max_height)
}
