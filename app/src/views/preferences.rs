//! Preferences sheet: responses kept per request, the response body cap, and the theme file.

use rune::{El, Tx, col, el, row, text, text_input};

use crate::effects;
use crate::prefs::{MAX_KEPT, MAX_RESPONSE_MB, MIN_MAX_RESPONSE_MB};
use crate::state::{Action, State};
use crate::theme::Theme;
use crate::theme_config::ThemeEntry;

use super::{dismiss, hairline, overlay};

pub fn view(s: &State, max_height: f32) -> [El; 2] {
    let t = &s.theme;
    let panel = col()
        .key("preferences")
        .role("dialog")
        .label("Preferences")
        .w(520.0)
        .radius(t.radii.large)
        .fill(t.surface_raised)
        .border(1.0, t.border)
        .modal(true, dismiss)
        .child(
            row()
                .px(t.spacing.large)
                .h(48.0)
                .center_y()
                .child(text("Preferences").font(t.fonts.title).color(t.text)),
        )
        .child(hairline(t))
        .child(
            col()
                .px(t.spacing.large)
                .py(t.spacing.medium)
                .gap(t.spacing.large)
                .min_h(0.0)
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .child(kept_setting(s))
                .child(max_response_setting(s))
                .child(request_history_setting(s))
                .child(ai_setting(s))
                .child(theme_setting(s)),
        )
        .child(hairline(t))
        .child(
            row()
                .px(t.spacing.large)
                .h(52.0)
                .center_y()
                .gap(t.spacing.small)
                .child(el().grow(1.0))
                .child(
                    row()
                        .key("preferences-done")
                        .role("button")
                        .label("Done")
                        .h(32.0)
                        .px(t.spacing.large)
                        .center()
                        .radius(t.radii.medium)
                        .fill(t.accent)
                        .hover(t.accent.alpha(0.85))
                        .focusable(true)
                        .focus_ring(2.0, 1.0, t.focus_ring)
                        .default_button()
                        .child(text("Done").font(t.fonts.ui_medium).color(t.on_accent))
                        .on_press_tx(|s: &mut State, tx: &mut Tx| {
                            effects::dispatch(s, Action::Dismiss, tx)
                        }),
                ),
        );
    overlay(t, "preferences", panel, max_height)
}

fn setting(s: &State, title: &str, detail: &str, control: El) -> El {
    let t = &s.theme;
    row()
        .w_full()
        .gap(t.spacing.large)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .shrink()
                .gap(2.0)
                .child(
                    text(title.to_string())
                        .font(t.fonts.ui_medium)
                        .color(t.text),
                )
                .child(
                    text(detail.to_string())
                        .font(t.fonts.small)
                        .color(t.text_faint)
                        .wrap_anywhere(),
                ),
        )
        .child(control)
}

fn stepper_button(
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
        .size(28.0, 28.0)
        .center()
        .radius(t.radii.small)
        .hover(t.hover)
        .focusable(true)
        .focus_ring(2.0, 0.0, t.focus_ring)
        .child(text(glyph).font(t.fonts.title).color(t.text_muted))
        .on_press_tx(move |s: &mut State, tx: &mut Tx| effects::dispatch(s, action.clone(), tx))
}

fn action_button(s: &State, key: &'static str, label: &'static str, action: Action) -> El {
    let t = &s.theme;
    row()
        .key(key)
        .role("button")
        .label(label)
        .h(28.0)
        .px(t.spacing.medium)
        .center()
        .radius(t.radii.small)
        .fill(t.bg)
        .border(1.0, t.border)
        .hover(t.hover)
        .focusable(true)
        .focus_ring(2.0, 0.0, t.focus_ring)
        .child(text(label).font(t.fonts.small_medium).color(t.text))
        .on_press_tx(move |s: &mut State, tx: &mut Tx| effects::dispatch(s, action.clone(), tx))
}

fn kept_setting(s: &State) -> El {
    let t = &s.theme;
    let kept = s.prefs.responses_kept;
    let input = text_input(&s.kept_edit, t.fonts.numeric)
        .color(t.text)
        .caret(t.text, t.selection)
        .key("kept-input")
        .label("Responses kept per request")
        .single_line()
        .w(52.0)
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
        .gap(t.spacing.x_small)
        .center_y()
        .child(stepper_button(
            s,
            "kept-less",
            "Keep fewer",
            "−",
            Action::SetKept(kept.saturating_sub(1)),
        ))
        .child(
            row()
                .h(28.0)
                .w(68.0)
                .px(t.spacing.small)
                .center_y()
                .radius(t.radii.small)
                .fill(s.theme.bg)
                .border(1.0, s.theme.border)
                .focus_within_ring(2.0, 0.0, s.theme.focus_ring)
                .child(input),
        )
        .child(stepper_button(
            s,
            "kept-more",
            "Keep more",
            "+",
            Action::SetKept((kept + 1).min(MAX_KEPT)),
        ));
    setting(
        s,
        "Responses kept per request",
        "Older responses are discarded. 0 turns history off.",
        control,
    )
}

fn max_response_setting(s: &State) -> El {
    let t = &s.theme;
    let current = s.prefs.max_response_mb;
    let input = text_input(&s.max_edit, t.fonts.numeric)
        .color(t.text)
        .caret(t.text, t.selection)
        .key("max-response-input")
        .label("Response body cap in megabytes")
        .single_line()
        .w(52.0)
        .on_edit(|s: &mut State| &mut s.max_edit)
        .on_input_change(|s: &mut State, tx: &mut Tx| {
            let digits: String = s
                .max_edit
                .text
                .chars()
                .filter(char::is_ascii_digit)
                .collect();
            let value = digits
                .parse::<u32>()
                .unwrap_or(MIN_MAX_RESPONSE_MB)
                .clamp(MIN_MAX_RESPONSE_MB, MAX_RESPONSE_MB);
            effects::dispatch(s, Action::SetMaxResponseMb(value), tx)
        });
    let control = row()
        .gap(t.spacing.x_small)
        .center_y()
        .child(stepper_button(
            s,
            "max-response-less",
            "Smaller cap",
            "−",
            Action::SetMaxResponseMb(current.saturating_sub(1).max(MIN_MAX_RESPONSE_MB)),
        ))
        .child(
            row()
                .h(28.0)
                .w(68.0)
                .px(t.spacing.small)
                .center_y()
                .radius(t.radii.small)
                .fill(s.theme.bg)
                .border(1.0, s.theme.border)
                .focus_within_ring(2.0, 0.0, s.theme.focus_ring)
                .child(input),
        )
        .child(stepper_button(
            s,
            "max-response-more",
            "Bigger cap",
            "+",
            Action::SetMaxResponseMb((current + 1).min(MAX_RESPONSE_MB)),
        ));
    setting(
        s,
        "Response body cap",
        "Largest response body kept, in MB (1 to 256). Requests are never capped.",
        control,
    )
}

fn request_history_setting(s: &State) -> El {
    let t = &s.theme;
    use crate::prefs::MAX_REQUEST_HISTORY_KEPT;

    let kept = s.prefs.request_history_kept;
    let control = row()
        .gap(t.spacing.x_small)
        .center_y()
        .child(stepper_button(
            s,
            "request-history-less",
            "Keep fewer",
            "−",
            Action::SetRequestHistoryKept(kept.saturating_sub(1)),
        ))
        .child(
            row()
                .h(28.0)
                .w(68.0)
                .px(t.spacing.small)
                .center_y()
                .radius(t.radii.small)
                .fill(s.theme.bg)
                .border(1.0, s.theme.border)
                .child(
                    text(kept.to_string())
                        .key("request-history-kept")
                        .font(t.fonts.numeric)
                        .color(s.theme.text),
                ),
        )
        .child(stepper_button(
            s,
            "request-history-more",
            "Keep more",
            "+",
            Action::SetRequestHistoryKept((kept + 1).min(MAX_REQUEST_HISTORY_KEPT)),
        ));
    setting(
        s,
        "Request history kept",
        "Sent request/response pairs kept for reopening. 0 turns it off.",
        control,
    )
}

fn ai_setting(s: &State) -> El {
    let t = &s.theme;
    let disabled = s.prefs.ai_disabled;
    // A switch shows the current state by knob position; the word next to it says it outright,
    // so neither reads as an action that has not happened yet.
    let track = row()
        .key("ai-enabled-toggle")
        .role("switch")
        .label(if disabled {
            "AI panel: off"
        } else {
            "AI panel: on"
        })
        .w(38.0)
        .h(22.0)
        .padding(3.0)
        .radius(t.radii.pill)
        .items_center()
        .fill(if disabled { t.bg } else { t.accent })
        .border(1.0, if disabled { t.border } else { t.accent })
        .hover(if disabled {
            t.hover
        } else {
            t.accent.alpha(0.85)
        })
        .focusable(true)
        .focus_ring(2.0, 0.0, t.focus_ring)
        .child(el().w(16.0).h(16.0).radius(t.radii.pill).fill(if disabled {
            t.text_faint
        } else {
            t.on_accent
        }))
        .on_press_tx(|s, tx| effects::dispatch(s, Action::SetAiDisabled(!s.prefs.ai_disabled), tx));
    let track = if disabled {
        track.justify_start()
    } else {
        track.justify_end()
    };
    let toggle = row()
        .gap(t.spacing.small)
        .items_center()
        .child(
            text(if disabled { "Disabled" } else { "Enabled" })
                .font(t.fonts.small)
                .color(if disabled { t.text_muted } else { t.text }),
        )
        .child(track);
    setting(
        s,
        "AI panel",
        "When disabled, the panel, its toolbar button, ⌘J and the palette entry are hidden.",
        toggle,
    )
}

fn theme_setting(s: &State) -> El {
    let t = &s.theme;
    let rows: Vec<El> = if s.themes_loaded {
        s.themes.iter().map(|entry| theme_row(s, entry)).collect()
    } else {
        vec![
            text("Loading themes…")
                .key("themes-loading")
                .font(t.fonts.small)
                .color(t.text_faint),
        ]
    };
    // No inner viewport: the preferences sheet already scrolls, and a nested one squeezed the
    // rows until they were clipped.
    // A minimum height keeps the rows from being squeezed by the sheet's scroll column.
    let list = col()
        .key("theme-list")
        .w_full()
        .gap(2.0)
        .min_h(120.0)
        .children(rows);
    col()
        .key("theme-setting")
        .w_full()
        .gap(t.spacing.small)
        .padding(t.spacing.medium)
        .radius(t.radii.medium)
        .border(1.0, t.border)
        .fill(t.bg)
        .child(text("Theme").font(t.fonts.ui_medium).color(t.text))
        .child(
            text("The two defaults are built in; the rest are files in your themes folder.")
                .font(t.fonts.small)
                .color(t.text_faint)
                .wrap_anywhere(),
        )
        .child(list)
        .child(
            row()
                .w_full()
                .gap(t.spacing.small)
                .child(action_button(
                    s,
                    "theme-reload",
                    "Reload",
                    Action::ReloadTheme,
                ))
                .child(action_button(
                    s,
                    "theme-copy-prompt",
                    "Copy prompt",
                    Action::CopyThemePrompt,
                ))
                .child(action_button(
                    s,
                    "theme-copy-path",
                    "Copy path",
                    Action::CopyThemePath,
                ))
                .child(el().grow(1.0))
                .child(action_button(
                    s,
                    "theme-reset",
                    "Reset to default",
                    Action::ResetTheme,
                )),
        )
}

fn theme_row(s: &State, entry: &ThemeEntry) -> El {
    let t = &s.theme;
    let active = s.prefs.theme.as_deref().unwrap_or("dark") == entry.id;
    let id = entry.id.clone();
    let selectable = row()
        .key(format!("theme-{}", entry.id))
        .role("radio")
        .label(&entry.name)
        .h(34.0)
        .grow(1.0)
        .min_w(0.0)
        .gap(t.spacing.small)
        .center_y()
        .px(t.spacing.small)
        .radius(t.radii.medium)
        .border(1.0, if active { t.accent } else { t.border })
        .fill(if active { t.selection } else { t.bg.alpha(0.0) })
        .hover(t.hover)
        .focusable(true)
        .focus_ring(2.0, 0.0, t.focus_ring)
        .child(swatches(t, entry.swatch))
        .child(
            text(entry.name.clone())
                .font(t.fonts.ui_medium)
                .color(t.text)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(
            text(if active { "✓" } else { "" })
                .font(t.fonts.small_medium)
                .color(t.accent),
        )
        .on_press_tx(move |s, tx| effects::dispatch(s, Action::ThemeSelect(id.clone()), tx));
    let mut line = row()
        .w_full()
        .gap(t.spacing.x_small)
        .center_y()
        .child(selectable);
    if entry.path.is_some() {
        let id = entry.id.clone();
        line = line.child(
            row()
                .key(format!("theme-delete-{}", entry.id))
                .role("button")
                .label(format!("Delete {}", entry.name))
                .size(28.0, 28.0)
                .center()
                .radius(t.radii.small)
                .hover(t.hover)
                .focusable(true)
                .focus_ring(2.0, 0.0, t.focus_ring)
                .child(text("×").font(t.fonts.ui).color(t.text_muted))
                .on_press_tx(move |s, tx| {
                    effects::dispatch(s, Action::ThemeDelete(id.clone()), tx)
                }),
        );
    }
    line
}

fn swatches(t: &Theme, colors: [rune::Color; 3]) -> El {
    row().gap(3.0).children(colors.into_iter().map(|color| {
        col()
            .size(14.0, 14.0)
            .radius(4.0)
            .fill(color)
            .border(1.0, t.border)
    }))
}
