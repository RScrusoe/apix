//! Method pill, URL field and the Send / Cancel button.

use rune::{El, KeyEvent, Tx, icon, row, text, text_input};
use rune_kit::Spinner;

use crate::commands::{self, CommandId};
use crate::effects;
use crate::fmt;
use crate::state::{Action, State};
use crate::theme::layout;

use super::{Clearance, keycaps};

pub fn view(s: &State, clearance: Clearance) -> El {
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
        .child(send_button(s));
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
        .size(32.0, 32.0)
        .center()
        .radius(t.radii.medium)
        .hover(t.hover)
        .focusable(true)
        .focus_ring(2.0, 1.0, t.focus_ring)
        .child(
            icon(&rune_kit::shell::SIDEBAR, 18.0).color(if s.sidebar.pane.is_open() {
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
        .size(32.0, 32.0)
        .center()
        .radius(t.radii.medium)
        .hover(t.hover)
        .focusable(true)
        .focus_ring(2.0, 1.0, t.focus_ring)
        .child(icon(&rune_kit::shell::INSPECTOR, 18.0).color(if s.ai.open {
            t.text
        } else {
            t.text_muted
        }))
        .on_press_tx(|s, tx| effects::dispatch(s, Action::AiToggle, tx))
}

fn method_pill(s: &State) -> El {
    let t = &s.theme;
    let color = t.method_color(&s.method);
    row()
        .key("method")
        .role("button")
        .label("Request method")
        .help("Choose method (⌘M to cycle)")
        .h(36.0)
        .min_w(76.0)
        .px(t.spacing.medium)
        .center()
        .radius(t.radii.medium)
        .fill(color.alpha(0.14))
        .hover(color.alpha(0.22))
        .focusable(true)
        .focus_ring(2.0, 1.0, t.focus_ring)
        .gap(t.spacing.x_small)
        .child(
            text(s.method.as_str().to_string())
                .font(t.fonts.pill)
                .color(color),
        )
        .child(text("⌄").font(t.fonts.small).color(color))
        .on_press_tx(|s, tx| effects::dispatch(s, Action::MethodMenu(true), tx))
}

fn url_field(s: &State) -> El {
    let t = &s.theme;
    row()
        .key("url-field")
        .grow(1.0)
        // A long URL must clip inside the field instead of widening the whole titlebar row.
        .min_w(0.0)
        .h(36.0)
        .px(t.spacing.medium)
        .center_y()
        .radius(t.radii.medium)
        .fill(t.surface)
        .border(1.0, t.border)
        .focus_within_ring(2.0, 0.0, t.focus_ring)
        .child(
            text_input(&s.url, t.fonts.mono_url)
                .color(t.text)
                .caret(t.text, t.selection)
                .key("url")
                .label("Request URL")
                .single_line()
                .grow(1.0)
                .min_w(0.0)
                .placeholder("Enter a URL", t.text_faint)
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

fn send_button(s: &State) -> El {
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
        let elapsed = std::time::Duration::from_secs_f64(s.elapsed().unwrap_or(0.0));
        row()
            .gap(t.spacing.small)
            .center_y()
            .child(Spinner::new().size(14.0).color(t.on_accent).build(&s.kit))
            .child(
                text(fmt::duration(elapsed))
                    .key("elapsed")
                    .font(t.fonts.numeric)
                    .color(t.on_accent),
            )
            .child(text("Cancel").font(t.fonts.ui_medium).color(t.on_accent))
    } else {
        row()
            .gap(t.spacing.small)
            .center_y()
            .child(text("Send").font(t.fonts.ui_medium).color(fg))
            .child(keycaps(t, CommandId::Send))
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
        .h(36.0)
        .min_w(132.0)
        .px(t.spacing.medium)
        .center()
        .radius(t.radii.medium)
        .fill(if enabled { fill } else { t.surface_raised })
        .hover(fill.alpha(0.85))
        .focusable(true)
        .focus_ring(2.0, 1.0, t.focus_ring)
        .child(content)
        .on_press_tx(move |s, tx| effects::dispatch(s, Action::Run(id), tx))
}
