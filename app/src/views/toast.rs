//! A short-lived, non-modal notice with a tone and an optional action. Kept outside the
//! response so errors, import notes and Undo are visible in every state.

use rune::{Color, El, LiveRegion, Tx, col, el, row, text};

use super::headers::{MAX_CELL_CHARS, capped};
use crate::effects;
use crate::state::{Action, State, ToastTone};
use crate::theme::alpha;

/// The notice as shown: a pathological message (an import error quoting a whole file) is
/// capped so it cannot stall shaping; the full message stays in `State::notice`.
fn notice_text(notice: &str) -> String {
    capped(notice, MAX_CELL_CHARS).into_owned()
}

pub fn tone_color(tone: ToastTone, s: &State) -> Color {
    let t = &s.theme;
    match tone {
        ToastTone::Info => t.info,
        ToastTone::Success => t.success,
        ToastTone::Warning => t.warn,
        ToastTone::Danger => t.error,
    }
}

/// `right_inset` keeps the notice clear of the AI panel when it is open: the layer is pinned
/// to the window's bottom-right, and the panel owns that corner.
pub fn view(s: &State, right_inset: f32) -> El {
    let t = &s.theme;
    let Some(toast) = &s.notice else {
        return el();
    };
    let tone = tone_color(toast.tone, s);
    let mut panel = row()
        .key("notice-panel")
        .role("status")
        .max_w(t.metrics.toast_max_width)
        .gap(t.spacing.medium)
        .center_y()
        .px(t.spacing.medium)
        .py(t.spacing.small)
        .radius(t.radii.medium)
        .fill(t.surface_raised)
        .border(
            t.metrics.hairline_border_width,
            tone.alpha(alpha::TOAST_BORDER),
        )
        .on_hover_change(|s: &mut State, hovered: bool, tx: &mut Tx| {
            effects::dispatch(s, Action::ToastHover(hovered), tx)
        })
        .child(
            el().w(t.metrics.focus_ring_width)
                .h_full()
                .radius(t.radii.small)
                .fill(tone),
        )
        .child(
            text(notice_text(&toast.text))
                .key("notice")
                .font(t.fonts.small)
                .color(tone)
                .wrap(),
        );
    if let Some(action) = &toast.action {
        let label = action.label.clone();
        panel = panel.child(
            row()
                .key("notice-action")
                .role("button")
                .label(label.clone())
                .px(t.spacing.small)
                .py(t.spacing.x_small)
                .center()
                .radius(t.radii.small)
                .fill(tone.alpha(alpha::TONE_TINT))
                .hover(tone.alpha(alpha::TONE_TINT_HOVER))
                .focusable(true)
                .focus_ring(
                    t.metrics.focus_ring_width,
                    t.metrics.focus_ring_gap,
                    t.focus_ring,
                )
                .child(text(label).font(t.fonts.small_medium).color(tone))
                .on_press_tx(|s: &mut State, tx: &mut Tx| {
                    let action = s
                        .notice
                        .as_ref()
                        .and_then(|toast| toast.action.as_ref())
                        .map(|action| action.action.clone());
                    if let Some(action) = action {
                        effects::dispatch(s, action, tx);
                    }
                }),
        );
        // An action toast has no deadline, so it must always be closable.
        panel = panel.child(
            row()
                .key("notice-close")
                .role("button")
                .label("Dismiss notice")
                .px(t.spacing.x_small)
                .py(t.spacing.x_small)
                .center()
                .radius(t.radii.small)
                .hover(t.hover)
                .focusable(true)
                .focus_ring(
                    t.metrics.focus_ring_width,
                    t.metrics.focus_ring_gap,
                    t.focus_ring,
                )
                .child(text("×").font(t.fonts.small).color(t.text_muted))
                .on_press_tx(|s: &mut State, tx: &mut Tx| {
                    effects::dispatch(s, Action::ToastDismiss, tx)
                }),
        );
    }
    col()
        .key("notice-layer")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .pb(t.spacing.large)
        .pr(t.spacing.large + right_inset)
        .justify_end()
        .items_end()
        .child(panel.live_region(LiveRegion::Polite))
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

    #[test]
    fn each_tone_reads_as_its_own_colour() {
        let s = State::default();
        let tones = [
            ToastTone::Info,
            ToastTone::Success,
            ToastTone::Warning,
            ToastTone::Danger,
        ];
        let colors: Vec<Color> = tones.iter().map(|tone| tone_color(*tone, &s)).collect();
        for (i, a) in colors.iter().enumerate() {
            for b in &colors[i + 1..] {
                assert_ne!(a, b, "{tones:?} share a colour");
            }
        }
    }
}
