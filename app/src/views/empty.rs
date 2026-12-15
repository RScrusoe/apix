//! Nothing sent yet, and the waiting state while the first response is on its way.

use rune::{El, col, row, text};
use rune_kit::Spinner;

use crate::fmt;
use crate::state::State;

pub const HINT: &str = "⌘L focus URL · ⌘↵ send · ⌘K commands";

pub fn view(s: &State) -> El {
    let t = &s.theme;
    col().key("empty").grow(1.0).w_full().center().child(
        col()
            .key("empty-card")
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
            .child(
                text(HINT)
                    .key("empty-hint")
                    .font(t.fonts.ui)
                    .color(t.text_muted),
            ),
    )
}

pub fn sending(s: &State) -> El {
    let t = &s.theme;
    let elapsed = std::time::Duration::from_secs_f64(s.elapsed().unwrap_or(0.0));
    col().key("sending").grow(1.0).w_full().center().child(
        row()
            .gap(t.spacing.medium)
            .center_y()
            .child(Spinner::new().size(18.0).color(t.text_muted).build(&s.kit))
            .child(
                text("Waiting for response")
                    .font(t.fonts.ui)
                    .color(t.text_muted),
            )
            .child(
                text(fmt::duration(elapsed))
                    .key("sending-elapsed")
                    .font(t.fonts.numeric)
                    .color(t.text_faint),
            ),
    )
}
