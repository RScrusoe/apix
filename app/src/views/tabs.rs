//! The open-request tab strip: panel toggles at each end, one chip per tab, and a new-tab
//! button.

use rune::{El, el, icon, row, text};
use rune_kit::shell;

use crate::commands::CommandId;
use crate::effects;
use crate::state::{Action, State};
use crate::tabs::{self, OpenTab, TabIdentity};
use crate::theme::alpha;
use crate::theme::request_editor as size;
use crate::theme::tabs as tab_style;
use crate::theme::url_bar as toggle_size;

use super::Clearance;

pub fn view(s: &State, clearance: Clearance) -> El {
    let t = &s.theme;
    let titles = tab_titles(s);
    let mut strip = row()
        .key("open-tabs")
        .focus_group()
        .w_full()
        .h(size::TAB_STRIP_HEIGHT)
        .pl(clearance.leading)
        .pr(clearance.trailing)
        .window_drag()
        .gap(t.spacing.x_small)
        .center_y()
        .child(sidebar_toggle(s));
    let mut chips = row()
        .role("tablist")
        .gap(t.spacing.x_small)
        .center_y()
        .min_w(0.0)
        .shrink();
    for (index, tab) in s.tabs.iter().enumerate() {
        chips = chips.child(chip(s, index, tab, &titles[index]));
    }
    strip = strip
        .child(chips)
        .child(add_button(s))
        .child(el().grow(1.0));
    if s.prefs.ai_disabled {
        strip
    } else {
        strip.child(ai_toggle(s))
    }
}

fn sidebar_toggle(s: &State) -> El {
    let t = &s.theme;
    row()
        .key("sidebar-toggle")
        .role("button")
        .label("Toggle sidebar")
        .help("Toggle sidebar (⌘B)")
        .size(toggle_size::ICON_BUTTON, toggle_size::ICON_BUTTON)
        .center()
        .radius(t.radii.medium)
        .hover(t.hover)
        .focusable(true)
        .focus_ring(
            t.metrics.focus_ring_width,
            toggle_size::FOCUS_RING_OFFSET,
            t.focus_ring,
        )
        .child(
            icon(&shell::SIDEBAR, toggle_size::ICON).color(if s.sidebar.pane.is_open() {
                t.text
            } else {
                t.text_muted
            }),
        )
        .on_press_tx(|s, tx| effects::dispatch(s, Action::Run(CommandId::ToggleSidebar), tx))
}

/// The mirror of the sidebar toggle: opens the AI panel on the trailing side.
fn ai_toggle(s: &State) -> El {
    let t = &s.theme;
    row()
        .key("ai-toggle")
        .role("button")
        .label("AI panel")
        .help("Toggle AI panel (⌘J)")
        .size(toggle_size::ICON_BUTTON, toggle_size::ICON_BUTTON)
        .center()
        .radius(t.radii.medium)
        .hover(t.hover)
        .focusable(true)
        .focus_ring(
            t.metrics.focus_ring_width,
            toggle_size::FOCUS_RING_OFFSET,
            t.focus_ring,
        )
        .child(
            icon(&shell::INSPECTOR, toggle_size::ICON).color(if s.ai.open {
                t.text
            } else {
                t.text_muted
            }),
        )
        .on_press_tx(|s, tx| effects::dispatch(s, Action::AiToggle, tx))
}

/// Every tab's title, in strip order, with duplicates told apart by host.
fn tab_titles(s: &State) -> Vec<String> {
    let identities: Vec<TabIdentity<'_>> = s
        .tabs
        .iter()
        .enumerate()
        .map(|(index, tab)| {
            if index == s.active_tab {
                tabs::active_identity(s)
            } else {
                tab.identity()
            }
        })
        .collect();
    tabs::titles(&identities)
}

fn chip(s: &State, index: usize, tab: &OpenTab, title: &str) -> El {
    let t = &s.theme;
    let active = index == s.active_tab;
    let method = if active { &s.method } else { tab.method() };
    let identity = if active {
        tabs::active_identity(s)
    } else {
        tab.identity()
    };
    let method_color = t.method_color(method);
    let dirty = active && tabs::active_unsaved(s);
    let mut chip = row()
        .key(format!("open-tab-{index}"))
        .role("tab")
        .label(identity.label(title))
        .help(identity.url.to_string())
        .focus_selected(active)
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
        .fill(if active {
            t.surface_raised
        } else {
            t.bg.alpha(alpha::TRANSPARENT)
        })
        .hover(t.hover)
        // Descendants (the close glyph) reveal themselves while the chip is hovered.
        .hover_group()
        .focusable(true)
        .focus_ring(
            t.metrics.focus_ring_width,
            t.metrics.focus_ring_gap,
            t.focus_ring,
        )
        .child(
            text(method.as_str().to_string())
                .font(t.fonts.small)
                .color(if active {
                    method_color
                } else {
                    method_color.alpha(tab_style::INACTIVE_METHOD_ALPHA)
                }),
        )
        .child(
            text(title.to_string())
                .font(t.fonts.ui_medium)
                .color(if active { t.text } else { t.text_muted })
                .max_w(size::TAB_TITLE_MAX_WIDTH)
                .min_w(0.0)
                .truncate(),
        );
    chip = chip
        .child(close_button(s, index, active))
        .on_press_tx(move |s, tx| effects::dispatch(s, Action::OpenTabSelect(index), tx));
    // A reserved slot after the close button: toggling it never moves the close target.
    chip = chip.child(
        el().key(format!("open-tab-dirty-{index}"))
            .size(size::TAB_DIRTY_DOT, size::TAB_DIRTY_DOT)
            .radius(size::TAB_DIRTY_DOT / 2.0)
            .fill(if dirty {
                t.warn
            } else {
                t.bg.alpha(alpha::TRANSPARENT)
            })
            .a11y_hidden(),
    );
    if active {
        chip = chip
            .border(t.metrics.hairline_border_width, t.border)
            .shadow(
                tab_style::ACTIVE_SHADOW_Y,
                tab_style::ACTIVE_SHADOW_BLUR,
                t.scrim.alpha(tab_style::ACTIVE_SHADOW_ALPHA),
            );
    }
    chip
}

fn close_button(s: &State, index: usize, active: bool) -> El {
    let t = &s.theme;
    let button = row()
        .key(format!("open-tab-close-{index}"))
        .role("button")
        .label("Close tab")
        .size(size::TAB_CLOSE_SIZE, size::TAB_CLOSE_SIZE)
        .center()
        .radius(t.radii.small)
        .hover(t.hover)
        // A hidden control must not take keyboard focus; activating the tab reveals it.
        .focusable(active)
        .focus_ring(
            t.metrics.focus_ring_width,
            t.metrics.focus_ring_gap,
            t.focus_ring,
        )
        .child(text("×").font(t.fonts.small).color(t.text_muted))
        .on_press_tx(move |s, tx| effects::dispatch(s, Action::OpenTabClose(index), tx));
    if active {
        button
    } else {
        // Paint-only: the slot keeps its width, so chips do not jump when hovered.
        button.group_opacity(0.0, 1.0)
    }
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
