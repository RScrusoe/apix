//! Response area: status line, timing, tabs and the active tab's content.

use apix_http::SendError;
use rune::{Cursor, El, col, el, icon, row, text};
use rune_kit::Spinner;

use crate::commands::{self, CommandId};
use crate::effects;
use crate::fmt;
use crate::state::{Action, Outcome, State, Tab, response_cookie_count, response_header_count};
use crate::theme::{response as response_theme, timing as timing_theme};
use crate::transport::Reply;

use super::{
    body_viewer, empty, error, find, hairline, headers, history, keycaps, tab_row, timing,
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
    let status = row()
        .key("sending-status")
        .w_full()
        .h(response_theme::STATUS_HEIGHT)
        .px(t.spacing.large)
        .gap(t.spacing.medium)
        .center_y()
        .child(Spinner::new().size(14.0).color(t.text_muted).build(&s.kit))
        .child(
            text("Sending…")
                .key("sending-label")
                .font(t.fonts.ui_medium)
                .color(t.text_muted),
        )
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
        .child(status)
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
        .fill(color.alpha(0.16))
        .child(
            text(response.status.to_string())
                .font(t.fonts.pill)
                .color(color),
        );
    let summary = row()
        .key("status-row")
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
        )
        .child(timing::inline_bar(s, &response.timing, reply.secure))
        .child(el().grow(1.0))
        .child(history::strip(s));

    let header = summary;

    let body = match s.tab {
        Tab::Body => body_viewer::view(s, &reply.lines),
        Tab::Headers => headers::view(s),
        Tab::Cookies => headers::cookies(s),
    };
    let mut content = col()
        .key("success")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .child(header)
        .child(hairline(t))
        .child(tabs(s, &response.headers))
        .child(hairline(t))
        .child(body);
    if s.find.open {
        content = content.child(find::view(s));
    }
    content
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
                    text("⤶").font(t.fonts.ui_medium).color(if s.wrap {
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
                    icon(s.kit.glyph.copy, response_theme::ACTION_ICON).color(t.text_muted),
                ))
                .child(icon_action(
                    s,
                    "save-body",
                    "Save response body",
                    CommandId::SaveBody,
                    text("⤓").font(t.fonts.ui_medium).color(t.text_muted),
                ))
                .child(icon_action(
                    s,
                    "copy-curl",
                    "Copy request as cURL (redacted)",
                    CommandId::CopyAsCurl,
                    text("⌁").font(t.fonts.ui_medium).color(t.text_muted),
                )),
        ),
    )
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
