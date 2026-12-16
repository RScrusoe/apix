//! Keyboard shortcut overlay, generated from the command registry: searchable, grouped,
//! and two columns wide so the whole map fits a small window.

use rune::{El, Key, KeyEvent, Tx, col, row, text, text_input};

use crate::commands::{self, CommandGroup, REGISTRY};
use crate::effects;
use crate::state::{Action, State};
use crate::theme::cheat_sheet;

use super::{dismiss, keycaps, overlay};

pub fn view(s: &State, max_height: f32) -> [El; 2] {
    let t = &s.theme;
    let query = s.cheat_query.text.trim().to_lowercase();
    let groups = CommandGroup::ALL;
    let (left, right) = groups.split_at(groups.len().div_ceil(2));
    let body = row()
        .key("cheat-body")
        .w_full()
        .gap(t.spacing.large)
        .items_start()
        .child(column(s, left, &query))
        .child(column(s, right, &query));
    let mut list = col()
        .key("cheat-list")
        .w_full()
        .gap(t.spacing.large)
        .max_h((max_height - cheat_sheet::CHROME_HEIGHT).max(cheat_sheet::MIN_BODY_HEIGHT))
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .child(body);
    if no_matches(s, &query) {
        list = list.child(
            text("No shortcuts match")
                .key("cheat-no-matches")
                .font(t.fonts.ui)
                .color(t.text_faint),
        );
    }
    let panel = col()
        .key("cheat-sheet")
        .role("dialog")
        .label("Keyboard shortcuts")
        .w(cheat_sheet::WIDTH)
        .gap(t.spacing.small)
        .padding(t.spacing.large)
        .radius(t.radii.large)
        .fill(t.surface_raised)
        .border(1.0, t.border)
        .modal(true, dismiss)
        .child(text("Keyboard shortcuts").font(t.fonts.title).color(t.text))
        .child(search_field(s))
        .child(list);
    overlay(t, "cheat", panel, max_height)
}

fn search_field(s: &State) -> El {
    row()
        .key("cheat-search-row")
        .w_full()
        .h(cheat_sheet::SEARCH_HEIGHT)
        .child(field(s))
}

fn field(s: &State) -> El {
    let t = &s.theme;
    text_input(&s.cheat_query, t.fonts.ui)
        .key("cheat-search")
        .label("Search shortcuts")
        .placeholder("Search shortcuts", t.text_faint)
        .single_line()
        .w_full()
        .radius(t.radii.small)
        .fill(t.bg)
        .border(
            1.0,
            if s.cheat_query.focused {
                t.focus_ring
            } else {
                t.border
            },
        )
        .color(t.text)
        .caret(t.text, t.selection)
        .on_edit(|s: &mut State| &mut s.cheat_query)
        .on_input_key(|s: &mut State, ev: &KeyEvent, tx: &mut Tx| {
            if ev.key != Key::Escape {
                return false;
            }
            effects::dispatch(s, Action::Dismiss, tx);
            true
        })
}

fn column(s: &State, groups: &[CommandGroup], query: &str) -> El {
    let t = &s.theme;
    col().grow(1.0).min_w(0.0).gap(t.spacing.large).children(
        groups
            .iter()
            .filter_map(|group| group_section(s, *group, query)),
    )
}

fn group_section(s: &State, group: CommandGroup, query: &str) -> Option<El> {
    let t = &s.theme;
    let rows: Vec<El> = REGISTRY
        .iter()
        .filter(|command| command.group == group && shown(s, command, query))
        .map(|command| {
            row()
                .key(format!("cheat-row-{:?}", command.id))
                .w_full()
                .h(cheat_sheet::ROW_HEIGHT)
                .center_y()
                .gap(t.spacing.small)
                .child(
                    text(command.title)
                        .font(t.fonts.ui)
                        .color(t.text)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(keycaps(t, command.id))
        })
        .collect();
    if rows.is_empty() {
        return None;
    }
    Some(
        col()
            .key(format!("cheat-group-{group:?}"))
            .w_full()
            .gap(t.spacing.x_small)
            .child(
                text(group.title())
                    .font(t.fonts.small_medium)
                    .color(t.text_faint),
            )
            .children(rows),
    )
}

fn shown(s: &State, command: &commands::Command, query: &str) -> bool {
    if s.prefs.ai_disabled && command.id.is_ai() {
        return false;
    }
    query.is_empty()
        || command.title.to_lowercase().contains(query)
        || commands::chord_labels(command.id)
            .iter()
            .any(|label| label.to_lowercase().contains(query))
}

fn no_matches(s: &State, query: &str) -> bool {
    !REGISTRY.iter().any(|command| shown(s, command, query))
}
