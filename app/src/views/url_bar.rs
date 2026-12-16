//! Method pill, URL field and the Send / Cancel button.

use rune::{El, KeyEvent, Tx, icon, row, text, text_input};
use rune_kit::Spinner;

use crate::commands::{self, CommandId};
use crate::effects;
use crate::fmt;
use crate::state::{Action, State};
use crate::theme::{layout, url_bar};

use super::{Clearance, keycaps};

pub fn view(s: &State, clearance: Clearance, compact: bool) -> El {
    let t = &s.theme;
    let bar = row()
        .key("url-bar")
        .w_full()
        .h(layout::TITLEBAR)
        .gap(t.spacing.small)
        .pl(clearance.leading)
        .pr(clearance.trailing)
        .center_y()
        .window_drag()
        .child(sidebar_toggle(s))
        .child(method_pill(s))
        .child(url_field(s))
        .child(send_button(s, compact));
    if s.prefs.ai_disabled {
        bar
    } else {
        bar.child(ai_toggle(s))
    }
}

fn sidebar_toggle(s: &State) -> El {
    let t = &s.theme;
    row()
        .key("sidebar-toggle")
        .role("button")
        .label("Toggle sidebar")
        .help("Toggle sidebar (⌘B)")
        .size(url_bar::ICON_BUTTON, url_bar::ICON_BUTTON)
        .center()
        .radius(t.radii.medium)
        .hover(t.hover)
        .focusable(true)
        .focus_ring(
            t.metrics.focus_ring_width,
            url_bar::FOCUS_RING_OFFSET,
            t.focus_ring,
        )
        .child(
            icon(&rune_kit::shell::SIDEBAR, url_bar::ICON).color(if s.sidebar.pane.is_open() {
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
        .size(url_bar::ICON_BUTTON, url_bar::ICON_BUTTON)
        .center()
        .radius(t.radii.medium)
        .hover(t.hover)
        .focusable(true)
        .focus_ring(
            t.metrics.focus_ring_width,
            url_bar::FOCUS_RING_OFFSET,
            t.focus_ring,
        )
        .child(
            icon(&rune_kit::shell::INSPECTOR, url_bar::ICON).color(if s.ai.open {
                t.text
            } else {
                t.text_muted
            }),
        )
        .on_press_tx(|s, tx| effects::dispatch(s, Action::AiToggle, tx))
}

fn method_pill(s: &State) -> El {
    let t = &s.theme;
    let color = t.method_color(&s.method);
    let label = s.method.as_str();
    // The pill is a fixed slot: a tighter inset fits the longest name (`OPTIONS`) at the one
    // pill font, so the label never changes size as the method changes.
    row()
        .key("method")
        .role("button")
        .label("Request method")
        .help("Choose method (⌘M to cycle)")
        .h(url_bar::CONTROL_HEIGHT)
        .w(url_bar::METHOD_WIDTH)
        .px(t.spacing.small)
        .center()
        .radius(t.radii.medium)
        .fill(color.alpha(0.14))
        .hover(color.alpha(0.22))
        .focusable(true)
        .focus_ring(
            t.metrics.focus_ring_width,
            url_bar::FOCUS_RING_OFFSET,
            t.focus_ring,
        )
        .gap(t.spacing.x_small)
        .child(text(label.to_string()).font(t.fonts.pill).color(color))
        .child(text("⌄").font(t.fonts.small).color(color))
        .on_press_tx(|s, tx| effects::dispatch(s, Action::MethodMenu(true), tx))
}

fn url_field(s: &State) -> El {
    let t = &s.theme;
    row()
        .key("url-field")
        .grow(url_bar::FIELD_GROW)
        // A long URL must clip inside the field instead of widening the whole titlebar row.
        .min_w(url_bar::FIELD_MIN_WIDTH)
        .h(url_bar::CONTROL_HEIGHT)
        .px(t.spacing.medium)
        .center_y()
        .radius(t.radii.medium)
        .fill(t.surface)
        .border(t.metrics.hairline_border_width, t.border)
        .focus_within_ring(
            t.metrics.focus_ring_width,
            url_bar::FOCUS_RING_FLUSH,
            t.focus_ring,
        )
        .child(
            text_input(&s.url, t.fonts.mono_url)
                .color(t.text)
                .caret(t.text, t.selection)
                .key("url")
                .label("Request URL")
                .single_line()
                .grow(url_bar::FIELD_GROW)
                .min_w(url_bar::FIELD_MIN_WIDTH)
                .placeholder("Paste a URL or cURL command", t.text_faint)
                .on_edit(|s: &mut State| &mut s.url)
                .on_submit(|s: &mut State, tx: &mut Tx| {
                    effects::dispatch(s, Action::Run(CommandId::Send), tx)
                })
                .on_input_key(|s: &mut State, ev: &KeyEvent, tx: &mut Tx| {
                    crate::text_nav::handle(&mut s.url, ev) || commands::dispatch(s, ev, tx)
                })
                .on_input_paste(
                    |s: &mut State, content: &rune::ClipboardContent, tx: &mut Tx| {
                        let text = content.text();
                        if !apix_curl::looks_like_curl(text) && !apix_curl::looks_like_httpie(text)
                        {
                            return false;
                        }
                        effects::dispatch(s, Action::PasteCurl(text.to_string()), tx);
                        true
                    },
                ),
        )
}

fn send_button(s: &State, compact: bool) -> El {
    let t = &s.theme;
    let sending = s.is_sending();
    let id = if sending {
        CommandId::Cancel
    } else {
        CommandId::Send
    };
    let enabled = commands::is_enabled(s, id);
    let fg = if enabled { t.on_accent } else { t.text_muted };
    let content = if sending {
        let elapsed = std::time::Duration::from_secs_f64(s.elapsed().unwrap_or_default());
        let label = row()
            .gap(t.spacing.small)
            .center_y()
            .child(
                Spinner::new()
                    .size(url_bar::SPINNER)
                    .color(t.on_accent)
                    .build(&s.kit),
            )
            .child(
                text(fmt::duration(elapsed))
                    .key("elapsed")
                    .font(t.fonts.numeric)
                    .color(t.on_accent),
            )
            .child(text("Cancel").font(t.fonts.ui_medium).color(t.on_accent));
        if compact {
            label
        } else {
            label.child(keycaps(t, CommandId::Cancel))
        }
    } else {
        let label = row()
            .gap(t.spacing.small)
            .center_y()
            .child(text("Send").font(t.fonts.ui_medium).color(fg));
        if compact {
            label
        } else {
            label.child(keycaps(t, CommandId::Send))
        }
    };
    let fill = if sending { t.error } else { t.accent };
    row()
        .key("send")
        .role("button")
        .label(if s.is_sending() {
            "Cancel request"
        } else {
            "Send request"
        })
        .h(url_bar::CONTROL_HEIGHT)
        .min_w(if compact {
            url_bar::COMPACT_SEND_WIDTH
        } else {
            url_bar::SEND_WIDTH
        })
        .px(t.spacing.medium)
        .center()
        .radius(t.radii.medium)
        .fill(if enabled { fill } else { t.surface_raised })
        .hover(fill.alpha(0.85))
        .focusable(true)
        .focus_ring(
            t.metrics.focus_ring_width,
            url_bar::FOCUS_RING_OFFSET,
            t.focus_ring,
        )
        .child(content)
        .on_press_tx(move |s, tx| effects::dispatch(s, Action::Run(id), tx))
}
