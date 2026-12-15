//! Preferences sheet: responses kept per request, the response body cap, and the theme file.

use rune::{El, Tx, col, el, row, text, text_input};

use crate::effects;
use crate::prefs::{MAX_KEPT, MAX_RESPONSE_MB, MIN_MAX_RESPONSE_MB};
use crate::state::{Action, State};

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
                .child(theme_file_setting(s))
                .child(theme_setting(s)),
        )
        .child(hairline(t))
        .child(
            row()
                .px(t.spacing.large)
                .h(52.0)
                .center_y()
                .gap(t.spacing.small)
                .child(action_button(
                    s,
                    "theme-reset",
                    "Reset theme to default",
                    Action::ResetTheme,
                ))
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

fn theme_file_setting(s: &State) -> El {
    let t = &s.theme;
    let path = s.paths.as_ref().map_or_else(
        || "No workspace folder yet".to_string(),
        |paths| paths.theme_file().display().to_string(),
    );
    setting(
        s,
        "Theme file",
        &path,
        row()
            .gap(t.spacing.small)
            .center_y()
            .child(action_button(
                s,
                "theme-copy-path",
                "Copy path",
                Action::CopyThemePath,
            ))
            .child(action_button(
                s,
                "theme-copy-prompt",
                "Copy prompt",
                Action::CopyThemePrompt,
            ))
            .child(action_button(
                s,
                "theme-reload",
                "Reload theme",
                Action::ReloadTheme,
            )),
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
                .px(t.spacing.medium)
                .gap(t.spacing.small)
                .center_y()
                .radius(t.radii.medium)
                .border(1.0, if selected { t.accent } else { t.border })
                .fill(if selected {
                    t.selection
                } else {
                    t.bg.alpha(0.0)
                })
                .child(text(name).font(t.fonts.ui_medium).color(if note.is_some() {
                    t.text_faint
                } else {
                    t.text
                }));
            if let Some(note) = note {
                line = line.child(text(note).font(t.fonts.small).color(t.text_faint));
            }
            line
        };
    setting(
        s,
        "Theme",
        "The colours above come from the theme file when it exists.",
        row()
            .gap(t.spacing.small)
            .child(option("theme-dark", "Dark", true, None))
            .child(option("theme-light", "Light", false, Some("coming soon"))),
    )
}
