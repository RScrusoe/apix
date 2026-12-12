//! A failed send, explained in plain words.

use apix_http::SendError;
use rune::{El, col, text};

use crate::state::State;
use crate::theme::{font, radius, space};

pub struct Explanation {
    pub title: &'static str,
    pub hint: &'static str,
    pub detail: String,
}

pub fn explain(error: &SendError) -> Explanation {
    let (title, hint, detail) = match error {
        SendError::InvalidUrl(url) => (
            "That URL does not look right",
            "Check the address for typos, and include the scheme, like https://.",
            url.clone(),
        ),
        SendError::Dns(host) => (
            "Could not find that host",
            "Check the spelling, and that you are online or on the right VPN.",
            host.clone(),
        ),
        SendError::Connect(message) => (
            "Could not connect",
            "The server refused or did not answer. Check the port and that it is running.",
            message.clone(),
        ),
        SendError::Tls(message) => (
            "The secure connection failed",
            "The certificate may be invalid or expired, or the server may not speak HTTPS.",
            message.clone(),
        ),
        SendError::Timeout => (
            "The request timed out",
            "The server took too long to answer. Try again, or check that it is healthy.",
            String::new(),
        ),
        SendError::Cancelled => (
            "Request cancelled",
            "Press ⌘↵ to send it again.",
            String::new(),
        ),
        SendError::File { path, message } => (
            "Could not read a file",
            "Check that the file exists and can be opened.",
            format!("{path}: {message}"),
        ),
        SendError::Other(message) => (
            "Something went wrong",
            "Try again in a moment.",
            message.clone(),
        ),
    };
    Explanation {
        title,
        hint,
        detail,
    }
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
        .w(440.0)
        .gap(space::SM)
        .padding(space::XL)
        .radius(radius::LG)
        .fill(t.surface)
        .border(1.0, t.border)
        .child(
            text(explanation.title)
                .key("error-title")
                .font(font::TITLE)
                .color(accent),
        )
        .child(
            text(explanation.hint)
                .key("error-hint")
                .font(font::UI)
                .color(t.text_muted)
                .wrap(),
        );
    if !explanation.detail.is_empty() {
        card = card.child(
            text(explanation.detail)
                .key("error-detail")
                .font(font::MONO)
                .color(t.text_faint)
                .wrap(),
        );
    }
    col().key("error").grow(1.0).w_full().center().child(card)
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
                !explanation.title.is_empty() && !explanation.hint.is_empty(),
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
}
