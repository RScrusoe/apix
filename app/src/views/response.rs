//! Response area: status line, timing, tabs and the active tab's content.

use rune::{El, col, el, row, text};

use crate::fmt;
use crate::state::{Action, Outcome, State, Tab};
use crate::theme::{font, radius, space};
use crate::transport::Reply;

use super::{body_viewer, empty, error, hairline, headers, history, timing};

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
        .px(space::SM)
        .h(24.0)
        .center()
        .radius(radius::PILL)
        .fill(color.alpha(0.16))
        .child(
            text(response.status.to_string())
                .font(font::PILL)
                .color(color),
        );
    let summary = row()
        .gap(space::MD)
        .center_y()
        .child(pill)
        .child(
            text(response.reason.clone())
                .key("reason")
                .font(font::UI_MEDIUM)
                .color(t.text),
        )
        .child(
            text(fmt::duration(response.timing.total))
                .key("total")
                .font(font::NUMERIC)
                .color(t.text_muted),
        )
        .child(
            text(fmt::size_summary(&response.size))
                .key("size")
                .font(font::NUMERIC)
                .color(t.text_muted),
        )
        .child(el().grow(1.0))
        .child(history::strip(s));

    let header = col()
        .gap(space::MD)
        .px(space::LG)
        .py(space::MD)
        .child(summary)
        .child(timing::view(s, &response.timing, reply.secure));

    let body = match s.tab {
        Tab::Body => body_viewer::view(s, &reply.lines),
        Tab::Headers => headers::view(s, &response.headers),
    };
    col()
        .key("success")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .child(header)
        .child(hairline(t))
        .child(tabs(s))
        .child(hairline(t))
        .child(body)
}

fn tab(s: &State, key: &str, label: &str, which: Tab) -> El {
    let t = &s.theme;
    let active = s.tab == which;
    col()
        .key(key.to_string())
        .role("tab")
        .label(label.to_string())
        .px(space::MD)
        .h(30.0)
        .center()
        .radius(radius::SM)
        .hover(t.hover)
        .focusable(true)
        .focus_ring(2.0, 0.0, t.focus_ring)
        .child(
            text(label.to_string())
                .font(font::UI_MEDIUM)
                .color(if active { t.text } else { t.text_muted }),
        )
        .on_press_tx(move |s, tx| crate::effects::dispatch(s, Action::SelectTab(which), tx))
}

fn tabs(s: &State) -> El {
    let t = &s.theme;
    let wrap_label = if s.wrap { "Wrap: on" } else { "Wrap: off" };
    let mut bar = row()
        .key("tabs")
        .w_full()
        .px(space::MD)
        .py(space::XS)
        .gap(space::XS)
        .center_y()
        .child(tab(s, "tab-body", "Body", Tab::Body))
        .child(tab(s, "tab-headers", "Headers", Tab::Headers))
        .child(el().grow(1.0));
    if let Some(notice) = &s.notice {
        bar = bar.child(
            text(notice.clone())
                .key("notice")
                .font(font::SMALL)
                .color(t.info),
        );
    }
    bar.child(
        row()
            .key("wrap-toggle")
            .role("button")
            .label("Toggle line wrap")
            .px(space::SM)
            .h(26.0)
            .center()
            .radius(radius::SM)
            .hover(t.hover)
            .focusable(true)
            .child(
                text(wrap_label)
                    .font(font::SMALL_MEDIUM)
                    .color(t.text_muted),
            )
            .on_press_tx(|s, tx| {
                crate::effects::dispatch(s, Action::Run(crate::commands::CommandId::ToggleWrap), tx)
            }),
    )
}
