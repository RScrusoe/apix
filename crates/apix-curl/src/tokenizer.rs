use std::iter::Peekable;
use std::str::Chars;

use crate::ParseError;

type Input<'a> = Peekable<Chars<'a>>;

/// Removes what people paste around a command: markdown fences and a `$ ` prompt.
pub fn strip_wrappers(input: &str) -> &str {
    let mut text = input.trim();
    if let Some(after_fence) = text.strip_prefix("```") {
        text = after_fence.split_once('\n').map_or("", |(_, rest)| rest);
    }
    if let Some(before_fence) = text.trim_end().strip_suffix("```") {
        text = before_fence;
    }
    let text = text.trim();
    text.strip_prefix("$ ").map_or(text, str::trim_start)
}

/// Splits a shell command into words, stopping at the first pipe, `&&`, `;` or `&`.
pub fn tokenize(input: &str) -> Result<Vec<String>, ParseError> {
    let mut chars = strip_wrappers(input).chars().peekable();
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_token = false;

    while let Some(ch) = chars.next() {
        match ch {
            ' ' | '\t' | '\n' | '\r' => flush(&mut tokens, &mut current, &mut in_token),
            '|' | ';' | '&' => break,
            '#' if !in_token => skip_line(&mut chars),
            '\\' => {
                if !skip_line_break(&mut chars) {
                    current.push(chars.next().unwrap_or('\\'));
                    in_token = true;
                }
            }
            // Windows cmd and PowerShell line continuations; literal anywhere else.
            '^' | '`' => {
                if !skip_line_break(&mut chars) {
                    current.push(ch);
                    in_token = true;
                }
            }
            '\'' => {
                read_single_quoted(&mut chars, &mut current)?;
                in_token = true;
            }
            '"' => {
                read_double_quoted(&mut chars, &mut current)?;
                in_token = true;
            }
            '$' if chars.peek() == Some(&'\'') => {
                chars.next();
                read_ansi_c_quoted(&mut chars, &mut current)?;
                in_token = true;
            }
            _ => {
                current.push(ch);
                in_token = true;
            }
        }
    }
    flush(&mut tokens, &mut current, &mut in_token);
    Ok(tokens)
}

fn flush(tokens: &mut Vec<String>, current: &mut String, in_token: &mut bool) {
    if *in_token {
        tokens.push(std::mem::take(current));
        *in_token = false;
    }
}

fn skip_line(chars: &mut Input) {
    for ch in chars.by_ref() {
        if ch == '\n' {
            break;
        }
    }
}

fn skip_line_break(chars: &mut Input) -> bool {
    match chars.peek() {
        Some('\n') => {
            chars.next();
            true
        }
        Some('\r') => {
            chars.next();
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            true
        }
        _ => false,
    }
}

fn read_single_quoted(chars: &mut Input, out: &mut String) -> Result<(), ParseError> {
    for ch in chars.by_ref() {
        if ch == '\'' {
            return Ok(());
        }
        out.push(ch);
    }
    Err(ParseError::UnterminatedQuote('\''))
}

fn read_double_quoted(chars: &mut Input, out: &mut String) -> Result<(), ParseError> {
    while let Some(ch) = chars.next() {
        match ch {
            '"' => return Ok(()),
            '\\' => match chars.peek() {
                Some('$' | '`' | '"' | '\\') => out.push(chars.next().unwrap_or('\\')),
                Some('\n' | '\r') => {
                    skip_line_break(chars);
                }
                _ => out.push('\\'),
            },
            _ => out.push(ch),
        }
    }
    Err(ParseError::UnterminatedQuote('"'))
}

/// `$'...'`: escapes can produce raw bytes (`\xHH`, octal) which only form valid text together,
/// so bytes are collected first and decoded at the end.
fn read_ansi_c_quoted(chars: &mut Input, out: &mut String) -> Result<(), ParseError> {
    let mut bytes: Vec<u8> = Vec::new();
    loop {
        let ch = chars.next().ok_or(ParseError::UnterminatedQuote('\''))?;
        match ch {
            '\'' => break,
            '\\' => {
                let escape = chars.next().ok_or(ParseError::UnterminatedQuote('\''))?;
                push_ansi_escape(escape, chars, &mut bytes);
            }
            _ => push_char(&mut bytes, ch),
        }
    }
    out.push_str(&String::from_utf8_lossy(&bytes));
    Ok(())
}

fn push_ansi_escape(escape: char, chars: &mut Input, bytes: &mut Vec<u8>) {
    match escape {
        'n' => bytes.push(b'\n'),
        't' => bytes.push(b'\t'),
        'r' => bytes.push(b'\r'),
        'a' => bytes.push(0x07),
        'b' => bytes.push(0x08),
        'e' | 'E' => bytes.push(0x1b),
        'f' => bytes.push(0x0c),
        'v' => bytes.push(0x0b),
        '\\' | '\'' | '"' | '?' => push_char(bytes, escape),
        'x' => match take_digits(chars, 16, 2) {
            Some(value) => bytes.push(value as u8),
            None => bytes.extend_from_slice(b"\\x"),
        },
        'u' | 'U' => {
            let width = if escape == 'u' { 4 } else { 8 };
            match take_digits(chars, 16, width).and_then(char::from_u32) {
                Some(decoded) => push_char(bytes, decoded),
                None => push_char(bytes, '\u{fffd}'),
            }
        }
        '0'..='7' => {
            let mut value = escape.to_digit(8).unwrap_or(0);
            for _ in 0..2 {
                match chars.peek().and_then(|next| next.to_digit(8)) {
                    Some(digit) => {
                        value = value * 8 + digit;
                        chars.next();
                    }
                    None => break,
                }
            }
            bytes.push(value as u8);
        }
        'c' => {
            if let Some(control) = chars.next() {
                bytes.push(control as u8 & 0x1f);
            }
        }
        other => {
            bytes.push(b'\\');
            push_char(bytes, other);
        }
    }
}

fn take_digits(chars: &mut Input, radix: u32, max: usize) -> Option<u32> {
    let mut value: Option<u32> = None;
    for _ in 0..max {
        let Some(digit) = chars.peek().and_then(|next| next.to_digit(radix)) else {
            break;
        };
        chars.next();
        value = Some(value.unwrap_or(0).saturating_mul(radix) + digit);
    }
    value
}

fn push_char(bytes: &mut Vec<u8>, ch: char) {
    let mut buffer = [0; 4];
    bytes.extend_from_slice(ch.encode_utf8(&mut buffer).as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(input: &str) -> Vec<String> {
        tokenize(input).unwrap()
    }

    #[test]
    fn splits_on_whitespace() {
        assert_eq!(words("curl  -X\tPOST\nurl"), ["curl", "-X", "POST", "url"]);
    }

    #[test]
    fn single_quotes_are_literal() {
        assert_eq!(words(r#"a 'b "c" \n $x' d"#), ["a", r#"b "c" \n $x"#, "d"]);
    }

    #[test]
    fn double_quotes_honour_only_shell_escapes() {
        assert_eq!(words(r#""a \"b\" \\ \$ \n""#), [r#"a "b" \ $ \n"#]);
    }

    #[test]
    fn quoted_segments_glue_to_adjacent_text() {
        assert_eq!(words(r#"-H'Accept: x'"y"z"#), ["-HAccept: xyz"]);
    }

    #[test]
    fn empty_quotes_make_an_empty_word() {
        assert_eq!(words("a '' \"\" b"), ["a", "", "", "b"]);
    }

    #[test]
    fn single_quote_idiom_for_embedded_quote() {
        assert_eq!(words(r"'it'\''s'"), ["it's"]);
    }

    #[test]
    fn ansi_c_simple_escapes() {
        assert_eq!(words(r"$'a\nb\tc\\d\'e'"), ["a\nb\tc\\d'e"]);
    }

    #[test]
    fn ansi_c_unicode_hex_and_octal() {
        assert_eq!(words(r"$'é中\U0001F600\x41\101'"), ["é中😀AA"]);
    }

    #[test]
    fn ansi_c_hex_bytes_combine_into_utf8() {
        assert_eq!(words(r"$'\xc3\xa9'"), ["é"]);
    }

    #[test]
    fn ansi_c_json_body_like_chrome_emits() {
        assert_eq!(
            words(r#"$'{"a":"it\'s","b":"é"}'"#),
            [r#"{"a":"it's","b":"é"}"#]
        );
    }

    #[test]
    fn backslash_newline_joins_lines() {
        assert_eq!(words("curl \\\n  -s \\\r\n  url"), ["curl", "-s", "url"]);
    }

    #[test]
    fn backslash_newline_inside_a_word_joins_it() {
        assert_eq!(words("ab\\\ncd"), ["abcd"]);
    }

    #[test]
    fn backslash_escapes_next_char_outside_quotes() {
        assert_eq!(words(r"a\ b \'c"), ["a b", "'c"]);
    }

    #[test]
    fn windows_caret_and_powershell_backtick_continuations() {
        assert_eq!(words("curl ^\n -s ^\r\n url"), ["curl", "-s", "url"]);
        assert_eq!(words("curl `\n -s `\r\n url"), ["curl", "-s", "url"]);
    }

    #[test]
    fn caret_and_backtick_are_literal_mid_word() {
        assert_eq!(words("a^b c`d"), ["a^b", "c`d"]);
    }

    #[test]
    fn stops_at_shell_operators() {
        for input in [
            "curl a | jq .",
            "curl a && echo",
            "curl a; echo",
            "curl a & bg",
        ] {
            assert_eq!(words(input), ["curl", "a"], "{input}");
        }
    }

    #[test]
    fn operators_inside_quotes_do_not_stop() {
        assert_eq!(
            words("curl 'a|b;c&d' \"e&&f\""),
            ["curl", "a|b;c&d", "e&&f"]
        );
    }

    #[test]
    fn strips_prompt_and_fences() {
        assert_eq!(words("$ curl a"), ["curl", "a"]);
        assert_eq!(words("```bash\ncurl a\n```"), ["curl", "a"]);
        assert_eq!(words("```\n$ curl a\n```\n"), ["curl", "a"]);
    }

    #[test]
    fn comments_run_to_end_of_line_but_hash_inside_word_is_literal() {
        assert_eq!(words("a # note\nb c#d"), ["a", "b", "c#d"]);
    }

    #[test]
    fn unterminated_quotes_are_errors() {
        assert_eq!(tokenize("a 'b"), Err(ParseError::UnterminatedQuote('\'')));
        assert_eq!(tokenize("a \"b"), Err(ParseError::UnterminatedQuote('"')));
        assert_eq!(tokenize("a $'b"), Err(ParseError::UnterminatedQuote('\'')));
    }

    #[test]
    fn empty_input_has_no_tokens() {
        assert!(words("   ").is_empty());
    }
}
