//! Preferences sheet: responses kept per request, the response body cap, and the theme file.

use rune::{El, Tx, col, el, row, text, text_input};

use crate::effects;
use crate::prefs::{
    MAX_EDITOR_FONT_SIZE, MAX_KEPT, MAX_RESPONSE_MB, MAX_TIMEOUT_S, MIN_EDITOR_FONT_SIZE,
    MIN_MAX_RESPONSE_MB, MIN_TIMEOUT_S,
};
use crate::state::{Action, State};
use crate::theme::{Theme, alpha};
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
                .shrink()
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .child(section(s, "General"))
                .child(kept_setting(s))
                .child(max_response_setting(s))
                .child(request_history_setting(s))
                .child(theme_setting(s))
                .child(section(s, "Network"))
                .child(timeout_setting(s))
                .child(verify_tls_setting(s))
                .child(redirects_setting(s))
                .child(section(s, "Editor"))
                .child(font_size_setting(s))
                .child(section(s, "AI"))
                .child(ai_setting(s)),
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
                        .hover(t.accent.alpha(alpha::ACCENT_HOVER))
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

fn section(s: &State, title: &str) -> El {
    let t = &s.theme;
    col()
        .key(format!("preferences-section-{title}"))
        .w_full()
        .gap(t.spacing.x_small)
        .pt(t.spacing.small)
        .child(
            text(title.to_string())
                .font(t.fonts.small_medium)
                .color(t.text_faint),
        )
        .child(hairline(t))
}

/// A pill switch: the knob position and the word beside it both show the current state.
fn switch(s: &State, key: &str, on: bool, word: &str, action: Action) -> El {
    let t = &s.theme;
    let track = row()
        .key(key.to_string())
        .role("switch")
        .label(format!("{word}: {}", if on { "on" } else { "off" }))
        .w(38.0)
        .h(22.0)
        .padding(3.0)
        .radius(t.radii.pill)
        .items_center()
        .fill(if on { t.accent } else { t.bg })
        .border(1.0, if on { t.accent } else { t.border })
        .hover(if on {
            t.accent.alpha(alpha::ACCENT_HOVER)
        } else {
            t.hover
        })
        .focusable(true)
        .focus_ring(2.0, 0.0, t.focus_ring)
        .child(el().w(16.0).h(16.0).radius(t.radii.pill).fill(if on {
            t.on_accent
        } else {
            t.text_faint
        }))
        .on_press_tx(move |s: &mut State, tx: &mut Tx| effects::dispatch(s, action.clone(), tx));
    let track = if on {
        track.justify_end()
    } else {
        track.justify_start()
    };
    row()
        .gap(t.spacing.small)
        .items_center()
        .child(
            text(if on { "On" } else { "Off" })
                .font(t.fonts.small)
                .color(if on { t.text } else { t.text_muted }),
        )
        .child(track)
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
            Action::StepMaxResponse(-1),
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
            Action::StepMaxResponse(1),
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

fn timeout_setting(s: &State) -> El {
    let t = &s.theme;
    let input = text_input(&s.timeout_edit, t.fonts.numeric)
        .color(t.text)
        .caret(t.text, t.selection)
        .key("timeout-input")
        .label("Request timeout in seconds")
        .single_line()
        .w(52.0)
        .on_edit(|s: &mut State| &mut s.timeout_edit)
        .on_input_change(|s: &mut State, tx: &mut Tx| {
            let digits: String = s
                .timeout_edit
                .text
                .chars()
                .filter(char::is_ascii_digit)
                .collect();
            let value = digits.parse::<u64>().unwrap_or(MIN_TIMEOUT_S);
            effects::dispatch(s, Action::SetTimeout(value), tx)
        });
    let control = row()
        .gap(t.spacing.x_small)
        .center_y()
        .child(stepper_button(
            s,
            "timeout-less",
            "Shorter timeout",
            "−",
            Action::SetTimeout(
                s.prefs
                    .request_timeout_s
                    .saturating_sub(1)
                    .max(MIN_TIMEOUT_S),
            ),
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
            "timeout-more",
            "Longer timeout",
            "+",
            Action::SetTimeout((s.prefs.request_timeout_s + 1).min(MAX_TIMEOUT_S)),
        ));
    setting(
        s,
        "Request timeout",
        "Seconds before a request gives up (1 to 600).",
        control,
    )
}

fn verify_tls_setting(s: &State) -> El {
    let on = s.prefs.verify_tls;
    setting(
        s,
        "Verify TLS certificate",
        "Turn off only for a local host with a self-signed certificate.",
        switch(
            s,
            "verify-tls-toggle",
            on,
            "Verify TLS",
            Action::ToggleVerifyTls,
        ),
    )
}

fn redirects_setting(s: &State) -> El {
    let on = s.prefs.follow_redirects;
    setting(
        s,
        "Follow redirects",
        "Follow 3xx responses to their destination.",
        switch(
            s,
            "follow-redirects-toggle",
            on,
            "Follow redirects",
            Action::ToggleFollowRedirects,
        ),
    )
}

fn font_size_setting(s: &State) -> El {
    let t = &s.theme;
    let size = s.prefs.editor_font_size;
    let control = row()
        .gap(t.spacing.x_small)
        .center_y()
        .child(stepper_button(
            s,
            "font-size-less",
            "Smaller text",
            "−",
            Action::SetEditorFontSize(size - 1.0),
        ))
        .child(
            row()
                .h(28.0)
                .w(68.0)
                .center()
                .radius(t.radii.small)
                .fill(s.theme.bg)
                .border(1.0, s.theme.border)
                .child(
                    text(format!("{size:.1} pt"))
                        .key("editor-font-size")
                        .font(t.fonts.numeric)
                        .color(s.theme.text),
                ),
        )
        .child(stepper_button(
            s,
            "font-size-more",
            "Larger text",
            "+",
            Action::SetEditorFontSize(size + 1.0),
        ));
    setting(
        s,
        "Editor font size",
        format!(
            "Response body and other monospace text ({MIN_EDITOR_FONT_SIZE:.0} to {MAX_EDITOR_FONT_SIZE:.0} pt)."
        )
        .as_str(),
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
            t.accent.alpha(alpha::ACCENT_HOVER)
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
        .role("radiogroup")
        .focus_group()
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
                .child(
                    action_button(
                        s,
                        "theme-copy-prompt",
                        "Copy AI system prompt",
                        Action::CopyThemePrompt,
                    )
                    .help("Copies the system prompt sent to the AI"),
                )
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
        .focus_selected(active)
        .h(34.0)
        .grow(1.0)
        .min_w(0.0)
        .gap(t.spacing.small)
        .center_y()
        .px(t.spacing.small)
        .radius(t.radii.medium)
        .border(1.0, if active { t.accent } else { t.border })
        .fill(if active {
            t.selection
        } else {
            t.bg.alpha(alpha::TRANSPARENT)
        })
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
