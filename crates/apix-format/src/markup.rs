use std::ops::Range;

use memchr::{memchr, memchr3, memmem};

use crate::Token;
use crate::line_state::{LineState, RawElement};

const MAX_INDENT_DEPTH: usize = 128;
const VOID_HTML_ELEMENTS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];
/// Content of these is kept verbatim: whitespace is significant or it is not markup at all.
const VERBATIM_ELEMENTS: &[&str] = &["script", "style", "pre", "textarea"];

fn is_name_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_' || byte == b':'
}

fn is_markup_start(bytes: &[u8], lt: usize) -> bool {
    match bytes.get(lt + 1) {
        Some(&next) if is_name_start(next) => true,
        Some(b'/') => bytes.get(lt + 2).is_some_and(|&byte| is_name_start(byte)),
        Some(b'!' | b'?') => true,
        _ => false,
    }
}

#[derive(Clone, Copy)]
enum Tok {
    Text(usize, usize),
    Comment(usize, usize),
    Cdata(usize, usize),
    Declaration(usize, usize),
    Open {
        start: usize,
        end: usize,
        name_end: usize,
        self_closing: bool,
    },
    Close {
        start: usize,
        end: usize,
        name_end: usize,
    },
    Verbatim(usize, usize),
}

#[derive(Clone, Copy)]
struct Lexer<'a> {
    src: &'a str,
    pos: usize,
    verbatim_until: Option<&'static str>,
}

impl Lexer<'_> {
    fn next(&mut self) -> Option<Tok> {
        let bytes = self.src.as_bytes();
        let start = self.pos;
        if start >= bytes.len() {
            return None;
        }
        if let Some(name) = self.verbatim_until.take() {
            let end = find_closing_tag(bytes, start, name).unwrap_or(bytes.len());
            self.pos = end;
            if end > start {
                return Some(Tok::Verbatim(start, end));
            }
            return self.next();
        }
        if bytes[start] != b'<' || !is_markup_start(bytes, start) {
            let end = text_end(bytes, start);
            self.pos = end;
            return Some(Tok::Text(start, end));
        }
        let rest = &bytes[start..];
        if rest.starts_with(b"<!--") {
            let end = memmem::find(&bytes[start + 4..], b"-->")
                .map_or(bytes.len(), |at| start + 4 + at + 3);
            self.pos = end;
            return Some(Tok::Comment(start, end));
        }
        if rest.starts_with(b"<![CDATA[") {
            let end = memmem::find(&bytes[start + 9..], b"]]>")
                .map_or(bytes.len(), |at| start + 9 + at + 3);
            self.pos = end;
            return Some(Tok::Cdata(start, end));
        }
        let end = tag_end(bytes, start);
        self.pos = end;
        if rest[1] == b'!' || rest[1] == b'?' {
            return Some(Tok::Declaration(start, end));
        }
        let closing = rest[1] == b'/';
        let name_start = start + if closing { 2 } else { 1 };
        let name_end = name_start
            + bytes[name_start..end]
                .iter()
                .take_while(|byte| !byte.is_ascii_whitespace() && !matches!(byte, b'>' | b'/'))
                .count();
        if closing {
            return Some(Tok::Close {
                start,
                end,
                name_end,
            });
        }
        let self_closing = end >= 2 && bytes[end - 2] == b'/';
        if !self_closing {
            let name = &self.src[name_start..name_end];
            self.verbatim_until = VERBATIM_ELEMENTS
                .iter()
                .copied()
                .find(|verbatim| verbatim.eq_ignore_ascii_case(name));
        }
        Some(Tok::Open {
            start,
            end,
            name_end,
            self_closing,
        })
    }
}

fn text_end(bytes: &[u8], start: usize) -> usize {
    let mut from = start + 1;
    while let Some(found) = memchr(b'<', &bytes[from.min(bytes.len())..]) {
        let lt = from + found;
        if is_markup_start(bytes, lt) {
            return lt;
        }
        from = lt + 1;
    }
    bytes.len()
}

/// Index just past the `>` closing the tag at `start`, ignoring `>` inside quoted values.
fn tag_end(bytes: &[u8], start: usize) -> usize {
    let mut at = start + 1;
    while let Some(found) = memchr3(b'>', b'"', b'\'', &bytes[at..]) {
        let hit = at + found;
        match bytes[hit] {
            b'>' => return hit + 1,
            quote => match memchr(quote, &bytes[hit + 1..]) {
                Some(close) => at = hit + 1 + close + 1,
                None => at = hit + 1,
            },
        }
    }
    bytes.len()
}

fn find_closing_tag(bytes: &[u8], from: usize, name: &str) -> Option<usize> {
    let mut at = from;
    while let Some(found) = memchr(b'<', &bytes[at..]) {
        let lt = at + found;
        let after_slash = lt + 2;
        let name_end = after_slash + name.len();
        if bytes.get(lt + 1) == Some(&b'/')
            && bytes
                .get(after_slash..name_end)
                .is_some_and(|candidate| candidate.eq_ignore_ascii_case(name.as_bytes()))
            && !bytes.get(name_end).is_some_and(u8::is_ascii_alphanumeric)
        {
            return Some(lt);
        }
        at = lt + 1;
    }
    None
}

/// Lightweight re-indenter: one construct per line, text kept as written (trimmed), verbatim
/// elements untouched. Idempotent because re-indenting only ever changes whitespace between tokens.
pub(crate) fn pretty_print(src: &str, is_html: bool) -> String {
    let mut out = String::with_capacity(src.len() + src.len() / 4);
    let mut lexer = Lexer {
        src,
        pos: 0,
        verbatim_until: None,
    };
    let mut open_elements: Vec<&str> = Vec::new();
    while let Some(token) = lexer.next() {
        match token {
            Tok::Text(start, end) => {
                let text = src[start..end].trim();
                if !text.is_empty() {
                    begin_line(&mut out, open_elements.len());
                    out.push_str(text);
                }
            }
            Tok::Comment(start, end) | Tok::Cdata(start, end) | Tok::Declaration(start, end) => {
                begin_line(&mut out, open_elements.len());
                out.push_str(&src[start..end]);
            }
            Tok::Verbatim(start, end) => out.push_str(&src[start..end]),
            Tok::Close {
                start,
                end,
                name_end,
            } => {
                let name = &src[start + 2..name_end];
                if let Some(index) = open_elements
                    .iter()
                    .rposition(|open| open.eq_ignore_ascii_case(name))
                {
                    open_elements.truncate(index);
                }
                begin_line(&mut out, open_elements.len());
                out.push_str(&src[start..end]);
            }
            Tok::Open {
                start,
                end,
                name_end,
                self_closing,
            } => {
                let name = &src[start + 1..name_end];
                begin_line(&mut out, open_elements.len());
                out.push_str(&src[start..end]);
                let is_void = is_html
                    && VOID_HTML_ELEMENTS
                        .iter()
                        .any(|void| void.eq_ignore_ascii_case(name));
                if self_closing || is_void {
                    continue;
                }
                if !write_inline_content(&mut out, src, &mut lexer, name) {
                    open_elements.push(name);
                }
            }
        }
    }
    out
}

/// Handles `<a>text</a>`, `<a></a>` and verbatim elements on one line. Returns whether the
/// element was fully written, leaving the lexer after its end tag.
fn write_inline_content(out: &mut String, src: &str, lexer: &mut Lexer, name: &str) -> bool {
    let mut probe = *lexer;
    let (content, mut before_close) = match probe.next() {
        Some(Tok::Verbatim(start, end)) => (&src[start..end], probe),
        Some(Tok::Text(start, end)) => {
            let text = src[start..end].trim();
            if text.contains('\n') {
                return false;
            }
            (text, probe)
        }
        _ => ("", *lexer),
    };
    match before_close.next() {
        Some(Tok::Close {
            start,
            end,
            name_end,
        }) if src[start + 2..name_end].eq_ignore_ascii_case(name) => {
            out.push_str(content);
            out.push_str(&src[start..end]);
            *lexer = before_close;
            true
        }
        _ => false,
    }
}

fn begin_line(out: &mut String, depth: usize) {
    if !out.is_empty() {
        out.push('\n');
    }
    for _ in 0..depth.min(MAX_INDENT_DEPTH) {
        out.push_str("  ");
    }
}

/// Per-line highlighter for XML/HTML. Returns the state at the end of the line so the caller
/// can store it as the next line's start state.
pub(crate) fn lex_line(
    line: &str,
    start: LineState,
    emit: &mut impl FnMut(Range<usize>, Token),
) -> LineState {
    let bytes = line.as_bytes();
    let mut state = start;
    let mut at = 0;
    while at < bytes.len() {
        match state {
            LineState::Comment => match memmem::find(&bytes[at..], b"-->") {
                Some(found) => {
                    let end = at + found + 3;
                    emit(at..end, Token::Comment);
                    at = end;
                    state = LineState::Normal;
                }
                None => {
                    emit(at..bytes.len(), Token::Comment);
                    at = bytes.len();
                }
            },
            LineState::Cdata => match memmem::find(&bytes[at..], b"]]>") {
                Some(found) => {
                    if found > 0 {
                        emit(at..at + found, Token::Plain);
                    }
                    emit(at + found..at + found + 3, Token::Punct);
                    at += found + 3;
                    state = LineState::Normal;
                }
                None => {
                    emit(at..bytes.len(), Token::Plain);
                    at = bytes.len();
                }
            },
            LineState::Raw(element) => {
                let closing = [b"</".as_slice(), element.tag_name()].concat();
                match find_ignore_ascii_case(&bytes[at..], &closing) {
                    Some(found) => {
                        if found > 0 {
                            emit(at..at + found, Token::Plain);
                        }
                        at += found;
                        state = LineState::Normal;
                    }
                    None => {
                        emit(at..bytes.len(), Token::Plain);
                        at = bytes.len();
                    }
                }
            }
            LineState::Tag {
                quote: Some(quote),
                raw,
            } => match memchr(quote, &bytes[at..]) {
                Some(found) => {
                    let end = at + found + 1;
                    emit(at..end, Token::String);
                    at = end;
                    state = LineState::Tag { quote: None, raw };
                }
                None => {
                    emit(at..bytes.len(), Token::String);
                    at = bytes.len();
                }
            },
            LineState::Tag { quote: None, raw } => {
                (at, state) = lex_in_tag(bytes, at, raw, emit);
            }
            LineState::Normal | LineState::JsonString => {
                (at, state) = lex_text(bytes, at, emit);
            }
        }
    }
    state
}

fn find_ignore_ascii_case(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window.eq_ignore_ascii_case(needle))
}

fn lex_text(
    bytes: &[u8],
    at: usize,
    emit: &mut impl FnMut(Range<usize>, Token),
) -> (usize, LineState) {
    let Some(found) = memchr(b'<', &bytes[at..]) else {
        emit(at..bytes.len(), Token::Plain);
        return (bytes.len(), LineState::Normal);
    };
    let lt = at + found;
    if lt > at {
        emit(at..lt, Token::Plain);
    }
    let rest = &bytes[lt..];
    if rest.starts_with(b"<!--") {
        return match memmem::find(&bytes[lt + 4..], b"-->") {
            Some(found) => {
                let end = lt + 4 + found + 3;
                emit(lt..end, Token::Comment);
                (end, LineState::Normal)
            }
            None => {
                emit(lt..bytes.len(), Token::Comment);
                (bytes.len(), LineState::Comment)
            }
        };
    }
    if rest.starts_with(b"<![CDATA[") {
        emit(lt..lt + 9, Token::Punct);
        return (lt + 9, LineState::Cdata);
    }
    let (prefix_len, opens_element) = match rest.get(1) {
        Some(&byte) if is_name_start(byte) => (1, true),
        Some(b'/') if rest.get(2).is_some_and(|&byte| is_name_start(byte)) => (2, false),
        Some(b'!' | b'?') => (2, false),
        _ => {
            emit(lt..lt + 1, Token::Plain);
            return (lt + 1, LineState::Normal);
        }
    };
    emit(lt..lt + prefix_len, Token::Punct);
    let name_start = lt + prefix_len;
    let name_len = bytes[name_start..]
        .iter()
        .take_while(|byte| !byte.is_ascii_whitespace() && !matches!(byte, b'>' | b'/' | b'?'))
        .count();
    let name_end = name_start + name_len;
    if name_len > 0 {
        emit(name_start..name_end, Token::Tag);
    }
    let raw = if opens_element {
        RawElement::from_tag_name(&bytes[name_start..name_end])
    } else {
        None
    };
    (name_end, LineState::Tag { quote: None, raw })
}

fn lex_in_tag(
    bytes: &[u8],
    at: usize,
    raw: Option<RawElement>,
    emit: &mut impl FnMut(Range<usize>, Token),
) -> (usize, LineState) {
    let in_tag = LineState::Tag { quote: None, raw };
    let byte = bytes[at];
    match byte {
        b if b.is_ascii_whitespace() => {
            let end = at
                + bytes[at..]
                    .iter()
                    .take_while(|b| b.is_ascii_whitespace())
                    .count();
            emit(at..end, Token::Plain);
            (end, in_tag)
        }
        b'"' | b'\'' => match memchr(byte, &bytes[at + 1..]) {
            Some(found) => {
                let end = at + 1 + found + 1;
                emit(at..end, Token::String);
                (end, in_tag)
            }
            None => {
                emit(at..bytes.len(), Token::String);
                (
                    bytes.len(),
                    LineState::Tag {
                        quote: Some(byte),
                        raw,
                    },
                )
            }
        },
        b'>' => {
            emit(at..at + 1, Token::Punct);
            let self_closing = at > 0 && bytes[at - 1] == b'/';
            let next = match raw {
                Some(element) if !self_closing => LineState::Raw(element),
                _ => LineState::Normal,
            };
            (at + 1, next)
        }
        b'=' => {
            emit(at..at + 1, Token::Punct);
            let value_start = at + 1;
            let is_unquoted_value = bytes
                .get(value_start)
                .is_some_and(|b| !b.is_ascii_whitespace() && !matches!(b, b'"' | b'\'' | b'>'));
            if !is_unquoted_value {
                return (value_start, in_tag);
            }
            let end = value_start
                + bytes[value_start..]
                    .iter()
                    .take_while(|b| !b.is_ascii_whitespace() && **b != b'>')
                    .count();
            emit(value_start..end, Token::String);
            (end, in_tag)
        }
        b'/' | b'?' => {
            emit(at..at + 1, Token::Punct);
            (at + 1, in_tag)
        }
        _ => {
            let end = at
                + bytes[at..]
                    .iter()
                    .take_while(|b| {
                        !b.is_ascii_whitespace() && !matches!(b, b'=' | b'>' | b'/' | b'"' | b'\'')
                    })
                    .count();
            emit(at..end, Token::Attr);
            (end, in_tag)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn xml(src: &str) -> String {
        pretty_print(src, false)
    }

    fn html(src: &str) -> String {
        pretty_print(src, true)
    }

    #[test]
    fn indents_nested_elements() {
        assert_eq!(
            xml("<a><b><c>x</c></b><d/></a>"),
            "<a>\n  <b>\n    <c>x</c>\n  </b>\n  <d/>\n</a>"
        );
    }

    #[test]
    fn keeps_attributes_verbatim() {
        assert_eq!(
            xml(r#"<a  x="1 > 2"   y='z'><b/></a>"#),
            "<a  x=\"1 > 2\"   y='z'>\n  <b/>\n</a>"
        );
    }

    #[test]
    fn empty_element_and_whitespace_only_element_stay_inline() {
        assert_eq!(
            xml("<a><b></b><c> \n </c></a>"),
            "<a>\n  <b></b>\n  <c></c>\n</a>"
        );
    }

    #[test]
    fn mixed_content_puts_text_on_own_lines() {
        assert_eq!(
            html("<p>Hello <b>world</b> !</p>"),
            "<p>\n  Hello\n  <b>world</b>\n  !\n</p>"
        );
    }

    #[test]
    fn multi_line_text_is_not_inlined_and_not_reindented() {
        assert_eq!(xml("<a>one\n   two</a>"), "<a>\n  one\n   two\n</a>");
    }

    #[test]
    fn processing_instruction_doctype_comment_cdata() {
        let out = xml("<?xml version=\"1.0\"?><!DOCTYPE r><r><!-- c\n  d --><![CDATA[ <x> ]]></r>");
        assert_eq!(
            out,
            "<?xml version=\"1.0\"?>\n<!DOCTYPE r>\n<r>\n  <!-- c\n  d -->\n  <![CDATA[ <x> ]]>\n</r>"
        );
    }

    #[test]
    fn html_void_elements_do_not_nest() {
        assert_eq!(
            html(
                "<!DOCTYPE html><html><head><meta charset=utf-8><title>T</title></head><body><br><img src=a.png><p>x</p></body></html>"
            ),
            "<!DOCTYPE html>\n<html>\n  <head>\n    <meta charset=utf-8>\n    <title>T</title>\n  </head>\n  <body>\n    <br>\n    <img src=a.png>\n    <p>x</p>\n  </body>\n</html>"
        );
    }

    #[test]
    fn xml_does_not_treat_html_void_names_specially() {
        assert_eq!(xml("<r><br>x</br></r>"), "<r>\n  <br>x</br>\n</r>");
    }

    #[test]
    fn script_style_pre_content_is_verbatim() {
        let src = "<div><script>if (a < b && c > d) {\n  x();\n}</script><style>a>b{}</style><pre>  keep\n <b>  me </b>\n</pre></div>";
        assert_eq!(
            html(src),
            "<div>\n  <script>if (a < b && c > d) {\n  x();\n}</script>\n  <style>a>b{}</style>\n  <pre>  keep\n <b>  me </b>\n</pre>\n</div>"
        );
    }

    #[test]
    fn stray_angle_bracket_is_text() {
        assert_eq!(xml("<a>1 < 2</a>"), "<a>1 < 2</a>");
    }

    #[test]
    fn mismatched_and_unclosed_tags_do_not_panic() {
        for src in [
            "</a>",
            "<a><b></a>",
            "<a",
            "<a x=\"1",
            "<!-- open",
            "<![CDATA[ x",
            "<script>x",
            "<>",
            "<",
            "a<",
        ] {
            let _ = xml(src);
            let _ = html(src);
        }
        assert_eq!(xml("<a><b></a>"), "<a>\n  <b>\n</a>");
    }

    #[test]
    fn is_idempotent() {
        let samples = [
            "<a><b>x</b><c/><d>text <e>y</e> more</d></a>",
            "<!DOCTYPE html><html><body><pre> a\n b </pre><script>var a = 1;\n</script><p>Hi <i>there</i></p></body></html>",
            "<r><!-- c --><![CDATA[x]]><a x='1'\n y=\"2\">t</a></r>",
            "<a>one\n   two</a>",
            "<a><b></a>",
            "  <a>\n\n  <b/>\n</a>  ",
        ];
        for sample in samples {
            for is_html in [false, true] {
                let once = pretty_print(sample, is_html);
                assert_eq!(pretty_print(&once, is_html), once, "sample: {sample}");
            }
        }
    }

    fn lex(line: &str, state: LineState) -> (Vec<(String, Token)>, LineState) {
        let mut spans = Vec::new();
        let end = lex_line(line, state, &mut |range, token| {
            spans.push((line[range].to_string(), token))
        });
        (spans, end)
    }

    fn tokens(spans: &[(String, Token)]) -> Vec<(&str, Token)> {
        spans
            .iter()
            .map(|(text, token)| (text.as_str(), *token))
            .collect()
    }

    #[test]
    fn highlights_tag_attributes_and_values() {
        let (spans, state) = lex(r#"<a href="x" id=y>t</a>"#, LineState::Normal);
        assert_eq!(
            tokens(&spans),
            vec![
                ("<", Token::Punct),
                ("a", Token::Tag),
                (" ", Token::Plain),
                ("href", Token::Attr),
                ("=", Token::Punct),
                ("\"x\"", Token::String),
                (" ", Token::Plain),
                ("id", Token::Attr),
                ("=", Token::Punct),
                ("y", Token::String),
                (">", Token::Punct),
                ("t", Token::Plain),
                ("</", Token::Punct),
                ("a", Token::Tag),
                (">", Token::Punct),
            ]
        );
        assert_eq!(state, LineState::Normal);
    }

    #[test]
    fn comment_state_carries_across_lines() {
        let (spans, state) = lex("x <!-- start", LineState::Normal);
        assert_eq!(
            spans.last().unwrap(),
            &("<!-- start".to_string(), Token::Comment)
        );
        assert_eq!(state, LineState::Comment);
        let (spans, state) = lex("end --> <b/>", state);
        assert_eq!(spans[0], ("end -->".to_string(), Token::Comment));
        assert_eq!(state, LineState::Normal);
    }

    #[test]
    fn cdata_and_multiline_attribute_value_states() {
        let (_, state) = lex("<![CDATA[ abc", LineState::Normal);
        assert_eq!(state, LineState::Cdata);
        let (spans, state) = lex("def ]]>after", state);
        assert_eq!(spans[1], ("]]>".to_string(), Token::Punct));
        assert_eq!(state, LineState::Normal);

        let (_, state) = lex("<a title=\"one", LineState::Normal);
        assert_eq!(
            state,
            LineState::Tag {
                quote: Some(b'"'),
                raw: None
            }
        );
        let (spans, state) = lex("two\" b>", state);
        assert_eq!(spans[0], ("two\"".to_string(), Token::String));
        assert_eq!(state, LineState::Normal);
    }

    #[test]
    fn script_content_is_not_lexed_as_tags() {
        let (_, state) = lex("<script type=\"x\">", LineState::Normal);
        assert_eq!(state, LineState::Raw(RawElement::Script));
        let (spans, state) = lex("if (a<b) {}</SCRIPT>", state);
        assert_eq!(spans[0], ("if (a<b) {}".to_string(), Token::Plain));
        assert_eq!(state, LineState::Normal);
        let (_, state) = lex("<script/>", LineState::Normal);
        assert_eq!(state, LineState::Normal);
    }
}
