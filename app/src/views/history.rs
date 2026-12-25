//! The response history strip in the response header, and its dropdown.

use rune::{Align, El, Side, Tx, col, el, icon, row, text};
use rune_kit::{PopupItem, PopupList};

use crate::commands::CommandId;
use crate::effects;
use crate::fmt;
use crate::history::Entry;
use crate::state::{Action, State};
use crate::theme::{alpha, history as history_theme, response as response_theme};

use super::{dismiss, icons};

pub fn strip(s: &State) -> El {
    let t = &s.theme;
    let (history, now) = (&s.history, (s.clock)());
    let (Some(at), true) = (history.viewing(), !history.is_empty()) else {
        return el().key("history");
    };
    let entry = &history.entries()[at];
    let step =
        |key: &'static str, label: &'static str, glyph: &'static rune::Icon, older: bool, id| {
            let enabled = history.can_step(older);
            row()
                .key(key)
                .role("button")
                .label(label)
                .size(24.0, 24.0)
                .center()
                .radius(t.radii.small)
                .hover(if enabled {
                    t.hover
                } else {
                    t.bg.alpha(alpha::TRANSPARENT)
                })
                .focusable(enabled)
                .focus_ring(2.0, 0.0, t.focus_ring)
                .child(icon(glyph, response_theme::ACTION_ICON).color(if enabled {
                    t.text_muted
                } else {
                    t.text_faint
                }))
                .on_press_tx(move |s: &mut State, tx: &mut Tx| {
                    effects::dispatch(s, Action::Run(id), tx)
                })
        };
    let chip = row()
        .key("history-chip")
        .role("button")
        .label("Response history")
        .help("Response history (⌘[ and ⌘])")
        .h(24.0)
        .px(t.spacing.small)
        .gap(t.spacing.small)
        .center_y()
        .radius(t.radii.small)
        .hover(t.hover)
        .focusable(true)
        .focus_ring(2.0, 0.0, t.focus_ring)
        .child(
            text(fmt::ago(now, entry.at))
                .key("history-age")
                .font(t.fonts.small)
                .color(t.text_muted),
        )
        .child(
            text(format!("{}/{}", at + 1, history.len()))
                .key("history-position")
                .font(t.fonts.numeric)
                .color(t.text_faint),
        )
        .on_press_tx(|s: &mut State, tx: &mut Tx| {
            let open = !s.history_menu;
            effects::dispatch(s, Action::HistoryMenu(open), tx)
        });
    row()
        .key("history")
        .gap(t.spacing.x_small)
        .center_y()
        .child(step(
            "history-older",
            "Older response",
            &icons::CHEVRON_LEFT,
            true,
            CommandId::HistoryPrev,
        ))
        .child(chip)
        .child(step(
            "history-newer",
            "Newer response",
            &icons::CHEVRON_RIGHT,
            false,
            CommandId::HistoryNext,
        ))
}

pub fn menu(s: &State, max_height: f32) -> Vec<El> {
    if !s.history_menu {
        return Vec::new();
    }
    let t = &s.theme;
    let now = (s.clock)();
    let items: Vec<PopupItem> = s
        .history
        .entries()
        .iter()
        .enumerate()
        .map(|(at, entry)| menu_item(t, at, entry, now))
        .collect();
    let mut layers = Vec::new();
    PopupList::new("history-menu", "history-chip")
        .open(true)
        .side(Side::Bottom)
        .align(Align::Start)
        .width(history_theme::MENU_WIDTH)
        .max_height(max_height)
        .label("Response history")
        .items(items)
        .active(Some(s.popup_active))
        .on_choose(|s: &mut State, id, tx| {
            if let Ok(at) = id.parse::<usize>() {
                effects::dispatch(s, Action::HistorySelect(at), tx);
            }
        })
        .on_close(|s: &mut State| s.history_menu = false)
        .build(&s.kit, &mut layers);
    // PopupList has no modal of its own; the wrapper gives Esc the same dismiss the old panel had.
    vec![
        col()
            .key("history-menu-layer")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .modal(false, dismiss)
            .children(layers),
    ]
}

/// One history row: status, duration, size and how long ago, as the popup's leading/label/
/// description/trailing.
fn menu_item(t: &crate::theme::Theme, at: usize, entry: &Entry, now: u64) -> PopupItem {
    let status = entry.status();
    let size = fmt::size_summary(&entry.size());
    PopupItem::new(at.to_string(), fmt::duration(entry.total()))
        .leading(
            text(status.to_string())
                .font(t.fonts.pill)
                .color(t.status_color(status)),
        )
        .description(if entry.truncated {
            format!("{size} · truncated")
        } else {
            size
        })
        .trailing(
            text(fmt::ago(now, entry.at))
                .font(t.fonts.small)
                .color(t.text_faint),
        )
}
