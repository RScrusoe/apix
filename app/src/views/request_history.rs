//! Request history overlay: every sent request, newest first, searchable, with reopen and
//! clear. Enter reopens the highlighted row.

use rune::{El, Key, KeyEvent, Tx, col, el, row, text, text_input};

use crate::effects;
use crate::fmt;
use crate::request_history::{cursor, matches};
use crate::state::{Action, State};
use crate::theme::{alpha, request_history as columns};

use super::{dismiss, hairline, overlay};

/// Keeps the arrow-selected row visible: the list scrolls, the selection does not.
fn scroll_selected_into_view(s: &State, tx: &mut Tx) {
    if let Some(at) = s.request_history_selected {
        tx.scroll_into_view_in("request-history-list", format!("request-history-row-{at}"));
    }
}

pub fn view(s: &State, max_height: f32) -> [El; 2] {
    let t = &s.theme;
    let now = (s.clock)();
    let visible = matches(&s.request_history, &s.request_history_query.text);
    let highlighted = cursor(
        &visible.iter().map(|(at, _)| *at).collect::<Vec<_>>(),
        s.request_history_selected,
    );

    let input = text_input(&s.request_history_query, t.fonts.ui)
        .color(t.text)
        .caret(t.text, t.selection)
        .key("request-history-search")
        .active_descendant(
            highlighted.map_or_else(String::new, |at| format!("request-history-row-{at}")),
        )
        .label("Search request history")
        .single_line()
        .w_full()
        .placeholder("Search by URL, name or method", t.text_faint)
        .on_edit(|s: &mut State| &mut s.request_history_query)
        .on_input_change(|s: &mut State, _tx: &mut Tx| s.request_history_selected = None)
        .on_submit(|s: &mut State, tx: &mut Tx| {
            effects::dispatch(s, Action::RequestHistorySubmit, tx)
        })
        .on_input_key(|s: &mut State, ev: &KeyEvent, tx: &mut Tx| match ev.key {
            Key::Up => {
                effects::dispatch(s, Action::RequestHistoryMove(-1), tx);
                scroll_selected_into_view(s, tx);
                true
            }
            Key::Down => {
                effects::dispatch(s, Action::RequestHistoryMove(1), tx);
                scroll_selected_into_view(s, tx);
                true
            }
            Key::Escape => {
                effects::dispatch(s, Action::Dismiss, tx);
                true
            }
            _ => false,
        });

    let rows: Vec<El> = visible
        .iter()
        .map(|(at, entry)| {
            let at = *at;
            let selected = highlighted == Some(at);
            let mut item = row()
                .key(format!("request-history-row-{at}"))
                .role("option")
                .label(format!(
                    "{} {}{}",
                    entry.request.method.as_str(),
                    entry.request.url,
                    if entry.body_truncated {
                        " (response truncated)"
                    } else {
                        ""
                    }
                ))
                .focusable(true)
                .focus_selected(selected)
                .w_full()
                .h(44.0)
                .px(t.spacing.small)
                .gap(t.spacing.medium)
                .center_y()
                .radius(t.radii.small)
                .fill(if selected {
                    t.selection
                } else {
                    t.bg.alpha(alpha::TRANSPARENT)
                })
                .hover(t.hover)
                .child(
                    text(entry.request.method.as_str())
                        .font(t.fonts.pill)
                        .color(t.method_color(&entry.request.method))
                        .w(56.0),
                )
                .child(
                    text(entry.request.url.clone())
                        .key(format!("request-history-url-{at}"))
                        .font(t.fonts.mono_url)
                        .color(t.text)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                );
            if entry.body_truncated {
                item = item.child(
                    text("Truncated")
                        .key(format!("request-history-truncated-{at}"))
                        .font(t.fonts.tag)
                        .color(t.warn),
                );
            }
            item.child(
                text(entry.status.to_string())
                    .font(t.fonts.pill)
                    .color(t.status_color(entry.status))
                    .w(columns::STATUS_COLUMN),
            )
            .child(
                text(fmt::duration(std::time::Duration::from_millis(
                    entry.timing_ms,
                )))
                .font(t.fonts.numeric)
                .color(t.text_muted)
                .w(columns::TIME_COLUMN),
            )
            .child(
                text(fmt::ago(now, entry.at))
                    .font(t.fonts.small)
                    .color(t.text_faint)
                    .w(columns::AGE_COLUMN),
            )
            // A press on the highlighted row reopens it; the first press only highlights.
            .on_press_tx(move |s: &mut State, tx| {
                let action = if selected {
                    Action::RequestHistoryReopen(at)
                } else {
                    Action::RequestHistorySelect(at)
                };
                effects::dispatch(s, action, tx)
            })
        })
        .collect();

    let list = if !rows.is_empty() {
        rows
    } else if s.request_history.is_empty() {
        vec![
            text("No requests sent yet")
                .key("request-history-empty")
                .font(t.fonts.ui)
                .color(t.text_faint)
                .py(t.spacing.medium),
        ]
    } else {
        vec![
            text("No matching requests")
                .key("request-history-no-match")
                .font(t.fonts.ui)
                .color(t.text_faint)
                .py(t.spacing.medium),
        ]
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
        .child(
            row()
                .w_full()
                .px(t.spacing.large)
                .pb(t.spacing.medium)
                .child(input),
        )
        .child(hairline(t))
        .child(
            col()
                .key("request-history-list")
                .role("listbox")
                .focus_group()
                .focus_follows()
                .w_full()
                .min_h(0.0)
                .max_h((max_height - 190.0).max(120.0))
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
                        .fill(t.error.alpha(alpha::DANGER))
                        .hover(t.error.alpha(alpha::DANGER_HOVER))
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
                        .hover(t.accent.alpha(alpha::ACCENT_HOVER))
                        .focusable(true)
                        .focus_ring(2.0, 1.0, t.focus_ring)
                        .child(text("Done").font(t.fonts.ui_medium).color(t.on_accent))
                        .on_press_tx(|s, tx| effects::dispatch(s, Action::Dismiss, tx)),
                ),
        );
    overlay(t, "request-history", panel, max_height)
}
