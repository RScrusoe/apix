//! Response headers as a two-column table.

use std::borrow::Cow;

use rune::{El, col, row, text};

use crate::state::State;
use crate::theme::request_editor;

/// Longest cell text handed to the shaper. A server can send a header value of megabytes (a
/// data URL, a signed token, a misbehaving proxy) and text is shaped in full before any
/// clipping, so the cap is what keeps a pathological response from stalling the UI. Real
/// headers stay far below it.
pub(crate) const MAX_CELL_CHARS: usize = 8_192;

/// `text` cut to `max_chars` chars with a "… N more" suffix. The cut falls on a char boundary
/// and the text is returned untouched when it already fits.
pub(crate) fn capped(text: &str, max_chars: usize) -> Cow<'_, str> {
    let Some((at, _)) = text.char_indices().nth(max_chars) else {
        return Cow::Borrowed(text);
    };
    let remaining = text[at..].chars().count();
    Cow::Owned(format!("{}… {remaining} more", &text[..at]))
}

pub fn view(s: &State, headers: &[(String, String)]) -> El {
    let t = &s.theme;
    let rows = headers
        .iter()
        .enumerate()
        .map(|(i, (name, value))| {
            let mut value_text = text(capped(value, MAX_CELL_CHARS).into_owned())
                .font(t.fonts.mono)
                .color(t.text)
                .grow(1.0)
                .selectable(true);
            if s.wrap {
                value_text = value_text.wrap().wrap_anywhere();
            }
            row()
                .key(format!("header-{i}"))
                .w_full()
                .gap(t.spacing.large)
                .py(t.spacing.x_small)
                .items_start()
                .child(
                    text(capped(name, MAX_CELL_CHARS).into_owned())
                        .font(t.fonts.mono)
                        .color(t.syntax.key)
                        .w(request_editor::RESPONSE_HEADER_NAME_WIDTH)
                        .wrap()
                        .wrap_anywhere()
                        .selectable(true),
                )
                .child(value_text)
        })
        .collect::<Vec<_>>();
    col()
        .key("headers")
        .grow(1.0)
        .min_h(0.0)
        .w_full()
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .px(t.spacing.large)
        .py(t.spacing.small)
        .children(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_text_is_borrowed_untouched() {
        assert_eq!(
            capped("content-type", MAX_CELL_CHARS).as_ref(),
            "content-type"
        );
    }

    #[test]
    fn text_at_the_cap_is_untouched() {
        let exact = "x".repeat(MAX_CELL_CHARS);
        assert_eq!(capped(&exact, MAX_CELL_CHARS).as_ref(), exact);
    }

    #[test]
    fn long_text_is_cut_with_the_remaining_count() {
        let long = "x".repeat(MAX_CELL_CHARS + 25);
        assert_eq!(
            capped(&long, MAX_CELL_CHARS).as_ref(),
            format!("{}… 25 more", "x".repeat(MAX_CELL_CHARS))
        );
    }

    #[test]
    fn the_cut_lands_on_a_char_boundary_and_counts_chars() {
        let text = "aé日😀z";
        assert_eq!(capped(text, 3).as_ref(), "aé日… 2 more");
        assert_eq!(capped(text, 4).as_ref(), "aé日😀… 1 more");
        assert_eq!(capped(text, 5).as_ref(), text);
    }

    #[test]
    fn a_zero_cap_keeps_only_the_suffix() {
        assert_eq!(capped("abc", 0).as_ref(), "… 3 more");
    }
}
