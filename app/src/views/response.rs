//! Response area: status line, timing, tabs and the active tab's content.

use rune::{El, col, el, row, text};

use crate::fmt;
use crate::state::{Action, Outcome, ResponseCookie, State, Tab, parse_response_cookies};

use crate::transport::Reply;

use super::{body_viewer, empty, error, find, hairline, headers, history, timing};

pub fn view(s: &State) -> El {
    let content = match (&s.outcome, s.is_sending()) {
        (_, true) => empty::sending(s),
        (Some(Outcome::Done(reply)), false) => success(s, reply),
        (Some(Outcome::Failed(err)), false) => error::view(s, err),
        (None, false) => empty::view(s),
    };
    col()
        .key("response")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .child(content)
}

fn success(s: &State, reply: &Reply) -> El {
    let t = &s.theme;
    let response = &reply.response;
    let color = t.status_color(response.status);
    let pill = row()
        .key("status")
        .px(t.spacing.small)
        .h(24.0)
        .center()
        .radius(t.radii.pill)
        .fill(color.alpha(0.16))
        .child(
            text(response.status.to_string())
                .font(t.fonts.pill)
                .color(color),
        );
    let summary = row()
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
        .child(el().grow(1.0))
        .child(history::strip(s));

    let header = col()
        .gap(t.spacing.medium)
        .px(t.spacing.large)
        .py(t.spacing.medium)
        .child(summary)
        .child(timing::view(s, &response.timing, reply.secure));

    let body = match s.tab {
        Tab::Body => body_viewer::view(s, &reply.lines),
        Tab::Headers => headers::view(s, &response.headers),
        Tab::Cookies => cookies(s, &response.headers),
    };
    let mut content = col()
        .key("success")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .child(header)
        .child(hairline(t));
    if s.find.open {
        content = content.child(find::view(s)).child(hairline(t));
    }
    content.child(tabs(s)).child(hairline(t)).child(body)
}

fn tab(s: &State, key: &str, label: &str, which: Tab) -> El {
    let t = &s.theme;
    let active = s.tab == which;
    col()
        .key(key.to_string())
        .role("tab")
        .label(label.to_string())
        .px(t.spacing.medium)
        .h(30.0)
        .center()
        .radius(t.radii.small)
        .hover(t.hover)
        .focusable(true)
        .focus_ring(2.0, 0.0, t.focus_ring)
        .child(
            text(label.to_string())
                .font(t.fonts.ui_medium)
                .color(if active { t.text } else { t.text_muted }),
        )
        .on_press_tx(move |s, tx| crate::effects::dispatch(s, Action::SelectTab(which), tx))
}

fn tabs(s: &State) -> El {
    let t = &s.theme;
    let wrap_label = if s.wrap { "Wrap: on" } else { "Wrap: off" };
    let bar = row()
        .key("tabs")
        .w_full()
        .px(t.spacing.medium)
        .py(t.spacing.x_small)
        .gap(t.spacing.x_small)
        .center_y()
        .child(tab(s, "tab-body", "Body", Tab::Body))
        .child(tab(s, "tab-headers", "Headers", Tab::Headers))
        .child(tab(s, "tab-cookies", "Cookies", Tab::Cookies))
        .child(el().grow(1.0));
    bar.child(
        row()
            .key("wrap-toggle")
            .role("button")
            .label("Toggle line wrap")
            .px(t.spacing.small)
            .h(26.0)
            .center()
            .radius(t.radii.small)
            .hover(t.hover)
            .focusable(true)
            .child(
                text(wrap_label)
                    .font(t.fonts.small_medium)
                    .color(t.text_muted),
            )
            .on_press_tx(|s, tx| {
                crate::effects::dispatch(s, Action::Run(crate::commands::CommandId::ToggleWrap), tx)
            }),
    )
}

fn cookies(s: &State, headers: &[(String, String)]) -> El {
    let t = &s.theme;
    let cookies = parse_response_cookies(headers);
    if cookies.is_empty() {
        return col()
            .key("cookies-empty")
            .grow(1.0)
            .min_h(0.0)
            .w_full()
            .center()
            .child(
                text("No response cookies")
                    .font(t.fonts.ui_medium)
                    .color(s.theme.text_muted),
            );
    }
    let rows = cookies
        .iter()
        .enumerate()
        .map(|(index, cookie)| cookie_row(s, index, cookie))
        .collect::<Vec<_>>();
    col()
        .key("cookies")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .px(t.spacing.large)
        .py(t.spacing.small)
        .gap(t.spacing.medium)
        .children(rows)
}

fn cookie_row(s: &State, index: usize, cookie: &ResponseCookie) -> El {
    let t = &s.theme;
    let attributes = cookie
        .attributes
        .iter()
        .map(|(name, value)| match value {
            Some(value) => format!("{name}={value}"),
            None => name.clone(),
        })
        .collect::<Vec<_>>()
        .join(" · ");
    let mut raw = text(format!("Set-Cookie: {}", cookie.raw))
        .key(format!("cookie-raw-{index}"))
        .font(t.fonts.mono)
        .color(t.text_muted)
        .grow(1.0)
        .selectable(true);
    if s.wrap {
        raw = raw.wrap().wrap_anywhere();
    }
    col()
        .key(format!("cookie-{index}"))
        .w_full()
        .gap(t.spacing.x_small)
        .child(
            row()
                .gap(t.spacing.large)
                .items_start()
                .child(
                    text(cookie.name.clone())
                        .key(format!("cookie-name-{index}"))
                        .font(t.fonts.mono)
                        .color(t.syntax.key)
                        .w(crate::theme::request_editor::RESPONSE_HEADER_NAME_WIDTH)
                        .wrap()
                        .wrap_anywhere()
                        .selectable(true),
                )
                .child(
                    text(cookie.value.clone())
                        .key(format!("cookie-value-{index}"))
                        .font(t.fonts.mono)
                        .color(t.text)
                        .grow(1.0)
                        .wrap()
                        .wrap_anywhere()
                        .selectable(true),
                ),
        )
        .child(
            text(if attributes.is_empty() {
                "No attributes".to_string()
            } else {
                attributes
            })
            .key(format!("cookie-attributes-{index}"))
            .font(t.fonts.small)
            .color(t.text_muted)
            .w_full()
            .wrap()
            .wrap_anywhere()
            .selectable(true),
        )
        .child(raw)
        .child(hairline(t))
}
