//! Nothing sent yet, and the waiting state while the first response is on its way.

use rune::{El, col, row, text};
use rune_kit::Spinner;

use crate::commands::CommandId;
use crate::effects;
use crate::fmt;
use crate::state::{Action, State};
use crate::theme::empty as empty_theme;

/// The three ways out of an empty response pane, in order, with their row keys.
const ACTIONS: [(CommandId, &str, &str); 3] = [
    (
        CommandId::PasteCurl,
        "Paste cURL",
        "empty-action-paste-curl",
    ),
    (
        CommandId::NewRequest,
        "New request",
        "empty-action-new-request",
    ),
    (
        CommandId::ImportPostman,
        "Import collection",
        "empty-action-import",
    ),
];

pub fn view(s: &State) -> El {
    let t = &s.theme;
    col().key("empty").grow(1.0).w_full().center().child(
        col()
            .key("empty-card")
            .w(empty_theme::CARD_WIDTH)
            .gap(t.spacing.small)
            .padding(t.spacing.x_large)
            .center()
            .radius(t.radii.large)
            .fill(t.surface)
            .border(1.0, t.border)
            .child(
                text("Send your first request")
                    .font(t.fonts.title)
                    .color(t.text),
            )
            .children(ACTIONS.map(|(id, label, key)| action_row(s, id, label, key))),
    )
}

/// One action line: what it does on the left, its chord on the right.
fn action_row(s: &State, id: CommandId, label: &str, key: &str) -> El {
    let t = &s.theme;
    row()
        .key(key)
        .role("button")
        .label(label)
        .w_full()
        .h(empty_theme::ACTION_HEIGHT)
        .px(t.spacing.small)
        .gap(t.spacing.small)
        .center_y()
        .radius(t.radii.medium)
        .hover(t.hover)
        .focusable(true)
        .focus_ring(
            t.metrics.focus_ring_width,
            t.metrics.focus_ring_gap,
            t.focus_ring,
        )
        .child(
            text(label.to_string())
                .font(t.fonts.ui_medium)
                .color(t.text)
                .grow(1.0),
        )
        .child(super::keycaps(t, id))
        .on_press_tx(move |s, tx| effects::dispatch(s, Action::Run(id), tx))
}

pub fn sending(s: &State) -> El {
    let t = &s.theme;
    let elapsed = std::time::Duration::from_secs_f64(s.elapsed().unwrap_or(0.0));
    // The live region names only the wait; the ticking elapsed time stays outside it.
    let status = row()
        .key("sending-status")
        .role("status")
        .label("Waiting for response")
        .gap(t.spacing.medium)
        .center_y()
        .child(Spinner::new().size(18.0).color(t.text_muted).build(&s.kit))
        .child(
            text("Waiting for response")
                .font(t.fonts.ui)
                .color(t.text_muted),
        );
    col().key("sending").grow(1.0).w_full().center().child(
        row()
            .key("sending-line")
            .gap(t.spacing.medium)
            .center_y()
            .child(status)
            .child(
                text(fmt::duration(elapsed))
                    .key("sending-elapsed")
                    .font(t.fonts.numeric)
                    .color(t.text_faint),
            ),
    )
}
