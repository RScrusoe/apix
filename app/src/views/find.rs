//! Keyboard-first search controls for the active response body.

use rune::{El, Key, KeyEvent, Tx, row, text, text_input};

use crate::commands;
use crate::effects;
use crate::state::{Action, State};
use crate::theme::request_editor as size;

pub fn view(s: &State) -> El {
    let t = &s.theme;
    let label = if s.find.results_query.as_deref() == Some(s.find.query.text.as_str()) {
        if s.find.hits.is_empty() {
            "No matches".to_string()
        } else {
            format!("{} of {}", s.find.selected + 1, s.find.hits.len())
        }
    } else {
        "Enter to search".to_string()
    };
    row()
        .key("response-find")
        .w_full()
        .h(size::ROW_HEIGHT + t.spacing.x_small)
        .gap(t.spacing.small)
        .px(t.spacing.large)
        .center_y()
        .fill(t.surface)
        .child(
            text_input(&s.find.query, t.fonts.mono)
                .color(t.text)
                .caret(t.text, t.selection)
                .key("response-find-input")
                .label("Find in response")
                .single_line()
                .grow(1.0)
                .placeholder("Find in response", t.text_faint)
                .on_edit(|s: &mut State| &mut s.find.query)
                .on_input_key(
                    |s: &mut State, event: &KeyEvent, tx: &mut Tx| match event.key {
                        Key::Enter => {
                            let action = if event.mods.shift {
                                Action::FindPrevious
                            } else {
                                Action::FindNext
                            };
                            effects::dispatch(s, action, tx);
                            true
                        }
                        Key::Escape => {
                            effects::dispatch(s, Action::FindClose, tx);
                            true
                        }
                        _ => commands::dispatch(s, event, tx),
                    },
                ),
        )
        .child(
            text(label)
                .key("response-find-count")
                .font(t.fonts.small)
                .color(t.text_muted),
        )
        .child(button(
            s,
            "response-find-previous",
            "Previous match",
            "↑",
            Action::FindPrevious,
        ))
        .child(button(
            s,
            "response-find-next",
            "Next match",
            "↓",
            Action::FindNext,
        ))
        .child(button(
            s,
            "response-find-close",
            "Close find",
            "×",
            Action::FindClose,
        ))
}

fn button(
    s: &State,
    key: &'static str,
    label: &'static str,
    glyph: &'static str,
    action: Action,
) -> El {
    let t = &s.theme;
    row()
        .key(key)
        .role("button")
        .label(label)
        .size(size::ICON_BUTTON, size::ICON_BUTTON)
        .center()
        .radius(t.radii.small)
        .hover(t.hover)
        .focusable(true)
        .focus_ring(
            t.metrics.focus_ring_width,
            t.metrics.focus_ring_gap,
            t.focus_ring,
        )
        .child(text(glyph).font(t.fonts.ui_medium).color(t.text_muted))
        .on_press_tx(move |s, tx| effects::dispatch(s, action.clone(), tx))
}
