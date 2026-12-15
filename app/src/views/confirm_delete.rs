//! "Delete 'name'?" confirmation for sidebar items.

use rune::{El, Tx, col, el, row, text};

use crate::effects;
use crate::state::{Action, State};

use super::{dismiss, overlay};

pub fn view(s: &State, max_height: f32) -> [El; 2] {
    let t = &s.theme;
    let nodes: Vec<_> = s
        .sidebar
        .confirm_delete
        .iter()
        .filter_map(|id| s.sidebar.tree.get(id))
        .collect();
    let name = match nodes.as_slice() {
        [] => "this item".to_string(),
        [one] => one.name.clone(),
        [first, rest @ ..] => format!("{} and {} more", first.name, rest.len()),
    };
    let has_folder = nodes.iter().any(|node| !node.is_request());
    let detail = if has_folder {
        "Everything inside is moved to Trash too. It is kept for 14 days."
    } else {
        "It is kept in Trash for 14 days, then deleted."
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
        .label("Confirm move to Trash")
        .w(380.0)
        .radius(t.radii.large)
        .fill(t.surface_raised)
        .border(1.0, t.border)
        .padding(t.spacing.large)
        .gap(t.spacing.small)
        .modal(true, dismiss)
        .child(
            text(format!("Move \"{name}\" to Trash?"))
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
                    button("confirm-delete-yes", "Move to Trash", t.error, t.on_accent)
                        .default_button()
                        .on_press_tx(|s: &mut State, tx: &mut Tx| {
                            effects::dispatch(s, Action::ConfirmDelete, tx)
                        }),
                ),
        );
    overlay(t, "confirm-delete", panel, max_height)
}
