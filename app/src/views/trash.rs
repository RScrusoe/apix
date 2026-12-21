//! Trash overlay: deleted requests and folders, kept for 14 days, with restore.

use rune::{El, col, el, row, text};

use crate::effects;
use crate::fmt;
use crate::state::{Action, State};

use crate::theme::alpha;
use crate::trash::RETENTION;

use super::{dismiss, hairline, overlay};

pub fn view(s: &State, max_height: f32) -> [El; 2] {
    let t = &s.theme;
    let now = (s.clock)();
    let kept_days = RETENTION.as_secs() / (24 * 60 * 60);
    let rows: Vec<El> = s
        .trash_entries
        .iter()
        .enumerate()
        .map(|(i, entry)| {
            let kind = if entry.is_request {
                "request"
            } else {
                "folder"
            };
            row()
                .key(format!("trash-row-{i}"))
                .w_full()
                .h(44.0)
                .px(t.spacing.small)
                .gap(t.spacing.medium)
                .center_y()
                .radius(t.radii.small)
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            text(entry.name.clone())
                                .font(t.fonts.ui_medium)
                                .color(t.text)
                                .truncate(),
                        )
                        .child(
                            text(format!(
                                "{kind} · {}/{} · deleted {}",
                                entry.collection,
                                entry.rel,
                                fmt::ago(now, entry.deleted_at)
                            ))
                            .font(t.fonts.small)
                            .color(t.text_faint)
                            .truncate(),
                        ),
                )
                .child(
                    row()
                        .key(format!("trash-restore-{i}"))
                        .role("button")
                        .label(format!("Restore {}", entry.name))
                        .h(28.0)
                        .px(t.spacing.small)
                        .center()
                        .radius(t.radii.small)
                        .fill(t.surface)
                        .border(1.0, t.border)
                        .hover(t.hover)
                        .focusable(true)
                        .focus_ring(2.0, 0.0, t.focus_ring)
                        .child(text("Restore").font(t.fonts.small_medium).color(t.text))
                        .on_press_tx(move |s, tx| {
                            effects::dispatch(s, Action::TrashRestore(i), tx)
                        }),
                )
        })
        .collect();

    let list = if rows.is_empty() {
        vec![
            text("Trash is empty")
                .key("trash-empty")
                .font(t.fonts.ui)
                .color(t.text_faint)
                .py(t.spacing.medium),
        ]
    } else {
        rows
    };

    let panel = col()
        .key("trash")
        .role("dialog")
        .label("Trash")
        .w(620.0)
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
                .child(text("Trash").font(t.fonts.title).color(t.text))
                .child(
                    text(format!("items are deleted after {kept_days} days"))
                        .font(t.fonts.small)
                        .color(t.text_faint),
                ),
        )
        .child(hairline(t))
        .child(
            col()
                .key("trash-list")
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
                        .key("trash-empty-all")
                        .role("button")
                        .label("Empty trash")
                        .h(32.0)
                        .px(t.spacing.large)
                        .center()
                        .radius(t.radii.medium)
                        .fill(t.error.alpha(alpha::DANGER))
                        .hover(t.error.alpha(alpha::DANGER_HOVER))
                        .focusable(true)
                        .focus_ring(2.0, 1.0, t.focus_ring)
                        .child(text("Empty trash").font(t.fonts.ui_medium).color(t.error))
                        .on_press_tx(|s, tx| effects::dispatch(s, Action::TrashEmptyAsk, tx)),
                )
                .child(el().grow(1.0))
                .child(
                    row()
                        .key("trash-done")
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
                        .on_press_tx(|s, tx| effects::dispatch(s, Action::TrashOpen(false), tx)),
                ),
        );
    overlay(t, "trash", panel, max_height)
}
