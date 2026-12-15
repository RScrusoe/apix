//! A short-lived, non-modal notice. Kept outside the response so errors and import notes are
//! visible in every state, including the empty editor.

use rune::{El, col, el, row, text};

use super::headers::{MAX_CELL_CHARS, capped};
use crate::state::State;
use crate::theme::layout;

/// The notice as shown: a pathological message (an import error quoting a whole file) is
/// capped so it cannot stall shaping; the full message stays in `State::notice`.
fn notice_text(notice: &str) -> String {
    capped(notice, MAX_CELL_CHARS).into_owned()
}

pub fn view(s: &State) -> El {
    let t = &s.theme;
    let Some(notice) = &s.notice else {
        return el();
    };
    let panel = row()
        .key("notice-panel")
        .role("status")
        .max_w(t.metrics.toast_max_width)
        .px(t.spacing.medium)
        .py(t.spacing.small)
        .radius(t.radii.medium)
        .fill(t.surface_raised)
        .border(t.metrics.hairline_border_width, t.border)
        .child(
            text(notice_text(notice))
                .key("notice")
                .font(t.fonts.small)
                .color(t.info)
                .wrap(),
        );
    col()
        .key("notice-layer")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .pt(layout::TITLEBAR + t.spacing.medium)
        .pr(t.spacing.large)
        .justify_end()
        .items_start()
        .a11y_hidden()
        .child(panel)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_notice_is_shown_whole() {
        assert_eq!(notice_text("Imported Foo"), "Imported Foo");
    }

    #[test]
    fn a_pathological_notice_is_capped() {
        let long = "x".repeat(MAX_CELL_CHARS + 3);
        assert_eq!(
            notice_text(&long),
            format!("{}… 3 more", "x".repeat(MAX_CELL_CHARS))
        );
    }
}
