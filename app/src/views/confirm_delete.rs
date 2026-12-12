//! "Delete 'name'?" confirmation for sidebar items.

use rune::{El, Tx, col, el, row, text};

use crate::effects;
use crate::state::{Action, State};
use crate::theme::{font, radius, space};

use super::{dismiss, overlay};

pub fn view(s: &State) -> [El; 2] {
    let t = &s.theme;
    let name = s
        .sidebar
        .confirm_delete
        .as_deref()
        .and_then(|id| s.sidebar.tree.get(id))
        .map_or("this item", |node| node.name.as_str());
    let detail = if s
        .sidebar
        .confirm_delete
        .as_deref()
        .and_then(|id| s.sidebar.tree.get(id))
        .is_some_and(|node| !node.is_request())
    {
        "Everything inside it is deleted too."
    } else {
        "This cannot be undone."
    };
    let button = |key: &'static str, label: &'static str, fill, on_fill| {
        row()
            .key(key)
            .role("button")
            .label(label)
            .h(32.0)
            .px(space::LG)
            .center()
            .radius(radius::MD)
            .fill(fill)
            .hover(fill)
            .focusable(true)
            .focus_ring(2.0, 1.0, t.focus_ring)
            .child(text(label).font(font::UI_MEDIUM).color(on_fill))
    };
    let panel = col()
        .key("confirm-delete")
        .role("alertdialog")
        .label("Confirm delete")
        .w(380.0)
        .radius(radius::LG)
        .fill(t.surface_raised)
        .border(1.0, t.border)
        .padding(space::LG)
        .gap(space::SM)
        .modal(true, dismiss)
        .child(
            text(format!("Delete \"{name}\"?"))
                .font(font::TITLE)
                .color(t.text),
        )
        .child(text(detail).font(font::UI).color(t.text_muted))
        .child(
            row()
                .w_full()
                .pt(space::MD)
                .gap(space::SM)
                .justify_end()
                .child(el().grow(1.0))
                .child(
                    button("confirm-delete-cancel", "Cancel", t.hover, t.text).on_press_tx(
                        |s: &mut State, tx: &mut Tx| effects::dispatch(s, Action::Dismiss, tx),
                    ),
                )
                .child(
                    button("confirm-delete-yes", "Delete", t.error, t.on_accent)
                        .default_button()
                        .on_press_tx(|s: &mut State, tx: &mut Tx| {
                            effects::dispatch(s, Action::ConfirmDelete, tx)
                        }),
                ),
        );
    overlay(t, "confirm-delete", panel)
}
