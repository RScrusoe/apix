use std::ops::Range;

use memchr::{memchr2, memchr3};

use crate::Token;
use crate::line_state::LineState;

const MAX_DEPTH: usize = 512;
const SPACES: &str = "                                                                ";

/// Re-indents JSON in one pass without building a value tree, so key order, number text and
/// string escapes survive byte for byte. Returns `None` for anything that is not strictly valid
/// JSON, and for strings containing raw newlines (the line index relies on strings being
/// single-line after formatting).
pub(crate) fn pretty_print(input: &str) -> Option<String> {
    let mut printer = Printer {
        input,
        out: String::with_capacity(input.len() + input.len() / 2 + 16),
        stack: Vec::new(),
        expect: Expect::TopValue,
    };
    printer.run()?;
    Some(printer.out)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Expect {
    TopValue,
    ObjectValue,
    ArrayItem,
    ArrayItemOrEnd,
    KeyOrEnd,
    Key,
    Colon,
    CommaOrEnd,
    Done,
}

struct Frame {
    is_object: bool,
    has_items: bool,
}

struct Printer<'a> {
    input: &'a str,
    out: String,
    stack: Vec<Frame>,
    expect: Expect,
}

impl Printer<'_> {
    fn run(&mut self) -> Option<()> {
        let bytes = self.input.as_bytes();
        let mut at = 0;
        while at < bytes.len() {
            match bytes[at] {
                b' ' | b'\t' | b'\n' | b'\r' => at += 1,
                b'"' => {
                    let end = string_end(bytes, at)?;
                    self.begin_item_or_value(true)?;
                    self.out.push_str(&self.input[at..end]);
                    self.expect = if matches!(self.expect, Expect::Key | Expect::KeyOrEnd) {
                        Expect::Colon
                    } else {
                        self.after_value()
                    };
                    at = end;
                }
                b'{' | b'[' => {
                    let is_object = bytes[at] == b'{';
                    self.begin_item_or_value(false)?;
                    if self.stack.len() >= MAX_DEPTH {
                        return None;
                    }
                    self.out.push(bytes[at] as char);
                    self.stack.push(Frame {
                        is_object,
                        has_items: false,
                    });
                    self.expect = if is_object {
                        Expect::KeyOrEnd
                    } else {
                        Expect::ArrayItemOrEnd
                    };
                    at += 1;
                }
                b'}' | b']' => {
                    self.close(bytes[at] == b'}')?;
                    at += 1;
                }
                b',' => {
                    if self.expect != Expect::CommaOrEnd {
                        return None;
                    }
                    let in_object = self.stack.last()?.is_object;
                    self.out.push(',');
                    self.expect = if in_object {
                        Expect::Key
                    } else {
                        Expect::ArrayItem
                    };
                    at += 1;
                }
                b':' => {
                    if self.expect != Expect::Colon {
                        return None;
                    }
                    self.out.push_str(": ");
                    self.expect = Expect::ObjectValue;
                    at += 1;
                }
                b'-' | b'0'..=b'9' => {
                    let end = number_end(bytes, at);
                    if !is_valid_number(&bytes[at..end]) {
                        return None;
                    }
                    self.scalar(at, end)?;
                    at = end;
                }
                b't' | b'f' | b'n' => {
                    let rest = &bytes[at..];
                    let len = [&b"true"[..], b"false", b"null"]
                        .iter()
                        .find(|literal| rest.starts_with(literal))?
                        .len();
                    self.scalar(at, at + len)?;
                    at += len;
                }
                _ => return None,
            }
        }
        (self.expect == Expect::Done).then_some(())
    }

    fn scalar(&mut self, start: usize, end: usize) -> Option<()> {
        self.begin_item_or_value(false)?;
        self.out.push_str(&self.input[start..end]);
        self.expect = self.after_value();
        Some(())
    }

    fn close(&mut self, is_object: bool) -> Option<()> {
        let allowed_here = matches!(
            (is_object, self.expect),
            (true, Expect::KeyOrEnd | Expect::CommaOrEnd)
                | (false, Expect::ArrayItemOrEnd | Expect::CommaOrEnd)
        );
        let frame = self.stack.pop()?;
        if !allowed_here || frame.is_object != is_object {
            return None;
        }
        if frame.has_items {
            self.newline_and_indent(self.stack.len());
        }
        self.out.push(if is_object { '}' } else { ']' });
        self.expect = self.after_value();
        Some(())
    }

    /// Positions the output for a key, array item or value, and validates the grammar slot.
    fn begin_item_or_value(&mut self, is_string: bool) -> Option<()> {
        match self.expect {
            Expect::TopValue | Expect::ObjectValue => {}
            Expect::KeyOrEnd | Expect::Key if !is_string => return None,
            Expect::ArrayItem | Expect::ArrayItemOrEnd | Expect::KeyOrEnd | Expect::Key => {
                self.stack.last_mut()?.has_items = true;
                self.newline_and_indent(self.stack.len());
            }
            Expect::Colon | Expect::CommaOrEnd | Expect::Done => return None,
        }
        Some(())
    }

    fn after_value(&self) -> Expect {
        if self.stack.is_empty() {
            Expect::Done
        } else {
            Expect::CommaOrEnd
        }
    }

    fn newline_and_indent(&mut self, depth: usize) {
        self.out.push('\n');
        let mut remaining = depth * 2;
        while remaining > 0 {
            let chunk = remaining.min(SPACES.len());
            self.out.push_str(&SPACES[..chunk]);
            remaining -= chunk;
        }
    }
}

/// Index just past the closing quote of the string starting at `start`.
fn string_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut at = start + 1;
    loop {
        let found = at + memchr3(b'"', b'\\', b'\n', &bytes[at..])?;
        match bytes[found] {
            b'"' => return Some(found + 1),
            b'\\' => match *bytes.get(found + 1)? {
                b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => at = found + 2,
                b'u' => {
                    let digits = bytes.get(found + 2..found + 6)?;
                    if !digits.iter().all(u8::is_ascii_hexdigit) {
                        return None;
                    }
                    at = found + 6;
                }
                _ => return None,
            },
            _ => return None,
        }
    }
}

fn number_end(bytes: &[u8], start: usize) -> usize {
    let run = bytes[start..]
        .iter()
        .take_while(|byte| matches!(byte, b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E'))
        .count();
    start + run
}

fn is_valid_number(text: &[u8]) -> bool {
    let digits = |from: usize| {
        text[from..]
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count()
    };
    let mut at = usize::from(text.first() == Some(&b'-'));
    match text.get(at) {
        Some(b'0') => at += 1,
        Some(b'1'..=b'9') => at += digits(at),
        _ => return false,
    }
    if text.get(at) == Some(&b'.') {
        let fraction = digits(at + 1);
        if fraction == 0 {
            return false;
        }
        at += 1 + fraction;
    }
    if matches!(text.get(at), Some(b'e' | b'E')) {
        at += 1;
        if matches!(text.get(at), Some(b'+' | b'-')) {
            at += 1;
        }
        let exponent = digits(at);
        if exponent == 0 {
            return false;
        }
        at += exponent;
    }
    at == text.len()
}

/// Tolerant per-line lexer: works on invalid JSON too, and carries an unterminated string over
/// to the next line. Returns the state at the end of the line.
pub(crate) fn lex_line(
    line: &str,
    start: LineState,
    emit: &mut impl FnMut(Range<usize>, Token),
) -> LineState {
    let bytes = line.as_bytes();
    let mut at = 0;
    if start == LineState::JsonString {
        match closing_quote(bytes, 0) {
            Some(end) => {
                emit(0..end, string_or_key(bytes, end));
                at = end;
            }
            None => {
                if !bytes.is_empty() {
                    emit(0..bytes.len(), Token::String);
                }
                return LineState::JsonString;
            }
        }
    }
    while at < bytes.len() {
        let byte = bytes[at];
        let (end, token) = match byte {
            b' ' | b'\t' | b'\r' => (
                run(bytes, at, |b| matches!(b, b' ' | b'\t' | b'\r')),
                Token::Plain,
            ),
            b'{' | b'}' | b'[' | b']' | b',' | b':' => (at + 1, Token::Punct),
            b'"' => match closing_quote(bytes, at + 1) {
                Some(end) => (end, string_or_key(bytes, end)),
                None => {
                    emit(at..bytes.len(), Token::String);
                    return LineState::JsonString;
                }
            },
            b'-' | b'+' | b'.' | b'0'..=b'9' => (
                run(bytes, at, |b| {
                    matches!(b, b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E')
                }),
                Token::Number,
            ),
            _ if byte.is_ascii_alphabetic() => {
                let end = run(bytes, at, |b| {
                    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$')
                });
                let token = if matches!(&bytes[at..end], b"true" | b"false" | b"null") {
                    Token::Literal
                } else {
                    Token::Error
                };
                (end, token)
            }
            _ => (run(bytes, at, is_unclassified), Token::Error),
        };
        emit(at..end, token);
        at = end;
    }
    LineState::Normal
}

fn run(bytes: &[u8], start: usize, belongs: impl Fn(u8) -> bool) -> usize {
    start
        + bytes[start..]
            .iter()
            .take_while(|&&byte| belongs(byte))
            .count()
}

fn is_unclassified(byte: u8) -> bool {
    !(byte.is_ascii_alphanumeric()
        || matches!(
            byte,
            b' ' | b'\t'
                | b'\r'
                | b'{'
                | b'}'
                | b'['
                | b']'
                | b','
                | b':'
                | b'"'
                | b'-'
                | b'+'
                | b'.'
        ))
}

/// Index just past the closing quote, searching from inside the string.
fn closing_quote(bytes: &[u8], from: usize) -> Option<usize> {
    let mut at = from;
    loop {
        let found = at + memchr2(b'"', b'\\', bytes.get(at..)?)?;
        if bytes[found] == b'"' {
            return Some(found + 1);
        }
        at = found + 2;
    }
}

fn string_or_key(bytes: &[u8], end: usize) -> Token {
    let next = bytes[end..]
        .iter()
        .find(|byte| !matches!(byte, b' ' | b'\t' | b'\r'));
    if next == Some(&b':') {
        Token::Key
    } else {
        Token::String
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pretty(input: &str) -> String {
        pretty_print(input).unwrap_or_else(|| panic!("should format: {input}"))
    }

    #[test]
    fn formats_nested_structures() {
        assert_eq!(
            pretty(r#"{"a":1,"b":[true,null,{"c":"d"}],"e":{}}"#),
            "{\n  \"a\": 1,\n  \"b\": [\n    true,\n    null,\n    {\n      \"c\": \"d\"\n    }\n  ],\n  \"e\": {}\n}"
        );
    }

    #[test]
    fn empty_containers_stay_compact() {
        assert_eq!(pretty("{}"), "{}");
        assert_eq!(pretty("[]"), "[]");
        assert_eq!(pretty("[ { } , [ ] ]"), "[\n  {},\n  []\n]");
    }

    #[test]
    fn top_level_scalars() {
        assert_eq!(pretty("  42 "), "42");
        assert_eq!(pretty("\"x\""), "\"x\"");
        assert_eq!(pretty("null"), "null");
    }

    #[test]
    fn preserves_key_order_duplicates_and_escapes() {
        let input = r#"{"z":1,"a":2,"z":3,"s":"tab\t\"q\" \u00e9 \/ \\ é 日本"}"#;
        let out = pretty(input);
        assert_eq!(
            out,
            "{\n  \"z\": 1,\n  \"a\": 2,\n  \"z\": 3,\n  \"s\": \"tab\\t\\\"q\\\" \\u00e9 \\/ \\\\ é 日本\"\n}"
        );
    }

    #[test]
    fn preserves_exact_number_text() {
        let out = pretty("[12345678901234567890123,1.0,-0.0,1E+10,2e-3,0.10]");
        for number in [
            "12345678901234567890123",
            "1.0",
            "-0.0",
            "1E+10",
            "2e-3",
            "0.10",
        ] {
            assert!(out.contains(number), "{number} in {out}");
        }
    }

    #[test]
    fn already_pretty_input_is_idempotent() {
        let once = pretty(r#"{"a":[1,2,{"b":[]}],"c":"x y"}"#);
        assert_eq!(pretty(&once), once);
        let messy = "{\r\n\t\"a\" :\r\n [ 1 ,\n 2 ]\n}";
        assert_eq!(pretty(messy), "{\n  \"a\": [\n    1,\n    2\n  ]\n}");
    }

    #[test]
    fn whitespace_inside_strings_is_kept() {
        assert_eq!(pretty(r#"[" a  b "]"#), "[\n  \" a  b \"\n]");
    }

    #[test]
    fn rejects_invalid_json() {
        for input in [
            "",
            "   ",
            "{",
            "[1,]",
            "{\"a\":1,}",
            "{\"a\" 1}",
            "{1:2}",
            "[1 2]",
            "01",
            "1.",
            "-",
            "1e",
            "tru",
            "truex",
            "{\"a\":1}}",
            "[1] [2]",
            "\"abc",
            "\"a\nb\"",
            "\"\\x\"",
            "\"\\u12G4\"",
            "}",
            "[}",
            "{]",
            ",",
            "{\"a\":}",
            "nul",
            "[\"a\":1]",
            "{\"a\",1}",
        ] {
            assert!(pretty_print(input).is_none(), "should reject {input:?}");
        }
    }

    #[test]
    fn rejects_excessive_nesting() {
        let deep = "[".repeat(MAX_DEPTH + 1) + &"]".repeat(MAX_DEPTH + 1);
        assert!(pretty_print(&deep).is_none());
        let ok = "[".repeat(MAX_DEPTH) + &"]".repeat(MAX_DEPTH);
        assert!(pretty_print(&ok).is_some());
    }

    fn lex(line: &str, state: LineState) -> (Vec<(String, Token)>, LineState) {
        let mut spans = Vec::new();
        let end = lex_line(line, state, &mut |range, token| {
            spans.push((line[range].to_string(), token))
        });
        (spans, end)
    }

    #[test]
    fn lexes_key_value_line() {
        let (spans, end) = lex(
            "  \"a\": [1, -2.5e3, true, null, \"s\"],",
            LineState::Normal,
        );
        let tokens: Vec<Token> = spans.iter().map(|(_, token)| *token).collect();
        assert_eq!(spans[1], ("\"a\"".to_string(), Token::Key));
        assert!(tokens.contains(&Token::Number));
        assert_eq!(
            spans
                .iter()
                .filter(|(_, token)| *token == Token::Literal)
                .count(),
            2
        );
        assert_eq!(spans.last().unwrap(), &(",".to_string(), Token::Punct));
        assert_eq!(end, LineState::Normal);
    }

    #[test]
    fn unterminated_string_carries_over() {
        let (spans, end) = lex("{\"a\": \"abc", LineState::Normal);
        assert_eq!(spans.last().unwrap(), &("\"abc".to_string(), Token::String));
        assert_eq!(end, LineState::JsonString);
        let (spans, end) = lex("def\", \"k\": 1", LineState::JsonString);
        assert_eq!(spans[0], ("def\"".to_string(), Token::String));
        assert_eq!(end, LineState::Normal);
        let (_, end) = lex("still inside", LineState::JsonString);
        assert_eq!(end, LineState::JsonString);
    }

    #[test]
    fn quoted_digits_are_one_string_token() {
        let (spans, _) = lex(r#"{"id":"1042","list":["7","8"]}"#, LineState::Normal);
        let strings: Vec<&str> = spans
            .iter()
            .filter(|(_, token)| *token == Token::String)
            .map(|(text, _)| text.as_str())
            .collect();
        assert_eq!(strings, ["\"1042\"", "\"7\"", "\"8\""], "{spans:?}");
    }

    #[test]
    fn unknown_text_is_error_token() {
        let (spans, _) = lex("hello é!", LineState::Normal);
        assert_eq!(spans[0], ("hello".to_string(), Token::Error));
        assert!(
            spans
                .iter()
                .any(|(text, token)| text.contains('é') && *token == Token::Error)
        );
    }
}
