//! What the body viewer needs from a prepared body: lines and their token spans.
//! `apix_format::Document` is the real implementation; `TextLines` backs scenes and tests.

use std::ops::Range;

use apix_format::{Document, Token};

pub trait Lines: Send + Sync {
    fn text(&self) -> &str;
    fn count(&self) -> usize;
    fn line(&self, index: usize) -> &str;
    fn spans(&self, index: usize) -> Vec<(Range<usize>, Token)>;
    fn max_chars(&self) -> usize;
}

impl Lines for Document {
    fn text(&self) -> &str {
        Document::text(self)
    }
    fn count(&self) -> usize {
        self.line_count()
    }
    fn line(&self, index: usize) -> &str {
        Document::line(self, index)
    }
    fn spans(&self, index: usize) -> Vec<(Range<usize>, Token)> {
        Document::spans(self, index)
            .into_iter()
            .map(|span| (span.range, span.token))
            .collect()
    }
    fn max_chars(&self) -> usize {
        self.max_line_chars()
    }
}

pub struct TextLines {
    text: String,
    starts: Vec<usize>,
    highlight_json: bool,
}

impl TextLines {
    #[cfg(test)]
    pub fn plain(text: impl Into<String>) -> Self {
        Self::build(text.into(), false)
    }

    /// Lines tokenized one at a time with a minimal JSON lexer; good enough for canned scenes.
    pub fn json(text: impl Into<String>) -> Self {
        Self::build(text.into(), true)
    }

    fn build(text: String, highlight_json: bool) -> Self {
        let mut starts = vec![0];
        starts.extend(text.match_indices('\n').map(|(at, _)| at + 1));
        if text.ends_with('\n') {
            starts.pop();
        }
        Self {
            text,
            starts,
            highlight_json,
        }
    }

    fn range(&self, index: usize) -> Range<usize> {
        let start = self.starts[index];
        let end = self
            .starts
            .get(index + 1)
            .map_or(self.text.len(), |next| next - 1);
        start..end.max(start)
    }
}

impl Lines for TextLines {
    fn text(&self) -> &str {
        &self.text
    }
    fn count(&self) -> usize {
        if self.text.is_empty() {
            0
        } else {
            self.starts.len()
        }
    }
    fn line(&self, index: usize) -> &str {
        &self.text[self.range(index)]
    }
    fn spans(&self, index: usize) -> Vec<(Range<usize>, Token)> {
        let line = self.line(index);
        if self.highlight_json {
            tokenize_json_line(line)
        } else if line.is_empty() {
            Vec::new()
        } else {
            vec![(0..line.len(), Token::Plain)]
        }
    }
    fn max_chars(&self) -> usize {
        (0..self.count())
            .map(|index| self.line(index).chars().count())
            .max()
            .unwrap_or(0)
    }
}

fn tokenize_json_line(line: &str) -> Vec<(Range<usize>, Token)> {
    let bytes = line.as_bytes();
    let mut spans = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let start = at;
        let token = match bytes[at] {
            b'"' => {
                at += 1;
                while at < bytes.len() && bytes[at] != b'"' {
                    at += if bytes[at] == b'\\' { 2 } else { 1 };
                }
                at = (at + 1).min(bytes.len());
                if line[at..].trim_start().starts_with(':') {
                    Token::Key
                } else {
                    Token::String
                }
            }
            b'{' | b'}' | b'[' | b']' | b',' | b':' => {
                at += 1;
                Token::Punct
            }
            b'-' | b'0'..=b'9' => {
                while at < bytes.len()
                    && matches!(bytes[at], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')
                {
                    at += 1;
                }
                Token::Number
            }
            b if b.is_ascii_alphabetic() => {
                while at < bytes.len() && bytes[at].is_ascii_alphabetic() {
                    at += 1;
                }
                if matches!(&line[start..at], "true" | "false" | "null") {
                    Token::Literal
                } else {
                    Token::Plain
                }
            }
            _ => {
                while at < bytes.len() && !is_json_boundary(bytes[at]) {
                    at += line[at..].chars().next().map_or(1, char::len_utf8);
                }
                if at == start {
                    at += 1;
                }
                Token::Plain
            }
        };
        spans.push((start..at, token));
    }
    spans
}

fn is_json_boundary(byte: u8) -> bool {
    matches!(
        byte,
        b'"' | b'{' | b'}' | b'[' | b']' | b',' | b':' | b'-' | b'0'..=b'9'
    ) || byte.is_ascii_alphabetic()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_split_without_their_newline() {
        let lines = TextLines::plain("a\nbb\n\nccc");
        assert_eq!(lines.count(), 4);
        assert_eq!(
            (0..4).map(|i| lines.line(i)).collect::<Vec<_>>(),
            vec!["a", "bb", "", "ccc"]
        );
        assert_eq!(lines.max_chars(), 3);
    }

    #[test]
    fn a_trailing_newline_does_not_add_an_empty_line() {
        assert_eq!(TextLines::plain("a\nb\n").count(), 2);
        assert_eq!(TextLines::plain("").count(), 0);
    }

    #[test]
    fn json_spans_cover_the_line_exactly_and_classify_tokens() {
        let lines = TextLines::json("  \"id\": 42, \"ok\": true, \"name\": \"x\"");
        let line = lines.line(0);
        let spans = lines.spans(0);
        let covered: String = spans
            .iter()
            .map(|(range, _)| &line[range.clone()])
            .collect();
        assert_eq!(covered, line);
        let tokens: Vec<Token> = spans
            .iter()
            .filter(|(range, _)| !line[range.clone()].trim().is_empty())
            .map(|(_, token)| *token)
            .collect();
        assert_eq!(
            tokens,
            vec![
                Token::Key,
                Token::Punct,
                Token::Number,
                Token::Punct,
                Token::Key,
                Token::Punct,
                Token::Literal,
                Token::Punct,
                Token::Key,
                Token::Punct,
                Token::String,
            ]
        );
    }
}
