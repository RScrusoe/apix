//! The response history strip in the response header, and its dropdown.

use rune::{El, Tx, col, el, row, text};

use crate::commands::CommandId;
use crate::effects;
use crate::fmt;
use crate::history::Entry;
use crate::state::{Action, State};
use crate::theme::{font, radius, space};

use super::dismiss;

pub fn strip(s: &State) -> El {
    let t = &s.theme;
    let (history, now) = (&s.history, (s.clock)());
    let (Some(at), true) = (history.viewing(), !history.is_empty()) else {
        return el().key("history");
    };
    let entry = &history.entries()[at];
    let step = |key: &'static str, label: &'static str, glyph: &'static str, older: bool, id| {
        let enabled = history.can_step(older);
        row()
            .key(key)
            .role("button")
            .label(label)
            .size(24.0, 24.0)
            .center()
            .radius(radius::SM)
            .hover(if enabled { t.hover } else { t.bg.alpha(0.0) })
            .focusable(enabled)
            .focus_ring(2.0, 0.0, t.focus_ring)
            .child(text(glyph).font(font::UI_MEDIUM).color(if enabled {
                t.text_muted
            } else {
                t.text_faint.alpha(0.4)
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
        .px(space::SM)
        .gap(space::SM)
        .center_y()
        .radius(radius::SM)
        .hover(t.hover)
        .focusable(true)
        .focus_ring(2.0, 0.0, t.focus_ring)
        .child(
            text(fmt::ago(now, entry.at))
                .key("history-age")
                .font(font::SMALL)
                .color(t.text_muted),
        )
        .child(
            text(format!("{}/{}", at + 1, history.len()))
                .key("history-position")
                .font(font::NUMERIC)
                .color(t.text_faint),
        )
        .on_press_tx(|s: &mut State, tx: &mut Tx| {
            let open = !s.history_menu;
            effects::dispatch(s, Action::HistoryMenu(open), tx)
        });
    row()
        .key("history")
        .gap(space::XS)
        .center_y()
        .child(step(
            "history-older",
            "Older response",
            "‹",
            true,
            CommandId::HistoryPrev,
        ))
        .child(chip)
        .child(step(
            "history-newer",
            "Newer response",
            "›",
            false,
            CommandId::HistoryNext,
        ))
}

pub fn menu(s: &State) -> [El; 2] {
    let t = &s.theme;
    let now = (s.clock)();
    let current = s.history.viewing();
    let rows: Vec<El> = s
        .history
        .entries()
        .iter()
        .enumerate()
        .map(|(i, entry)| entry_row(s, i, entry, now, current == Some(i)))
        .collect();
    let panel = col()
        .key("history-menu")
        .role("listbox")
        .label("Response history")
        .w(320.0)
        .padding(space::SM)
        .radius(radius::LG)
        .fill(t.surface_raised)
        .border(1.0, t.border)
        .modal(true, dismiss)
        .children(rows);
    let scrim = el()
        .key("history-menu-scrim")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .fill(t.scrim.alpha(0.0))
        .a11y_hidden();
    let layer = row()
        .key("history-menu-layer")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .pt(space::TITLEBAR + 74.0)
        .pr(space::LG)
        .justify_end()
        .items_start()
        .child(panel);
    [scrim, layer]
}

fn entry_row(s: &State, at: usize, entry: &Entry, now: u64, current: bool) -> El {
    let t = &s.theme;
    let status = entry.reply.response.status;
    let color = t.status_color(status);
    row()
        .key(format!("history-entry-{at}"))
        .role("option")
        .label(format!("{status}, {}", fmt::ago(now, entry.at)))
        .w_full()
        .h(32.0)
        .px(space::SM)
        .gap(space::MD)
        .center_y()
        .radius(radius::SM)
        .fill(if current {
            t.selection
        } else {
            t.bg.alpha(0.0)
        })
        .hover(t.hover)
        .child(
            text(status.to_string())
                .font(font::PILL)
                .color(color)
                .w(36.0),
        )
        .child(
            text(fmt::duration(entry.reply.response.timing.total))
                .font(font::NUMERIC)
                .color(t.text_muted)
                .w(64.0),
        )
        .child(
            text(fmt::ago(now, entry.at))
                .font(font::SMALL)
                .color(t.text_faint)
                .grow(1.0),
        )
        .on_press_tx(move |s: &mut State, tx: &mut Tx| {
            effects::dispatch(s, Action::HistorySelect(at), tx)
        })
}
