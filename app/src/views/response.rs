//! Response area: status line, timing, tabs and the active tab's content.

use apix_http::SendError;
use rune::{Align, Cursor, El, Side, Tx, col, el, icon, row, text};
use rune_kit::Spinner;

use crate::commands::{self, CommandId};
use crate::effects;
use crate::fmt;
use crate::state::{Action, Outcome, State, Tab, response_cookie_count, response_header_count};
use crate::theme::{alpha, response as response_theme, timing as timing_theme};
use crate::transport::Reply;

use super::{
    body_viewer, empty, error, hairline, headers, history, icons, keycaps, tab_row, timing,
};

pub fn view(s: &State) -> El {
    let content = if s.is_sending() {
        match &s.previous {
            Some(previous) => sending_with_previous(s, previous),
            None => empty::sending(s),
        }
    } else {
        match (&s.outcome, &s.previous) {
            (Some(Outcome::Done(reply)), _) => success(s, reply),
            (Some(Outcome::Failed(err)), Some(previous)) => error_with_previous(s, err, previous),
            (Some(Outcome::Failed(err)), None) => error::view(s, err),
            (None, _) => empty::view(s),
        }
    };
    col()
        .key("response")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .child(content)
}

/// The in-flight state over a finished reply: a "Sending…" chip with the cancel chords, and
/// the last reply dimmed below it, still scrollable and selectable.
fn sending_with_previous(s: &State, previous: &Reply) -> El {
    let t = &s.theme;
    let elapsed = std::time::Duration::from_secs_f64(s.elapsed().unwrap_or(0.0));
    // The live region holds only the state word: the elapsed time ticks every frame and
    // must stay outside it or it would be announced on every tick.
    let status = row()
        .key("sending-status")
        .role("status")
        .label("Sending request")
        .gap(t.spacing.medium)
        .center_y()
        .child(Spinner::new().size(14.0).color(t.text_muted).build(&s.kit))
        .child(
            text("Sending…")
                .key("sending-label")
                .font(t.fonts.ui_medium)
                .color(t.text_muted),
        );
    let line = row()
        .key("sending-line")
        .w_full()
        .h(response_theme::STATUS_HEIGHT)
        .px(t.spacing.large)
        .gap(t.spacing.medium)
        .center_y()
        .child(status)
        .child(keycaps(t, CommandId::Cancel))
        .child(el().grow(1.0))
        .child(
            text(fmt::duration(elapsed))
                .key("sending-elapsed")
                .font(t.fonts.numeric)
                .color(t.text_faint),
        );
    col()
        .key("sending-with-previous")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .child(line)
        .child(hairline(t))
        .child(
            col()
                .key("stale-response")
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .opacity(response_theme::STALE_OPACITY)
                .child(success(s, previous)),
        )
}

/// A failed re-send: the error card, and the last reply kept behind a disclosure row.
fn error_with_previous(s: &State, err: &SendError, previous: &Reply) -> El {
    let t = &s.theme;
    let open = s.previous_open;
    let toggle = row()
        .key("previous-response-toggle")
        .role("button")
        .label("Show the previous response")
        .h(response_theme::PREVIOUS_ROW_HEIGHT)
        .px(t.spacing.large)
        .gap(t.spacing.x_small)
        .center_y()
        .cursor(Cursor::Pointer)
        .hover(t.hover)
        .focusable(true)
        .focus_ring(
            t.metrics.focus_ring_width,
            t.metrics.focus_ring_gap,
            t.focus_ring,
        )
        .child(
            text(format!(
                "Previous response {}",
                if open { "▾" } else { "▸" }
            ))
            .font(t.fonts.small_medium)
            .color(t.text_muted),
        )
        .on_press_tx(|s, tx| effects::dispatch(s, Action::TogglePreviousResponse, tx));
    let mut content = col()
        .key("error-with-previous")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .child(error::view(s, err))
        .child(hairline(t))
        .child(toggle);
    if open {
        content = content.child(
            col()
                .key("previous-response")
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .child(success(s, previous)),
        );
    }
    content
}

fn success(s: &State, reply: &Reply) -> El {
    let t = &s.theme;
    let response = &reply.response;
    let color = t.status_color(response.status);
    let pill = row()
        .key("status")
        .px(t.spacing.small)
        .h(timing_theme::PILL_HEIGHT)
        .center()
        .radius(t.radii.pill)
        .fill(color.alpha(alpha::TONE_TINT))
        .child(
            text(response.status.to_string())
                .font(t.fonts.pill)
                .color(color),
        );
    let summary = row()
        .key("status-row")
        .role("status")
        .label(format!("Response: {} {}", response.status, response.reason))
        .w_full()
        .h(timing_theme::STATUS_ROW_HEIGHT)
        .px(t.spacing.large)
        .gap(t.spacing.medium)
        .center_y()
        .child(pill)
        .child(
            text(response.reason.clone())
                .key("reason")
                .font(t.fonts.ui_medium)
                .color(t.text)
                .min_w(0.0)
                .truncate(),
        )
        .child(
            text(fmt::duration(response.timing.total))
                .key("total")
                .font(t.fonts.numeric)
                .color(t.text_muted),
        )
        .child(
            text(fmt::size_summary(&response.size))
                .key("size")
                .font(t.fonts.numeric)
                .color(t.text_muted)
                .shrink()
                .truncate(),
        );
    let summary = if response.body_truncated {
        summary.child(truncated_badge(s))
    } else {
        summary
    };
    let summary = summary
        .child(timing::inline_bar(s, &response.timing, reply.secure))
        .child(el().grow(1.0))
        .child(history::strip(s));

    let header = summary;

    let body = match s.tab {
        Tab::Body => body_viewer::view(s, &reply.lines),
        Tab::Headers => headers::view(s),
        Tab::Cookies => headers::cookies(s),
    };
    col()
        .key("success")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .child(header)
        .child(hairline(t))
        .child(tabs(s, &response.headers))
        .child(hairline(t))
        .child(body)
}

fn tabs(s: &State, headers: &[(String, String)]) -> El {
    let t = &s.theme;
    let spec = |key: &str, label: &str, count: usize, which: Tab| tab_row::TabSpec {
        key: key.to_string(),
        label: label.to_string(),
        count,
        active: s.tab == which,
        action: Action::SelectTab(which),
    };
    tab_row::bar(
        t,
        "tabs",
        vec![
            spec("tab-body", "Body", 0, Tab::Body),
            spec(
                "tab-headers",
                "Headers",
                response_header_count(headers),
                Tab::Headers,
            ),
            spec(
                "tab-cookies",
                "Cookies",
                response_cookie_count(headers),
                Tab::Cookies,
            ),
        ],
        Some(
            row()
                .gap(t.spacing.x_small)
                .center_y()
                .child(icon_action(
                    s,
                    "wrap-toggle",
                    "Toggle line wrap",
                    CommandId::ToggleWrap,
                    icon(&icons::WRAP, response_theme::ACTION_ICON).color(if s.wrap {
                        t.accent
                    } else {
                        t.text_muted
                    }),
                ))
                .child(icon_action(
                    s,
                    "copy-body",
                    "Copy response body",
                    CommandId::CopyBody,
                    icon(&icons::COPY, response_theme::ACTION_ICON).color(t.text_muted),
                ))
                .child(icon_action(
                    s,
                    "save-body",
                    "Save response body",
                    CommandId::SaveBody,
                    icon(&icons::SAVE, response_theme::ACTION_ICON).color(t.text_muted),
                )),
        ),
    )
}

/// A warning tag in the status row: the body is shorter than the server sent. Hovering or
/// pressing it opens the explanation.
fn truncated_badge(s: &State) -> El {
    let t = &s.theme;
    row()
        .key("truncated-badge")
        .role("button")
        .label("Truncated")
        .h(response_theme::TRUNCATION_BADGE_HEIGHT)
        .px(t.spacing.x_small)
        .center()
        .radius(t.radii.small)
        .fill(t.warn.alpha(alpha::TONE_TINT))
        .border(
            t.metrics.hairline_border_width,
            t.warn.alpha(alpha::WARN_BORDER),
        )
        .cursor(Cursor::Pointer)
        .focusable(true)
        .focus_ring(
            t.metrics.focus_ring_width,
            t.metrics.focus_ring_gap,
            t.focus_ring,
        )
        .on_hover_change(|s: &mut State, inside: bool, tx: &mut Tx| {
            effects::dispatch(s, Action::TruncatedHover(inside), tx)
        })
        .on_press_tx(|s, tx| effects::dispatch(s, Action::TruncatedToggle, tx))
        .on_key(|s: &mut State, ev: &rune::KeyEvent, tx: &mut Tx| {
            if ev.key == rune::Key::Escape {
                effects::dispatch(s, Action::Dismiss, tx);
                return true;
            }
            if ev.key != rune::Key::Enter {
                return false;
            }
            effects::dispatch(s, Action::TruncatedToggle, tx);
            true
        })
        .child(text("Truncated").font(t.fonts.tag).color(t.warn))
}

/// The explanation under the "Truncated" badge: the cap, and where to raise it.
pub fn truncation_layer(s: &State, layers: &mut Vec<El>) {
    if !(s.truncated_hover || s.truncated_open)
        || !s
            .shown_reply()
            .is_some_and(|reply| reply.response.body_truncated)
    {
        return;
    }
    let t = &s.theme;
    let cap = s.prefs.max_response_mb;
    let card = col()
        .key("truncated-card")
        .w(response_theme::TRUNCATION_CARD_WIDTH)
        .gap(t.spacing.x_small)
        .px(t.spacing.medium)
        .py(t.spacing.small)
        .radius(t.radii.medium)
        .fill(t.surface_raised)
        .border(t.metrics.hairline_border_width, t.border)
        .child(
            text("Response body truncated")
                .font(t.fonts.small_medium)
                .color(t.text),
        )
        .child(
            text(format!(
                "The body was cut at the {cap} MB cap, so what is shown is incomplete."
            ))
            .font(t.fonts.small)
            .color(t.text_muted)
            .wrap(),
        )
        .child(
            text(format!(
                "Raise the cap ({})",
                commands::chord_labels(CommandId::Preferences)
                    .first()
                    .map(String::as_str)
                    .unwrap_or_default()
            ))
            .font(t.fonts.small)
            .color(t.text_faint),
        );
    layers.push(card.anchored(
        "truncated-badge",
        Side::Bottom,
        Align::Start,
        t.spacing.small,
    ));
}

/// One square response action: its chord in the tooltip, its command on press.
fn icon_action(s: &State, key: &str, label: &str, id: CommandId, glyph: El) -> El {
    let t = &s.theme;
    let chord = commands::chord_labels(id)
        .first()
        .cloned()
        .unwrap_or_default();
    row()
        .key(key)
        .role("button")
        .label(label)
        .help(format!("{label} ({chord})"))
        .size(response_theme::ACTION_BUTTON, response_theme::ACTION_BUTTON)
        .center()
        .radius(t.radii.small)
        .hover(t.hover)
        .focusable(true)
        .focus_ring(
            t.metrics.focus_ring_width,
            t.metrics.focus_ring_gap,
            t.focus_ring,
        )
        .child(glyph)
        .on_press_tx(move |s, tx| effects::dispatch(s, Action::Run(id), tx))
}
