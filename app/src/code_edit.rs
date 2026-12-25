//! Code-editor keys for the raw request body: what a plain text area lacks (a real newline on
//! Return, indentation, bracket pairs) while the chorded shortcuts stay with Rune and the
//! command registry.
//!
//! Rune treats Return in a multi-line paragraph field as submit, so the body editor must insert
//! the newline itself before Rune's editor sees the key.

use rune::{Key, KeyEvent, TextEdit};

/// One level of indentation: two spaces, as the JSON body is formatted.
pub const INDENT: &str = "  ";

/// The closing character an opening one pairs with.
fn closing_of(open: char) -> Option<char> {
    match open {
        '{' => Some('}'),
        '[' => Some(']'),
        '(' => Some(')'),
        '"' => Some('"'),
        _ => None,
    }
}

fn is_closing(c: char) -> bool {
    matches!(c, '}' | ']' | ')' | '"')
}

/// The leading whitespace of the line the caret is on.
fn line_indent(edit: &TextEdit, caret: usize) -> String {
    let line = edit.line_of_byte(caret);
    let range = edit.line_range(line);
    edit.text[range]
        .chars()
        .take_while(|c| matches!(c, ' ' | '\t'))
        .collect()
}

/// Handles the plain keys that edit the body like a code editor. Returns whether the key was
/// consumed; every chord with Command, Control or Option is left to Rune and the app's commands.
pub fn handle(edit: &mut TextEdit, ev: &KeyEvent) -> bool {
    if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.logo {
        return false;
    }
    match &ev.key {
        Key::Enter => {
            enter(edit);
            true
        }
        Key::Tab => {
            indent(edit, ev.mods.shift);
            true
        }
        Key::Text(text) => typing(edit, text),
        Key::Backspace => backspace_pair(edit),
        _ => false,
    }
}

/// A line break carrying the current line's indentation; between an empty bracket pair it
/// opens an indented block and leaves the caret on the middle line.
fn enter(edit: &mut TextEdit) {
    let (anchor, focus) = edit.range();
    let indent = line_indent(edit, anchor.min(focus));
    let opened = anchor == focus
        && edit.text[..anchor]
            .chars()
            .next_back()
            .and_then(closing_of)
            .is_some_and(|closer| edit.text[focus..].starts_with(closer));
    if opened {
        let inner = format!("\n{indent}{INDENT}");
        edit.insert(&format!("{inner}\n{indent}"));
        let caret = anchor + inner.len();
        edit.set_caret(caret);
    } else {
        edit.insert(&format!("\n{indent}"));
    }
}

/// Types one character, closing a bracket or quote pair around it and stepping over a closer
/// that is already there.
fn typing(edit: &mut TextEdit, text: &str) -> bool {
    let mut chars = text.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return false;
    };
    let (anchor, focus) = edit.range();
    if anchor == focus && is_closing(c) && edit.text[focus..].starts_with(c) {
        edit.set_caret(focus + c.len_utf8());
        return true;
    }
    let Some(closer) = closing_of(c) else {
        return false;
    };
    if anchor != focus {
        let selected = edit.selected().to_owned();
        edit.insert(&format!("{c}{selected}{closer}"));
        edit.set_selection(
            anchor + c.len_utf8(),
            anchor + c.len_utf8() + selected.len(),
        );
        return true;
    }
    edit.insert(&format!("{c}{closer}"));
    edit.set_caret(anchor + c.len_utf8());
    true
}

/// Backspace inside an empty pair removes both halves, as a code editor does.
fn backspace_pair(edit: &mut TextEdit) -> bool {
    let (anchor, focus) = edit.range();
    if anchor != focus || anchor == 0 || anchor >= edit.text.len() {
        return false;
    }
    let before = edit.text[..anchor].chars().next_back().unwrap_or_default();
    let after = edit.text[anchor..].chars().next().unwrap_or_default();
    if closing_of(before) != Some(after) {
        return false;
    }
    edit.set_selection(anchor - before.len_utf8(), anchor + after.len_utf8());
    edit.insert("");
    true
}

/// Tab adds two spaces (or indents every selected line); Shift-Tab removes up to two.
fn indent(edit: &mut TextEdit, outdent: bool) {
    let (anchor, focus) = edit.range();
    if anchor == focus {
        if !outdent {
            edit.insert(INDENT);
            return;
        }
        let line_start = edit.line_range(edit.line_of_byte(anchor)).start;
        let spaces = edit.text[line_start..anchor]
            .chars()
            .rev()
            .take_while(|c| *c == ' ')
            .count()
            .min(INDENT.len());
        if spaces > 0 {
            edit.set_selection(anchor - spaces, anchor);
            edit.insert("");
        }
        return;
    }
    let first = edit.line_of_byte(anchor);
    let mut last = edit.line_of_byte(focus);
    // A selection ending exactly at a line start does not include that line.
    if focus > anchor && focus == edit.line_range(last).start {
        last = last.saturating_sub(1).max(first);
    }
    let start = edit.line_range(first).start;
    let end = edit.line_range(last).end;
    let block = edit.text[start..end].to_owned();
    let mut changed = String::with_capacity(block.len() + INDENT.len());
    for (i, line) in block.split('\n').enumerate() {
        if i > 0 {
            changed.push('\n');
        }
        if outdent {
            let strip = line
                .chars()
                .take_while(|c| *c == ' ')
                .count()
                .min(INDENT.len());
            changed.push_str(&line[strip..]);
        } else if line.is_empty() {
            continue;
        } else {
            changed.push_str(INDENT);
            changed.push_str(line);
        }
    }
    edit.set_selection(start, end);
    edit.insert(&changed);
    edit.set_selection(start, start + changed.len());
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Key, KeyEvent, Mods, TextEdit};

    fn press(edit: &mut TextEdit, key: Key, mods: Mods) -> bool {
        handle(edit, &KeyEvent { key, mods })
    }

    fn type_char(edit: &mut TextEdit, c: char) -> bool {
        press(edit, Key::Text(c.to_string()), Mods::default())
    }

    #[test]
    fn enter_inserts_a_newline_keeping_the_current_line_indent() {
        let mut edit = TextEdit::new("{\n  \"a\": 1");
        edit.set_caret(edit.text.len());
        assert!(press(&mut edit, Key::Enter, Mods::default()));
        assert_eq!(edit.text, "{\n  \"a\": 1\n  ");
        assert_eq!(edit.range(), (13, 13), "the caret is after the indent");
    }

    #[test]
    fn enter_between_an_empty_pair_opens_an_indented_block() {
        let mut edit = TextEdit::new("{}");
        edit.set_caret(1);
        assert!(press(&mut edit, Key::Enter, Mods::default()));
        assert_eq!(edit.text, "{\n  \n}");
        assert_eq!(edit.range(), (4, 4), "the caret is on the inner line");
    }

    #[test]
    fn enter_between_brackets_inside_an_indented_line_keeps_the_base_indent() {
        let mut edit = TextEdit::new("  []");
        edit.set_caret(3);
        assert!(press(&mut edit, Key::Enter, Mods::default()));
        assert_eq!(edit.text, "  [\n    \n  ]");
    }

    #[test]
    fn enter_replaces_a_selection() {
        let mut edit = TextEdit::new("abcdef");
        edit.set_selection(2, 5);
        assert!(press(&mut edit, Key::Enter, Mods::default()));
        assert_eq!(edit.text, "ab\nf");
    }

    #[test]
    fn cmd_enter_is_left_to_the_send_command() {
        let mut edit = TextEdit::new("{}");
        edit.set_caret(1);
        assert!(!press(
            &mut edit,
            Key::Enter,
            Mods {
                cmd: true,
                logo: true,
                ..Mods::default()
            }
        ));
        assert_eq!(edit.text, "{}", "cmd+enter never edits the body");
    }

    #[test]
    fn tab_inserts_two_spaces_and_shift_tab_removes_them() {
        let mut edit = TextEdit::new("a");
        edit.set_caret(1);
        assert!(press(&mut edit, Key::Tab, Mods::default()));
        assert_eq!(edit.text, "a  ");
        assert!(press(
            &mut edit,
            Key::Tab,
            Mods {
                shift: true,
                ..Mods::default()
            }
        ));
        assert_eq!(edit.text, "a");
    }

    #[test]
    fn tab_indents_every_selected_line_and_shift_tab_outdents_it() {
        let mut edit = TextEdit::new("one\ntwo\nthree");
        edit.set_selection(0, 8);
        assert!(press(&mut edit, Key::Tab, Mods::default()));
        assert_eq!(edit.text, "  one\n  two\nthree");
        assert!(press(
            &mut edit,
            Key::Tab,
            Mods {
                shift: true,
                ..Mods::default()
            }
        ));
        assert_eq!(edit.text, "one\ntwo\nthree");
    }

    #[test]
    fn typing_an_opener_inserts_its_pair_with_the_caret_inside() {
        let mut edit = TextEdit::new("");
        assert!(type_char(&mut edit, '{'));
        assert_eq!(edit.text, "{}");
        assert_eq!(edit.range(), (1, 1));
        assert!(type_char(&mut edit, '"'));
        assert_eq!(edit.text, "{\"\"}");
        assert_eq!(edit.range(), (2, 2));
    }

    #[test]
    fn typing_a_closer_steps_over_the_inserted_one() {
        let mut edit = TextEdit::new("");
        type_char(&mut edit, '[');
        assert!(type_char(&mut edit, ']'));
        assert_eq!(edit.text, "[]", "no second closing bracket");
        assert_eq!(edit.range(), (2, 2));
    }

    #[test]
    fn backspace_between_a_pair_removes_both_halves() {
        let mut edit = TextEdit::new("");
        type_char(&mut edit, '(');
        assert!(press(&mut edit, Key::Backspace, Mods::default()));
        assert_eq!(edit.text, "");
    }

    #[test]
    fn an_opener_wraps_a_selection() {
        let mut edit = TextEdit::new("value");
        edit.set_selection(0, 5);
        assert!(type_char(&mut edit, '"'));
        assert_eq!(edit.text, "\"value\"");
        assert_eq!(edit.range(), (1, 6), "the wrapped text stays selected");
    }

    #[test]
    fn a_closer_after_text_is_typed_normally() {
        let mut edit = TextEdit::new("x");
        edit.set_caret(1);
        assert!(!type_char(&mut edit, '}'));
    }
}
