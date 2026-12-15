//! macOS-style Option navigation for text fields. Rune's built-in word moves treat a URL as one
//! long word, so Option+Left jumps straight to the start instead of stepping over `/`, `.` and
//! `?`. These boundaries follow the URL's own punctuation as well as ordinary words.

use rune::{Key, KeyEvent, TextEdit};

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn boundary_after(text: &str, at: usize) -> usize {
    text[at..]
        .char_indices()
        .nth(1)
        .map_or(text.len(), |(offset, _)| at + offset)
}

fn boundary_before(text: &str, at: usize) -> usize {
    text[..at]
        .char_indices()
        .next_back()
        .map_or(0, |(offset, _)| offset)
}

fn char_at(text: &str, at: usize) -> Option<char> {
    text[at..].chars().next()
}

/// Byte offset one word (or one punctuation mark) to the right of `caret`.
pub fn word_right(text: &str, caret: usize) -> usize {
    let mut at = caret.min(text.len());
    while char_at(text, at).is_some_and(char::is_whitespace) {
        at = boundary_after(text, at);
    }
    let Some(c) = char_at(text, at) else {
        return at;
    };
    if !is_word(c) {
        return boundary_after(text, at);
    }
    at = boundary_after(text, at);
    while char_at(text, at).is_some_and(is_word) {
        at = boundary_after(text, at);
    }
    at
}

/// Byte offset one word (or one punctuation mark) to the left of `caret`.
pub fn word_left(text: &str, caret: usize) -> usize {
    let mut at = caret.min(text.len());
    while boundary_before(text, at) < at
        && char_at(text, boundary_before(text, at)).is_some_and(char::is_whitespace)
    {
        at = boundary_before(text, at);
    }
    let Some(before) = char_at(text, boundary_before(text, at)).filter(|_| at > 0) else {
        return at;
    };
    if !is_word(before) {
        return boundary_before(text, at);
    }
    while at > 0 && char_at(text, boundary_before(text, at)).is_some_and(is_word) {
        at = boundary_before(text, at);
    }
    at
}

/// Handles Option+arrows and Option+delete in a focused field. Returns true when the key was
/// consumed; every other key is left to Rune's editor and the app's command registry.
pub fn handle(edit: &mut TextEdit, ev: &KeyEvent) -> bool {
    if !ev.mods.alt || ev.mods.cmd || ev.mods.ctrl || ev.mods.logo {
        return false;
    }
    let (anchor, focus) = edit.range();
    let to = match (&ev.key, ev.mods.shift) {
        (Key::Left, _) => word_left(&edit.text, focus),
        (Key::Right, _) => word_right(&edit.text, focus),
        (Key::Backspace, false) => {
            if anchor == focus {
                let from = word_left(&edit.text, focus);
                edit.set_selection(from, focus);
            }
            edit.insert("");
            return true;
        }
        (Key::Delete, false) => {
            if anchor == focus {
                let to = word_right(&edit.text, focus);
                edit.set_selection(focus, to);
            }
            edit.insert("");
            return true;
        }
        _ => return false,
    };
    if ev.mods.shift {
        edit.set_selection(anchor, to);
    } else {
        edit.set_caret(to);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "https://x.io/a/b?q=phone1";

    #[test]
    fn right_steps_over_scheme_host_path_and_query_punctuation() {
        let mut at = 0;
        let mut stops = Vec::new();
        while at < URL.len() {
            at = word_right(URL, at);
            if at < URL.len() {
                stops.push(&URL[..at]);
            }
        }
        assert_eq!(
            stops,
            [
                "https",
                "https:",
                "https:/",
                "https://",
                "https://x",
                "https://x.",
                "https://x.io",
                "https://x.io/",
                "https://x.io/a",
                "https://x.io/a/",
                "https://x.io/a/b",
                "https://x.io/a/b?",
                "https://x.io/a/b?q",
                "https://x.io/a/b?q=",
            ]
        );
    }

    #[test]
    fn left_is_the_inverse_of_right() {
        let mut at = URL.len();
        for stop in [
            "https://x.io/a/b?q=",
            "https://x.io/a/b?q",
            "https://x.io/a/b?",
            "https://x.io/a/b",
            "https://x.io/a/",
            "https://x.io/a",
            "https://x.io/",
            "https://x.io",
            "https://x.",
            "https://x",
            "https://",
            "https:/",
            "https:",
            "https",
            "",
        ] {
            at = word_left(URL, at);
            assert_eq!(&URL[..at], stop);
        }
    }

    #[test]
    fn unicode_characters_are_never_split() {
        let text = "héllo—世界/x";
        let mut at = 0;
        while at < text.len() {
            at = word_right(text, at);
            assert!(text.is_char_boundary(at));
        }
    }

    #[test]
    fn option_left_moves_the_caret_by_a_word() {
        let mut edit = TextEdit::new("https://x.io/a");
        let ev = KeyEvent {
            key: Key::Left,
            mods: rune::Mods {
                alt: true,
                ..rune::Mods::default()
            },
        };
        assert!(handle(&mut edit, &ev));
        assert_eq!(edit.range(), (13, 13), "steps before /a");
    }

    #[test]
    fn option_right_with_shift_extends_the_selection() {
        let mut edit = TextEdit::new("a.b");
        edit.set_caret(0);
        let ev = KeyEvent {
            key: Key::Right,
            mods: rune::Mods {
                alt: true,
                shift: true,
                ..rune::Mods::default()
            },
        };
        assert!(handle(&mut edit, &ev));
        assert_eq!(edit.range(), (0, 1));
    }

    #[test]
    fn plain_arrows_are_left_to_the_editor() {
        let mut edit = TextEdit::new("a.b");
        edit.set_caret(0);
        assert!(!handle(&mut edit, &KeyEvent::from(Key::Left)));
    }

    #[test]
    fn boundaries_at_the_edges_are_stable() {
        assert_eq!(word_right("", 0), 0);
        assert_eq!(word_left("", 0), 0);
        assert_eq!(word_right("abc", 3), 3);
        assert_eq!(word_left("abc", 0), 0);
        assert_eq!(word_right("abc", 99), 3, "a caret past the end is clamped");
        assert_eq!(word_left("abc", 99), 0);
    }

    #[test]
    fn whitespace_runs_are_skipped_as_one_gap() {
        let text = "one   two";
        assert_eq!(word_right(text, 0), 3);
        assert_eq!(word_right(text, 3), 9);
        assert_eq!(word_left(text, 9), 6);
        assert_eq!(
            word_left(text, 6),
            0,
            "from a word start, the previous word"
        );
    }

    #[test]
    fn punctuation_steps_one_mark_at_a_time() {
        let text = "a::b";
        assert_eq!(word_right(text, 0), 1);
        assert_eq!(word_right(text, 1), 2);
        assert_eq!(word_right(text, 2), 3);
        assert_eq!(word_left(text, 4), 3);
        assert_eq!(word_left(text, 3), 2);
    }

    #[test]
    fn underscores_are_word_characters() {
        let text = "user_name other";
        assert_eq!(word_right(text, 0), 9);
        assert_eq!(word_left(text, 9), 0);
    }

    #[test]
    fn option_delete_removes_backwards_and_forwards_by_word() {
        let mut edit = TextEdit::new("one two three");
        edit.set_caret(7);
        let backspace = KeyEvent {
            key: Key::Backspace,
            mods: rune::Mods {
                alt: true,
                ..rune::Mods::default()
            },
        };
        assert!(handle(&mut edit, &backspace));
        assert_eq!(edit.text, "one  three");
        let delete = KeyEvent {
            key: Key::Delete,
            mods: rune::Mods {
                alt: true,
                ..rune::Mods::default()
            },
        };
        assert!(handle(&mut edit, &delete));
        assert_eq!(edit.text, "one ");
    }

    #[test]
    fn plain_and_cmd_modified_keys_are_not_consumed() {
        let mut edit = TextEdit::new("a b");
        edit.set_caret(3);
        for ev in [
            KeyEvent::from(Key::Backspace),
            KeyEvent {
                key: Key::Left,
                mods: rune::Mods {
                    alt: true,
                    cmd: true,
                    ..rune::Mods::default()
                },
            },
            KeyEvent {
                key: Key::Left,
                mods: rune::Mods {
                    alt: true,
                    ctrl: true,
                    ..rune::Mods::default()
                },
            },
        ] {
            assert!(!handle(&mut edit, &ev));
        }
        assert_eq!(edit.text, "a b");
    }
}
