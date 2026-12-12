//! Method pill, URL field and the Send / Cancel button.

use rune::{El, KeyEvent, Tx, icon, row, text, text_input};
use rune_kit::Spinner;

use crate::commands::{self, CommandId};
use crate::effects;
use crate::fmt;
use crate::state::{Action, State};
use crate::theme::{font, radius, space};

use super::{Clearance, keycaps};

pub fn view(s: &State, clearance: Clearance) -> El {
    row()
        .key("url-bar")
        .w_full()
        .h(space::TITLEBAR)
        .gap(space::SM)
        .pl(clearance.leading)
        .pr(clearance.trailing)
        .center_y()
        .window_drag()
        .child(sidebar_toggle(s))
        .child(method_pill(s))
        .child(url_field(s))
        .child(send_button(s))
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
        .radius(radius::MD)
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

fn method_pill(s: &State) -> El {
    let t = &s.theme;
    let color = t.method_color(&s.method);
    row()
        .key("method")
        .role("button")
        .label("Request method")
        .help("Cycle method (⌘M)")
        .h(36.0)
        .min_w(76.0)
        .px(space::MD)
        .center()
        .radius(radius::MD)
        .fill(color.alpha(0.14))
        .hover(color.alpha(0.22))
        .focusable(true)
        .focus_ring(2.0, 1.0, t.focus_ring)
        .child(
            text(s.method.as_str().to_string())
                .font(font::PILL)
                .color(color),
        )
        .on_press(|s: &mut State| {
            s.method = crate::state::cycle_method(&s.method, 1);
        })
}

fn url_field(s: &State) -> El {
    let t = &s.theme;
    row()
        .key("url-field")
        .grow(1.0)
        .h(36.0)
        .px(space::MD)
        .center_y()
        .radius(radius::MD)
        .fill(t.surface)
        .border(1.0, t.border)
        .focus_within_ring(2.0, 0.0, t.focus_ring)
        .child(
            text_input(&s.url, font::MONO_URL)
                .key("url")
                .single_line()
                .grow(1.0)
                .placeholder("Enter a URL", t.text_faint)
                .on_edit(|s: &mut State| &mut s.url)
                .on_submit(|s: &mut State, tx: &mut Tx| {
                    effects::dispatch(s, Action::Run(CommandId::Send), tx)
                })
                .on_input_key(|s: &mut State, ev: &KeyEvent, tx: &mut Tx| {
                    commands::dispatch(s, ev, tx)
                }),
        )
}

fn send_button(s: &State) -> El {
    let t = &s.theme;
    let (id, content) = if s.is_sending() {
        let elapsed = std::time::Duration::from_secs_f64(s.elapsed().unwrap_or(0.0));
        let content = row()
            .gap(space::SM)
            .center_y()
            .child(Spinner::new().size(14.0).color(t.on_accent).build(&s.kit))
            .child(
                text(fmt::duration(elapsed))
                    .key("elapsed")
                    .font(font::NUMERIC)
                    .color(t.on_accent),
            )
            .child(text("Cancel").font(font::UI_MEDIUM).color(t.on_accent));
        (CommandId::Cancel, content)
    } else {
        let content = row()
            .gap(space::SM)
            .center_y()
            .child(text("Send").font(font::UI_MEDIUM).color(t.on_accent))
            .child(keycaps(t, CommandId::Send));
        (CommandId::Send, content)
    };
    let enabled = commands::is_enabled(s, id);
    let fill = if s.is_sending() { t.error } else { t.accent };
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
        .px(space::MD)
        .center()
        .radius(radius::MD)
        .fill(if enabled { fill } else { fill.alpha(0.4) })
        .hover(fill.alpha(0.85))
        .focusable(true)
        .focus_ring(2.0, 1.0, t.focus_ring)
        .child(content)
        .on_press_tx(move |s, tx| effects::dispatch(s, Action::Run(id), tx))
}
