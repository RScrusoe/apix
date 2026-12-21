//! The one tab row the request editor and the response share: a label, an optional muted
//! count, and a 2 px accent underline on the active tab.

use rune::{El, col, el, row, text};

use crate::effects;
use crate::state::Action;
use crate::theme::{Theme, alpha, tabs};

/// One tab in a row: what it says, what it counts and where pressing it goes.
pub struct TabSpec {
    pub key: String,
    pub label: String,
    /// Drawn only when there is something to count.
    pub count: usize,
    pub active: bool,
    pub action: Action,
}

/// A tab row of `specs`, with `trailing` (the environment chip, the wrap toggle) at its end.
pub fn bar(t: &Theme, key: &str, specs: Vec<TabSpec>, trailing: Option<El>) -> El {
    let tabs = row()
        .role("tablist")
        .gap(t.spacing.x_small)
        .center_y()
        .children(specs.into_iter().map(|spec| tab(t, spec)));
    let mut bar = row()
        .key(key)
        .focus_group()
        .w_full()
        .h(tabs::HEIGHT)
        .gap(t.spacing.x_small)
        .px(t.spacing.medium)
        .center_y()
        .child(tabs);
    if let Some(trailing) = trailing {
        bar = bar.child(el().grow(1.0)).child(trailing);
    }
    bar
}

fn tab(t: &Theme, spec: TabSpec) -> El {
    let TabSpec {
        key,
        label,
        count,
        active,
        action,
    } = spec;
    let color = if active { t.text } else { t.text_muted };
    let mut caption = row()
        .gap(t.spacing.x_small)
        .center_y()
        .child(text(label.clone()).font(t.fonts.ui_medium).color(color));
    if count > 0 {
        caption = caption.child(
            text(count.to_string())
                .font(t.fonts.small)
                .color(t.text_faint),
        );
    }
    col()
        .key(key)
        .role("tab")
        .label(label)
        .focus_selected(active)
        .h(tabs::HEIGHT)
        .px(t.spacing.medium)
        .radius(t.radii.small)
        .hover(t.hover)
        .focusable(true)
        .focus_ring(
            t.metrics.focus_ring_width,
            t.metrics.focus_ring_gap,
            t.focus_ring,
        )
        .child(row().grow(1.0).min_h(0.0).center_y().child(caption))
        .child(el().h(tabs::UNDERLINE).w_full().fill(if active {
            t.accent
        } else {
            t.bg.alpha(alpha::TRANSPARENT)
        }))
        .on_press_tx(move |s, tx| effects::dispatch(s, action.clone(), tx))
}
