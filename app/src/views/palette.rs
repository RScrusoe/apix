//! Command palette overlay: commands, requests and environments, grouped and filtered.

use rune::{El, Key, KeyEvent, Tx, col, row, text, text_input};

use crate::commands;
use crate::effects;
use crate::state::{Action, PaletteEntry, PaletteItem, PaletteScope, State};
use crate::theme::{alpha, palette};

use super::{dismiss, keycaps, overlay};

pub fn view(s: &State, max_height: f32) -> [El; 2] {
    let t = &s.theme;
    let selected = s.palette.as_ref().map_or(0, |p| p.selected);
    let scope = s
        .palette
        .as_ref()
        .map_or(PaletteScope::All, |palette| palette.scope);
    let matches = s
        .palette
        .as_ref()
        .map_or(&[][..], |palette| palette.matches.as_slice());

    let input = text_input(&s.palette_query, t.fonts.ui)
        .color(t.text)
        .caret(t.text, t.selection)
        .key("palette-input")
        .active_descendant(format!("palette-row-{selected}"))
        .label(if scope == PaletteScope::Requests {
            "Search requests"
        } else {
            "Search commands"
        })
        .single_line()
        .w_full()
        .placeholder(
            if scope == PaletteScope::Requests {
                "Jump to a request"
            } else {
                "Type a command, request or environment"
            },
            t.text_faint,
        )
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
                scroll_selected_into_view(s, tx);
                true
            }
            Key::Down => {
                effects::dispatch(s, Action::PaletteMove(1), tx);
                scroll_selected_into_view(s, tx);
                true
            }
            _ => commands::dispatch(s, ev, tx),
        });

    let rows: Vec<El> = if matches.is_empty() {
        vec![
            text(if scope == PaletteScope::Requests {
                "No matching requests"
            } else {
                "No matching commands"
            })
            .key("palette-empty")
            .font(t.fonts.ui)
            .color(t.text_faint)
            .px(t.spacing.medium)
            .py(t.spacing.small),
        ]
    } else {
        rows(s, matches, selected)
    };

    let panel = col()
        .key("palette")
        .role("dialog")
        .label("Command palette")
        .w(palette::WIDTH)
        .radius(t.radii.large)
        .fill(t.surface_raised)
        .border(1.0, t.border)
        .modal(true, dismiss)
        .child(col().px(t.spacing.medium).py(t.spacing.medium).child(input))
        .child(super::hairline(t))
        .child(
            col()
                .key("palette-list")
                .role("listbox")
                .focus_group()
                .padding(t.spacing.small)
                .max_h((max_height - 64.0).max(120.0))
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .children(rows),
        );
    overlay(t, "palette", panel, max_height)
}

fn rows(s: &State, matches: &[PaletteEntry], selected: usize) -> Vec<El> {
    let t = &s.theme;
    let mut rows = Vec::new();
    let mut group = "";
    for (index, entry) in matches.iter().enumerate() {
        if entry.group != group {
            group = &entry.group;
            rows.push(
                row()
                    .key(format!("palette-group-{}", slug(group)))
                    .w_full()
                    .h(palette::GROUP_HEIGHT)
                    .px(t.spacing.medium)
                    .items_end()
                    .child(
                        text(group.to_string())
                            .font(t.fonts.small_medium)
                            .color(t.text_faint),
                    ),
            );
        }
        rows.push(row_view(s, index, entry, index == selected));
    }
    rows
}

/// Keeps the arrow-selected row visible: the list scrolls, the selection does not.
fn scroll_selected_into_view(s: &State, tx: &mut Tx) {
    if let Some(palette) = s.palette.as_ref() {
        tx.scroll_into_view_in("palette-list", format!("palette-row-{}", palette.selected));
    }
}

fn row_view(s: &State, index: usize, entry: &PaletteEntry, selected: bool) -> El {
    let t = &s.theme;
    let press = match &entry.item {
        PaletteItem::Command(id) => Action::PaletteRun(*id),
        item => Action::PaletteRunItem(item.clone()),
    };
    let mut line = row()
        .key(format!("palette-row-{index}"))
        .role("option")
        .label(entry.title.clone())
        .focusable(true)
        .focus_selected(selected)
        .w_full()
        .h(palette::ROW_HEIGHT)
        .px(t.spacing.medium)
        .center_y()
        .gap(t.spacing.small)
        .radius(t.radii.medium)
        .fill(if selected {
            t.hover
        } else {
            t.surface_raised.alpha(alpha::TRANSPARENT)
        })
        .hover(t.hover)
        .child(
            text(entry.title.clone())
                .font(t.fonts.ui)
                .color(t.text)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        );
    if let PaletteItem::Command(id) = entry.item {
        line = line.child(keycaps(t, id));
    }
    line.on_press_tx(move |s, tx| effects::dispatch(s, press.clone(), tx))
}

fn slug(group: &str) -> String {
    group.to_lowercase().replace(' ', "-")
}
