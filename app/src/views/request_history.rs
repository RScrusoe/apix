//! Request history overlay: every sent request, newest first, with reopen and clear.

use rune::{El, col, el, row, text};

use crate::effects;
use crate::fmt;
use crate::state::{Action, State};

use super::{dismiss, hairline, overlay};

pub fn view(s: &State, max_height: f32) -> [El; 2] {
    let t = &s.theme;
    let now = (s.clock)();
    let rows: Vec<El> = s
        .request_history
        .entries()
        .iter()
        .enumerate()
        .map(|(i, entry)| {
            row()
                .key(format!("request-history-row-{i}"))
                .w_full()
                .h(44.0)
                .px(t.spacing.small)
                .gap(t.spacing.medium)
                .center_y()
                .radius(t.radii.small)
                .child(
                    text(entry.request.method.as_str())
                        .font(t.fonts.pill)
                        .color(t.method_color(&entry.request.method))
                        .w(56.0),
                )
                .child(
                    text(entry.request.url.clone())
                        .font(t.fonts.mono_url)
                        .color(t.text)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(
                    text(entry.status.to_string())
                        .font(t.fonts.pill)
                        .color(t.status_color(entry.status))
                        .w(36.0),
                )
                .child(
                    text(fmt::ago(now, entry.at))
                        .font(t.fonts.small)
                        .color(t.text_faint)
                        .w(64.0),
                )
                .child(
                    row()
                        .key(format!("request-history-reopen-{i}"))
                        .role("button")
                        .label(format!("Reopen {}", entry.request.name))
                        .h(28.0)
                        .px(t.spacing.small)
                        .center()
                        .radius(t.radii.small)
                        .fill(t.surface)
                        .border(1.0, t.border)
                        .hover(t.hover)
                        .focusable(true)
                        .focus_ring(2.0, 0.0, t.focus_ring)
                        .child(text("Reopen").font(t.fonts.small_medium).color(t.text))
                        .on_press_tx(move |s, tx| {
                            effects::dispatch(s, Action::RequestHistoryReopen(i), tx)
                        }),
                )
        })
        .collect();

    let list = if rows.is_empty() {
        vec![
            text("No requests sent yet")
                .key("request-history-empty")
                .font(t.fonts.ui)
                .color(t.text_faint)
                .py(t.spacing.medium),
        ]
    } else {
        rows
    };

    let panel = col()
        .key("request-history")
        .role("dialog")
        .label("Request history")
        .w(680.0)
        .radius(t.radii.large)
        .fill(t.surface_raised)
        .border(1.0, t.border)
        .modal(true, dismiss)
        .child(
            row()
                .px(t.spacing.large)
                .py(t.spacing.medium)
                .gap(t.spacing.small)
                .center_y()
                .child(text("Request history").font(t.fonts.title).color(t.text))
                .child(el().grow(1.0))
                .child(
                    text(format!("{} entries", s.request_history.len()))
                        .font(t.fonts.small)
                        .color(t.text_faint),
                ),
        )
        .child(hairline(t))
        .child(
            col()
                .key("request-history-list")
                .w_full()
                .min_h(0.0)
                .max_h((max_height - 150.0).max(120.0))
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .padding(t.spacing.small)
                .children(list),
        )
        .child(hairline(t))
        .child(
            row()
                .px(t.spacing.large)
                .h(52.0)
                .gap(t.spacing.small)
                .center_y()
                .child(
                    row()
                        .key("request-history-clear")
                        .role("button")
                        .label("Clear history")
                        .h(32.0)
                        .px(t.spacing.large)
                        .center()
                        .radius(t.radii.medium)
                        .fill(t.error.alpha(0.14))
                        .hover(t.error.alpha(0.22))
                        .focusable(true)
                        .focus_ring(2.0, 1.0, t.focus_ring)
                        .child(text("Clear").font(t.fonts.ui_medium).color(t.error))
                        .on_press_tx(|s, tx| effects::dispatch(s, Action::RequestHistoryClear, tx)),
                )
                .child(el().grow(1.0))
                .child(
                    row()
                        .key("request-history-done")
                        .role("button")
                        .label("Done")
                        .h(32.0)
                        .px(t.spacing.large)
                        .center()
                        .radius(t.radii.medium)
                        .fill(t.accent)
                        .hover(t.accent.alpha(0.85))
                        .focusable(true)
                        .focus_ring(2.0, 1.0, t.focus_ring)
                        .child(text("Done").font(t.fonts.ui_medium).color(t.on_accent))
                        .on_press_tx(|s, tx| effects::dispatch(s, Action::Dismiss, tx)),
                ),
        );
    overlay(t, "request-history", panel, max_height)
}
