//! The open-request tab strip: one chip per tab plus a new-tab button.

use rune::{El, row, text};

use crate::effects;
use crate::state::{Action, State};
use crate::tabs::{self, OpenTab};
use crate::theme::request_editor as size;

use super::Clearance;

pub fn view(s: &State, clearance: Clearance) -> El {
    let t = &s.theme;
    let mut strip = row()
        .key("open-tabs")
        .w_full()
        .h(size::TAB_STRIP_HEIGHT)
        .pl(clearance.leading)
        .pr(clearance.trailing)
        .window_drag()
        .gap(t.spacing.x_small)
        .center_y();
    for (index, tab) in s.tabs.iter().enumerate() {
        strip = strip.child(chip(s, index, tab));
    }
    strip.child(add_button(s))
}

fn chip(s: &State, index: usize, tab: &OpenTab) -> El {
    let t = &s.theme;
    let active = index == s.active_tab;
    let title = if active {
        tabs::active_title(s)
    } else {
        tab.title()
    };
    let method = if active { &s.method } else { tab.method() };
    row()
        .key(format!("open-tab-{index}"))
        .role("tab")
        .label(title.clone())
        .h(size::TAB_CHIP_HEIGHT)
        .max_w(size::TAB_CHIP_MAX_WIDTH)
        // Several tabs share the strip: let each one shrink and truncate instead of
        // pushing the new-tab button out of the window.
        .min_w(0.0)
        .shrink()
        .px(t.spacing.small)
        .gap(t.spacing.x_small)
        .center_y()
        .radius(t.radii.small)
        .fill(if active { t.surface_raised } else { t.surface })
        .hover(t.hover)
        .focusable(true)
        .focus_ring(
            t.metrics.focus_ring_width,
            t.metrics.focus_ring_gap,
            t.focus_ring,
        )
        .child(
            text(method.as_str().to_string())
                .font(t.fonts.small)
                .color(t.method_color(method)),
        )
        .child(
            text(title)
                .font(t.fonts.ui_medium)
                .color(if active { t.text } else { t.text_muted })
                .max_w(size::TAB_TITLE_MAX_WIDTH)
                .min_w(0.0)
                .truncate(),
        )
        .child(close_button(s, index))
        .on_press_tx(move |s, tx| effects::dispatch(s, Action::OpenTabSelect(index), tx))
}

fn close_button(s: &State, index: usize) -> El {
    let t = &s.theme;
    row()
        .key(format!("open-tab-close-{index}"))
        .role("button")
        .label("Close tab")
        .size(size::TAB_CLOSE_SIZE, size::TAB_CLOSE_SIZE)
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
        .on_press_tx(move |s, tx| effects::dispatch(s, Action::OpenTabClose(index), tx))
}

fn add_button(s: &State) -> El {
    let t = &s.theme;
    row()
        .key("open-tab-add")
        .role("button")
        .label("New tab")
        .help("New tab (⌘T)")
        .size(size::TAB_ADD_SIZE, size::TAB_ADD_SIZE)
        .center()
        .radius(t.radii.small)
        .hover(t.hover)
        .focusable(true)
        .focus_ring(
            t.metrics.focus_ring_width,
            t.metrics.focus_ring_gap,
            t.focus_ring,
        )
        .child(text("+").font(t.fonts.ui_medium).color(t.text_muted))
        .on_press_tx(|s, tx| effects::dispatch(s, Action::OpenTabNew, tx))
}
