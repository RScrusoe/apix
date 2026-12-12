//! Preferences sheet: responses kept per request, and the theme picker placeholder.

use rune::{El, Tx, col, el, row, text, text_input};

use crate::effects;
use crate::prefs::MAX_KEPT;
use crate::state::{Action, State};
use crate::theme::{font, radius, space};

use super::{dismiss, hairline, overlay};

pub fn view(s: &State) -> [El; 2] {
    let t = &s.theme;
    let panel = col()
        .key("preferences")
        .role("dialog")
        .label("Preferences")
        .w(520.0)
        .radius(radius::LG)
        .fill(t.surface_raised)
        .border(1.0, t.border)
        .modal(true, dismiss)
        .child(
            row()
                .px(space::LG)
                .h(48.0)
                .center_y()
                .child(text("Preferences").font(font::TITLE).color(t.text)),
        )
        .child(hairline(t))
        .child(
            col()
                .px(space::LG)
                .py(space::MD)
                .gap(space::LG)
                .child(kept_setting(s))
                .child(theme_setting(s)),
        )
        .child(hairline(t))
        .child(
            row()
                .px(space::LG)
                .h(52.0)
                .center_y()
                .child(el().grow(1.0))
                .child(
                    row()
                        .key("preferences-done")
                        .role("button")
                        .label("Done")
                        .h(32.0)
                        .px(space::LG)
                        .center()
                        .radius(radius::MD)
                        .fill(t.accent)
                        .hover(t.accent.alpha(0.85))
                        .focusable(true)
                        .focus_ring(2.0, 1.0, t.focus_ring)
                        .default_button()
                        .child(text("Done").font(font::UI_MEDIUM).color(t.on_accent))
                        .on_press_tx(|s: &mut State, tx: &mut Tx| {
                            effects::dispatch(s, Action::Dismiss, tx)
                        }),
                ),
        );
    overlay(t, "preferences", panel)
}

fn setting(s: &State, title: &str, detail: &str, control: El) -> El {
    let t = &s.theme;
    row()
        .w_full()
        .gap(space::LG)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .gap(2.0)
                .child(text(title.to_string()).font(font::UI_MEDIUM).color(t.text))
                .child(
                    text(detail.to_string())
                        .font(font::SMALL)
                        .color(t.text_faint),
                ),
        )
        .child(control)
}

fn kept_setting(s: &State) -> El {
    let t = &s.theme;
    let kept = s.prefs.responses_kept;
    let step = |key: &'static str, label: &'static str, glyph: &'static str, next: u32| {
        row()
            .key(key)
            .role("button")
            .label(label)
            .size(28.0, 28.0)
            .center()
            .radius(radius::SM)
            .hover(t.hover)
            .focusable(true)
            .focus_ring(2.0, 0.0, t.focus_ring)
            .child(text(glyph).font(font::TITLE).color(t.text_muted))
            .on_press_tx(move |s: &mut State, tx: &mut Tx| {
                s.kept_edit = rune::TextEdit::new(next.to_string());
                effects::dispatch(s, Action::SetKept(next), tx)
            })
    };
    let input = text_input(&s.kept_edit, font::NUMERIC)
        .key("kept-input")
        .single_line()
        .w(44.0)
        .on_edit(|s: &mut State| &mut s.kept_edit)
        .on_input_change(|s: &mut State, tx: &mut Tx| {
            let digits: String = s
                .kept_edit
                .text
                .chars()
                .filter(char::is_ascii_digit)
                .collect();
            let value = digits.parse::<u32>().unwrap_or(0).min(MAX_KEPT);
            effects::dispatch(s, Action::SetKept(value), tx)
        });
    let control = row()
        .gap(space::XS)
        .center_y()
        .child(step("kept-less", "Keep fewer", "−", kept.saturating_sub(1)))
        .child(
            row()
                .h(28.0)
                .px(space::SM)
                .center()
                .radius(radius::SM)
                .fill(t.bg)
                .border(1.0, t.border)
                .focus_within_ring(2.0, 0.0, t.focus_ring)
                .child(input),
        )
        .child(step(
            "kept-more",
            "Keep more",
            "+",
            (kept + 1).min(MAX_KEPT),
        ));
    setting(
        s,
        "Responses kept per request",
        "Older responses are discarded. 0 turns history off.",
        control,
    )
}

fn theme_setting(s: &State) -> El {
    let t = &s.theme;
    let option =
        |key: &'static str, name: &'static str, selected: bool, note: Option<&'static str>| {
            let mut line = row()
                .key(key)
                .role("radio")
                .label(name)
                .h(32.0)
                .px(space::MD)
                .gap(space::SM)
                .center_y()
                .radius(radius::MD)
                .border(1.0, if selected { t.accent } else { t.border })
                .fill(if selected {
                    t.selection
                } else {
                    t.bg.alpha(0.0)
                })
                .child(text(name).font(font::UI_MEDIUM).color(if note.is_some() {
                    t.text_faint
                } else {
                    t.text
                }));
            if let Some(note) = note {
                line = line.child(text(note).font(font::SMALL).color(t.text_faint));
            }
            line
        };
    setting(
        s,
        "Theme",
        "Light arrives in a later release.",
        row()
            .gap(space::SM)
            .child(option("theme-dark", "Dark", true, None))
            .child(option("theme-light", "Light", false, Some("coming soon"))),
    )
}
