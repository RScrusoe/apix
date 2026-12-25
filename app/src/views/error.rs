//! A failed send, explained in plain words, with retry and copy actions.

use apix_http::SendError;
use rune::{El, Tx, col, icon, row, text};

use crate::commands::CommandId;
use crate::effects;
use crate::state::{Action, State};
use crate::theme::response as response_theme;

pub struct Explanation {
    /// The error class, short enough to head the card: "DNS error", "Timeout".
    pub class: &'static str,
    /// The same thing in plain words.
    pub title: &'static str,
    pub hint: &'static str,
    /// The technical detail (host, message, path), kept for the trail.
    pub detail: String,
}

pub fn explain(error: &SendError) -> Explanation {
    let (class, title, hint, detail) = match error {
        SendError::InvalidUrl(url) => (
            "Invalid URL",
            "That URL does not look right",
            "Check the address for typos, and include the scheme, like https://.",
            url.clone(),
        ),
        SendError::Dns(host) => (
            "DNS error",
            "Could not find that host",
            "Check the spelling, and that you are online or on the right VPN.",
            host.clone(),
        ),
        SendError::Connect(message) => (
            "Connection error",
            "Could not connect",
            "The server refused or did not answer. Check the port and that it is running.",
            message.clone(),
        ),
        SendError::Tls(message) => (
            "TLS error",
            "The secure connection failed",
            "The certificate may be invalid or expired, or the server may not speak HTTPS.",
            message.clone(),
        ),
        SendError::Timeout => (
            "Timeout",
            "The request timed out",
            "The server took too long to answer. Try again, or check that it is healthy.",
            String::new(),
        ),
        SendError::Cancelled => (
            "Cancelled",
            "Request cancelled",
            "Send it again with Retry.",
            String::new(),
        ),
        SendError::File { path, message } => (
            "File error",
            "Could not read a file",
            "Check that the file exists and can be opened.",
            format!("{path}: {message}"),
        ),
        SendError::Other(message) => (
            "Request error",
            "Something went wrong",
            "Try again in a moment.",
            message.clone(),
        ),
    };
    Explanation {
        class,
        title,
        hint,
        detail,
    }
}

/// The card's text as one clipboard string: what failed, what to try, and the detail.
fn details_text(explanation: &Explanation) -> String {
    let mut out = format!(
        "{}: {}\n{}",
        explanation.class, explanation.title, explanation.hint
    );
    if !explanation.detail.is_empty() {
        out.push_str("\n\n");
        out.push_str(&explanation.detail);
    }
    out
}

pub fn view(s: &State, error: &SendError) -> El {
    let t = &s.theme;
    let explanation = explain(error);
    let accent = if matches!(error, SendError::Cancelled) {
        t.text_muted
    } else {
        t.error
    };
    let mut card = col()
        .key("error-panel")
        .role("alert")
        .w(response_theme::ERROR_CARD_WIDTH)
        .gap(t.spacing.small)
        .padding(t.spacing.x_large)
        .radius(t.radii.large)
        .fill(t.surface)
        .border(1.0, t.border)
        .child(
            row()
                .gap(t.spacing.small)
                .center_y()
                .child(icon(s.kit.glyph.circle_x, response_theme::ERROR_ICON).color(accent))
                .child(
                    text(explanation.class)
                        .key("error-class")
                        .font(t.fonts.title)
                        .color(t.text),
                ),
        )
        .child(
            text(explanation.title)
                .key("error-title")
                .font(t.fonts.ui_medium)
                .color(t.text),
        )
        .child(
            text(explanation.hint)
                .key("error-hint")
                .font(t.fonts.ui)
                .color(t.text_muted)
                .wrap(),
        );
    if !explanation.detail.is_empty() {
        card = card.child(
            text(explanation.detail.clone())
                .key("error-detail")
                .font(t.fonts.mono)
                .color(t.text_faint)
                .wrap()
                .selectable(true),
        );
    }
    let details = details_text(&explanation);
    card = card.child(
        row()
            .gap(t.spacing.small)
            .child(action_button(
                s,
                "error-retry",
                "Retry",
                Some(CommandId::Retry),
                |s, tx| effects::dispatch(s, Action::Run(CommandId::Retry), tx),
            ))
            .child(action_button(
                s,
                "error-copy",
                "Copy details",
                None,
                move |s, tx| effects::dispatch(s, Action::CopyErrorDetails(details.clone()), tx),
            )),
    );
    col().key("error").grow(1.0).w_full().center().child(card)
}

fn action_button(
    s: &State,
    key: &str,
    label: &str,
    command: Option<CommandId>,
    press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let t = &s.theme;
    let mut button = row()
        .key(key)
        .role("button")
        .label(label)
        .h(response_theme::ERROR_BUTTON_HEIGHT)
        .px(t.spacing.medium)
        .gap(t.spacing.x_small)
        .center_y()
        .radius(t.radii.medium)
        .fill(t.surface)
        .border(1.0, t.border)
        .hover(t.hover)
        .focusable(true)
        .focus_ring(
            t.metrics.focus_ring_width,
            t.metrics.focus_ring_gap,
            t.focus_ring,
        )
        .child(
            text(label.to_string())
                .font(t.fonts.ui_medium)
                .color(t.text),
        )
        .on_press_tx(press);
    if let Some(id) = command {
        button = button.child(super::keycaps(t, id));
    }
    button
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_error_has_a_title_and_a_hint() {
        let errors = [
            SendError::InvalidUrl("x".into()),
            SendError::Dns("x".into()),
            SendError::Connect("x".into()),
            SendError::Tls("x".into()),
            SendError::Timeout,
            SendError::Cancelled,
            SendError::File {
                path: "p".into(),
                message: "m".into(),
            },
            SendError::Other("x".into()),
        ];
        for error in errors {
            let explanation = explain(&error);
            assert!(
                !explanation.class.is_empty()
                    && !explanation.title.is_empty()
                    && !explanation.hint.is_empty(),
                "{error:?}"
            );
        }
    }

    #[test]
    fn technical_detail_is_kept_for_the_trail() {
        assert_eq!(
            explain(&SendError::Dns("nope.test".into())).detail,
            "nope.test"
        );
        assert!(explain(&SendError::Timeout).detail.is_empty());
    }

    #[test]
    fn copied_details_name_the_class_the_hint_and_the_detail() {
        let copied = details_text(&explain(&SendError::Dns("nope.test".into())));
        assert!(copied.starts_with("DNS error: Could not find that host"));
        assert!(copied.contains("VPN"));
        assert!(copied.ends_with("nope.test"));
    }
}
