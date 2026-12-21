//! Keyboard-first search controls for the body in focus, floating over it.

use rune::{Align, El, Key, KeyEvent, Side, Tx, icon, row, text, text_input};

use crate::commands;
use crate::effects;
use crate::state::{Action, State};
use crate::theme::find as size;

use super::icons;

pub fn view(s: &State) -> El {
    let t = &s.theme;
    let target = s.find.source.label();
    let label = if s.find.results_query.as_deref() == Some(s.find.query.text.as_str()) {
        if s.find.hits.is_empty() {
            "No matches".to_string()
        } else {
            format!("{}/{}", s.find.selected + 1, s.find.hits.len())
        }
    } else {
        "–".to_string()
    };
    let mut bar = row()
        .key("response-find")
        .w(size::BAR_WIDTH)
        .h(size::HEIGHT)
        .gap(t.spacing.small)
        .px(t.spacing.small)
        .center_y()
        .radius(t.radii.medium)
        .fill(t.surface_raised)
        .border(t.metrics.hairline_border_width, t.border);
    if let Some(target) = s.find.return_to.clone() {
        bar = bar.focus_return(target);
    }
    let bar = bar
        .child(icon(s.kit.glyph.search, size::ICON).color(t.text_muted))
        .child(
            text_input(&s.find.query, t.fonts.mono)
                .color(t.text)
                .caret(t.text, t.selection)
                .key("response-find-input")
                .label(format!("Find in {target}"))
                .single_line()
                .h(size::INPUT_HEIGHT)
                .px(t.spacing.small)
                .radius(t.radii.small)
                .fill(t.surface)
                .border(t.metrics.hairline_border_width, t.border)
                .grow(1.0)
                .placeholder(format!("Find in {target}"), t.text_faint)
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
            text(label.clone())
                .key("response-find-count")
                .role("status")
                .label(label)
                .font(t.fonts.small)
                .color(t.text_muted),
        )
        .child(button(
            s,
            "response-find-previous",
            "Previous match",
            &icons::ARROW_UP,
            "⇧↵",
            Action::FindPrevious,
        ))
        .child(button(
            s,
            "response-find-next",
            "Next match",
            &icons::ARROW_DOWN,
            "↵",
            Action::FindNext,
        ))
        .child(button(
            s,
            "response-find-close",
            "Close find",
            &icons::CLOSE,
            "esc",
            Action::FindClose,
        ));
    row()
        .w(size::BAR_WIDTH + t.spacing.small)
        .pr(t.spacing.small)
        .anchored(
            match s.find.source {
                crate::state::FindSource::Request => "request-tabs",
                crate::state::FindSource::Response => "tabs",
            },
            Side::Bottom,
            Align::End,
            t.spacing.x_small,
        )
        .child(bar)
}

fn button(
    s: &State,
    key: &'static str,
    label: &'static str,
    glyph: &'static rune::Icon,
    hint: &'static str,
    action: Action,
) -> El {
    let t = &s.theme;
    row()
        .key(key)
        .role("button")
        .label(label)
        .help(format!("{label} ({hint})"))
        .size(size::BUTTON, size::BUTTON)
        .center()
        .radius(t.radii.small)
        .hover(t.hover)
        .focusable(true)
        .focus_ring(
            t.metrics.focus_ring_width,
            t.metrics.focus_ring_gap,
            t.focus_ring,
        )
        .child(icon(glyph, size::ICON).color(t.text_muted))
        .on_press_tx(move |s, tx| effects::dispatch(s, action.clone(), tx))
}
