//! Command palette overlay: fuzzy filter over the registry.

use rune::{El, Key, KeyEvent, Tx, col, row, text, text_input};

use crate::commands;
use crate::effects;
use crate::state::{Action, State};

use super::{dismiss, keycaps, overlay};

pub fn view(s: &State, max_height: f32) -> [El; 2] {
    let t = &s.theme;
    let selected = s.palette.as_ref().map_or(0, |p| p.selected);
    let matches = s.palette_matches();

    let input = text_input(&s.palette_query, t.fonts.ui)
        .color(t.text)
        .caret(t.text, t.selection)
        .key("palette-input")
        .label("Search commands")
        .single_line()
        .w_full()
        .placeholder("Type a command", t.text_faint)
        .on_edit(|s: &mut State| &mut s.palette_query)
        .on_input_change(|s: &mut State, tx: &mut Tx| {
            effects::dispatch(s, Action::PaletteReset, tx)
        })
        .on_submit(|s: &mut State, tx: &mut Tx| {
            effects::dispatch(s, Action::PaletteRunSelected, tx)
        })
        .on_input_key(|s: &mut State, ev: &KeyEvent, tx: &mut Tx| match ev.key {
            Key::Up => {
                effects::dispatch(s, Action::PaletteMove(-1), tx);
                true
            }
            Key::Down => {
                effects::dispatch(s, Action::PaletteMove(1), tx);
                true
            }
            _ => commands::dispatch(s, ev, tx),
        });

    let rows: Vec<El> = if matches.is_empty() {
        vec![
            text("No matching commands")
                .key("palette-empty")
                .font(t.fonts.ui)
                .color(t.text_faint)
                .px(t.spacing.medium)
                .py(t.spacing.small),
        ]
    } else {
        matches
            .iter()
            .enumerate()
            .map(|(i, command)| {
                let enabled = commands::is_enabled(s, command.id);
                let id = command.id;
                row()
                    .key(format!("palette-row-{:?}", command.id))
                    .role("option")
                    .label(command.title)
                    .w_full()
                    .h(34.0)
                    .px(t.spacing.medium)
                    .center_y()
                    .radius(t.radii.medium)
                    .fill(if i == selected {
                        t.hover
                    } else {
                        t.surface_raised.alpha(0.0)
                    })
                    .hover(t.hover)
                    .child(
                        text(command.title)
                            .font(t.fonts.ui)
                            .color(if enabled { t.text } else { t.text_faint })
                            .grow(1.0),
                    )
                    .child(keycaps(t, command.id))
                    .on_press_tx(move |s, tx| effects::dispatch(s, Action::PaletteRun(id), tx))
            })
            .collect()
    };

    let panel = col()
        .key("palette")
        .role("dialog")
        .label("Command palette")
        .w(560.0)
        .radius(t.radii.large)
        .fill(t.surface_raised)
        .border(1.0, t.border)
        .modal(true, dismiss)
        .child(col().px(t.spacing.medium).py(t.spacing.medium).child(input))
        .child(super::hairline(t))
        .child(
            col()
                .key("palette-list")
                .padding(t.spacing.small)
                .max_h((max_height - 64.0).max(120.0))
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .children(rows),
        );
    overlay(t, "palette", panel, max_height)
}
