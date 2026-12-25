use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::ops::Range;
use std::sync::{Arc, Mutex, MutexGuard};

use memchr::{memchr, memchr_iter, memchr2};

use crate::line_state::LineState;
use crate::{Kind, Span, Token, detect, hex, json, markup};

const MAX_FIND_HITS: usize = 10_000;
const UTF8_BOM: &str = "\u{feff}";
/// The viewer asks for the same visible lines every frame, so a small LRU keeps tokenizing
/// off the hot path without letting a huge document pin its spans in memory.
const SPAN_CACHE_LINES: usize = 256;
const SPAN_CACHE_SPANS: usize = 200_000;

#[derive(Default)]
struct SpanCache {
    entries: HashMap<usize, Arc<[Span]>>,
    order: VecDeque<usize>,
    total_spans: usize,
}

impl SpanCache {
    fn get(&mut self, index: usize) -> Option<Arc<[Span]>> {
        let spans = self.entries.get(&index)?.clone();
        if let Some(position) = self.order.iter().position(|&line| line == index) {
            self.order.remove(position);
        }
        self.order.push_back(index);
        Some(spans)
    }

    fn insert(&mut self, index: usize, spans: Arc<[Span]>) {
        if let Some(previous) = self.entries.insert(index, spans.clone()) {
            self.total_spans = self.total_spans.saturating_sub(previous.len());
            if let Some(position) = self.order.iter().position(|&line| line == index) {
                self.order.remove(position);
            }
        }
        self.total_spans += spans.len();
        self.order.push_back(index);
        while self.order.len() > SPAN_CACHE_LINES
            || (self.total_spans > SPAN_CACHE_SPANS && self.order.len() > 1)
        {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(removed) = self.entries.remove(&oldest) {
                self.total_spans = self.total_spans.saturating_sub(removed.len());
            }
        }
    }
}

/// A prepared body: pretty-printed text plus a line index, so the viewer only touches the
/// lines on screen. Highlighting is computed per visible line, so there is no size cap.
pub struct Document {
    kind: Kind,
    text: String,
    /// Start offset of every line plus one sentinel, so line `i` is
    /// `line_starts[i] .. line_starts[i + 1] - 1` (the `-1` drops the newline).
    line_starts: Vec<usize>,
    /// Start state per line; empty when every line starts in `LineState::Normal`.
    line_states: Vec<LineState>,
    max_line_chars: usize,
    span_cache: Mutex<SpanCache>,
}

impl Document {
    pub fn prepare(content_type: Option<&str>, body: &[u8]) -> Document {
        Self::build(detect::detect(content_type, body), body)
    }

    /// Formats `text` as `kind` (for `Kind::Binary` the text's bytes are hex-dumped).
    pub fn from_text(kind: Kind, text: &str) -> Document {
        Self::build(kind, text.as_bytes())
    }

    /// `text` exactly as given: no pretty printing. For views that must keep their own text
    /// (a folded request body) so their lines still line up with the editable source.
    pub fn from_text_exact(kind: Kind, text: &str) -> Document {
        let needs_line_states = matches!(kind, Kind::Json | Kind::Xml | Kind::Html);
        Self::assemble(kind, std::borrow::Cow::Borrowed(text), needs_line_states)
    }

    fn build(kind: Kind, body: &[u8]) -> Document {
        let (text, needs_line_states) = match kind {
            Kind::Binary => (std::borrow::Cow::Owned(hex::dump(body)), false),
            Kind::Json => {
                let decoded = decode_text(body);
                match json::pretty_print(&decoded) {
                    Some(pretty) => (std::borrow::Cow::Owned(pretty), false),
                    None => (decoded, true),
                }
            }
            Kind::Xml | Kind::Html => {
                let decoded = decode_text(body);
                (
                    std::borrow::Cow::Owned(markup::pretty_print(&decoded, kind == Kind::Html)),
                    true,
                )
            }
            Kind::Text => (decode_text(body), false),
        };
        Self::assemble(kind, text, needs_line_states)
    }

    fn assemble(kind: Kind, text: std::borrow::Cow<'_, str>, needs_line_states: bool) -> Document {
        let text = text.into_owned();
        let line_starts = index_lines(&text);
        let line_states = if needs_line_states {
            scan_line_states(kind, &text, &line_starts)
        } else {
            Vec::new()
        };
        let max_line_chars = (0..line_starts.len() - 1)
            .map(|index| count_chars(line_at(&text, &line_starts, index)))
            .max()
            .unwrap_or(0);
        Document {
            kind,
            text,
            line_starts,
            line_states,
            max_line_chars,
            span_cache: Mutex::new(SpanCache::default()),
        }
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// The pretty text, used for copy and search.
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn line_count(&self) -> usize {
        self.line_starts.len() - 1
    }

    /// The line without its newline; empty for an out-of-range index.
    pub fn line(&self, index: usize) -> &str {
        if index >= self.line_count() {
            return "";
        }
        line_at(&self.text, &self.line_starts, index)
    }

    /// Spans cover the line exactly, in order, ranges in bytes of `line(index)`.
    pub fn spans(&self, index: usize) -> Vec<Span> {
        if index >= self.line_count() {
            return Vec::new();
        }
        if let Some(cached) = self.cached_spans(index) {
            return cached.as_ref().to_vec();
        }
        let spans: Arc<[Span]> = self.tokenize(index).into();
        self.cache_spans(index, spans.clone());
        spans.as_ref().to_vec()
    }

    /// Spans covering the first `max_bytes` bytes of `line(index)` (rounded down to a char
    /// boundary), plus whether the line continues past them. A line longer than `max_bytes` is
    /// lexed only up to it and never cached, so a pathological line costs a bounded amount of
    /// work and the cache keeps the full line's spans untouched.
    pub fn spans_bounded(&self, index: usize, max_bytes: usize) -> (Vec<Span>, bool) {
        if index >= self.line_count() {
            return (Vec::new(), false);
        }
        let line = self.line(index);
        if line.len() <= max_bytes {
            return (self.spans(index), false);
        }
        let at = floor_char_boundary(line, max_bytes);
        (self.tokenize_line(index, &line[..at]), true)
    }

    fn tokenize(&self, index: usize) -> Vec<Span> {
        self.tokenize_line(index, self.line(index))
    }

    /// Spans covering `line` exactly, colored as line `index` of this document.
    fn tokenize_line(&self, index: usize, line: &str) -> Vec<Span> {
        let mut spans = Vec::new();
        if line.is_empty() {
            return spans;
        }
        let mut emit = |range: Range<usize>, token: Token| push_merged(&mut spans, range, token);
        match self.kind {
            Kind::Json => {
                json::lex_line(line, self.start_state(index), &mut emit);
            }
            Kind::Xml | Kind::Html => {
                markup::lex_line(line, self.start_state(index), &mut emit);
            }
            Kind::Text => emit(0..line.len(), Token::Plain),
            Kind::Binary => hex::highlight_line(line, index + 1 == self.line_count(), &mut emit),
        }
        spans
    }

    fn cached_spans(&self, index: usize) -> Option<Arc<[Span]>> {
        self.span_cache().get(index)
    }

    fn cache_spans(&self, index: usize, spans: Arc<[Span]>) {
        self.span_cache().insert(index, spans);
    }

    fn span_cache(&self) -> MutexGuard<'_, SpanCache> {
        self.span_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Length in chars of the longest line, for horizontal scroll extent.
    pub fn max_line_chars(&self) -> usize {
        self.max_line_chars
    }

    /// Non-overlapping matches within single lines, at most 10 000. Case-insensitive matching
    /// folds ASCII only. A needle containing a newline never matches.
    pub fn find(&self, needle: &str, case_insensitive: bool) -> Vec<(usize, Range<usize>)> {
        if needle.is_empty() || needle.contains('\n') {
            return Vec::new();
        }
        let haystack = self.text.as_bytes();
        let needle = needle.as_bytes();
        let mut hits = Vec::new();
        let mut from = 0;
        while hits.len() < MAX_FIND_HITS {
            let Some(start) = next_match(haystack, needle, from, case_insensitive) else {
                break;
            };
            let line = self
                .line_starts
                .partition_point(|&line_start| line_start <= start)
                - 1;
            let line_start = self.line_starts[line];
            hits.push((line, start - line_start..start - line_start + needle.len()));
            from = start + needle.len();
        }
        hits
    }

    fn start_state(&self, index: usize) -> LineState {
        self.line_states.get(index).copied().unwrap_or_default()
    }
}

fn next_match(
    haystack: &[u8],
    needle: &[u8],
    from: usize,
    case_insensitive: bool,
) -> Option<usize> {
    if !case_insensitive {
        return memchr::memmem::find(&haystack[from..], needle).map(|found| from + found);
    }
    let first_lower = needle[0].to_ascii_lowercase();
    let first_upper = needle[0].to_ascii_uppercase();
    let mut at = from;
    loop {
        let found = at + memchr2(first_lower, first_upper, haystack.get(at..)?)?;
        if haystack
            .get(found..found + needle.len())?
            .eq_ignore_ascii_case(needle)
        {
            return Some(found);
        }
        at = found + 1;
    }
}

fn decode_text(body: &[u8]) -> Cow<'_, str> {
    let decoded = String::from_utf8_lossy(body);
    let decoded = match decoded {
        Cow::Borrowed(text) => Cow::Borrowed(text.strip_prefix(UTF8_BOM).unwrap_or(text)),
        Cow::Owned(text) => match text.strip_prefix(UTF8_BOM) {
            Some(stripped) => Cow::Owned(stripped.to_owned()),
            None => Cow::Owned(text),
        },
    };
    if memchr(b'\r', decoded.as_bytes()).is_some() {
        Cow::Owned(decoded.replace("\r\n", "\n"))
    } else {
        decoded
    }
}

fn index_lines(text: &str) -> Vec<usize> {
    if text.is_empty() {
        return vec![0];
    }
    let bytes = text.as_bytes();
    let mut starts = Vec::with_capacity(bytes.len() / 24 + 2);
    starts.push(0);
    starts.extend(
        memchr_iter(b'\n', bytes)
            .map(|newline| newline + 1)
            .filter(|&start| start < bytes.len()),
    );
    let ends_with_newline = bytes.last() == Some(&b'\n');
    starts.push(if ends_with_newline {
        bytes.len()
    } else {
        bytes.len() + 1
    });
    starts
}

fn line_at<'a>(text: &'a str, line_starts: &[usize], index: usize) -> &'a str {
    &text[line_starts[index]..line_starts[index + 1] - 1]
}

fn count_chars(line: &str) -> usize {
    line.bytes().filter(|&byte| (byte as i8) >= -0x40).count()
}

fn floor_char_boundary(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while at > 0 && !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

fn scan_line_states(kind: Kind, text: &str, line_starts: &[usize]) -> Vec<LineState> {
    let line_count = line_starts.len() - 1;
    let mut states = Vec::with_capacity(line_count);
    let mut state = LineState::Normal;
    for index in 0..line_count {
        states.push(state);
        let line = line_at(text, line_starts, index);
        let mut ignore = |_: Range<usize>, _: Token| {};
        state = match kind {
            Kind::Json => json::lex_line(line, state, &mut ignore),
            _ => markup::lex_line(line, state, &mut ignore),
        };
    }
    states
}

fn push_merged(spans: &mut Vec<Span>, range: Range<usize>, token: Token) {
    match spans.last_mut() {
        Some(last) if last.token == token && last.range.end == range.start => {
            last.range.end = range.end
        }
        _ => spans.push(Span { range, token }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(document: &Document) -> Vec<&str> {
        (0..document.line_count())
            .map(|index| document.line(index))
            .collect()
    }

    #[test]
    fn out_of_range_lines_have_no_text_and_no_spans() {
        let document = Document::from_text(Kind::Text, "one\ntwo");
        assert_eq!(document.line_count(), 2);
        assert_eq!(document.line(2), "");
        assert!(document.spans(2).is_empty());
        assert_eq!(document.spans_bounded(2, 10), (Vec::new(), false));
    }

    #[test]
    fn max_line_chars_counts_characters_not_bytes() {
        let document = Document::from_text(Kind::Text, "é\nabcd\nab");
        assert_eq!(document.max_line_chars(), 4);
    }

    #[test]
    fn find_is_non_overlapping_and_honours_case() {
        let document = Document::from_text(Kind::Text, "aaa AAA aaa");
        let exact = document.find("aa", false);
        assert_eq!(exact.len(), 2, "matches never overlap");
        assert_eq!(exact[0].1, 0..2);
        assert_eq!(exact[1].1, 8..10);
        let insensitive = document.find("aa", true);
        assert_eq!(insensitive.len(), 3);
        assert_eq!(insensitive[1].0, 0, "all three hits are on line 0");
    }

    #[test]
    fn find_rejects_an_empty_needle_and_one_with_a_newline() {
        let document = Document::from_text(Kind::Text, "one\ntwo");
        assert!(document.find("", false).is_empty());
        assert!(document.find("one\ntwo", false).is_empty());
        assert_eq!(document.find("two", false), vec![(1, 0..3)]);
    }

    #[test]
    fn prepare_uses_the_content_type_hint_before_sniffing() {
        let json = Document::prepare(Some("application/json"), br#"{"a":1}"#);
        assert_eq!(json.kind(), Kind::Json);
        let text = Document::prepare(Some("text/plain"), br#"{"a":1}"#);
        assert_eq!(text.kind(), Kind::Text);
        let sniffed = Document::prepare(None, br#"{"a":1}"#);
        assert_eq!(sniffed.kind(), Kind::Json);
    }

    #[test]
    fn from_text_keeps_the_explicit_kind() {
        for kind in [Kind::Json, Kind::Xml, Kind::Html, Kind::Text, Kind::Binary] {
            assert_eq!(Document::from_text(kind, "x").kind(), kind);
        }
    }

    #[test]
    fn from_text_exact_never_reformats() {
        let minified = r#"{"a":[1,2],"b":{"c":3}}"#;
        let document = Document::from_text_exact(Kind::Json, minified);
        assert_eq!(document.text(), minified);
        assert_eq!(document.line_count(), 1);
        assert_eq!(document.line(0), minified);
        assert_spans_cover_lines(&document);

        let multiline = "{\n  \"a\": 1\n}";
        let document = Document::from_text_exact(Kind::Json, multiline);
        assert_eq!(document.text(), multiline);
        assert_eq!(document.line_count(), 3);
        assert_spans_cover_lines(&document);
    }

    fn assert_spans_cover_lines(document: &Document) {
        for index in 0..document.line_count() {
            let line = document.line(index);
            let spans = document.spans(index);
            let mut expected_start = 0;
            for span in &spans {
                assert_eq!(
                    span.range.start, expected_start,
                    "gap in line {line:?}: {spans:?}"
                );
                assert!(
                    span.range.end > span.range.start,
                    "empty span in {line:?}: {spans:?}"
                );
                assert!(
                    line.is_char_boundary(span.range.start),
                    "{line:?} {spans:?}"
                );
                assert!(line.is_char_boundary(span.range.end), "{line:?} {spans:?}");
                expected_start = span.range.end;
            }
            assert_eq!(
                expected_start,
                line.len(),
                "short coverage of {line:?}: {spans:?}"
            );
        }
    }

    #[test]
    fn json_is_pretty_printed_and_indexed() {
        let document = Document::prepare(
            Some("application/json"),
            r#"{"a":[1,2],"b":"é"}"#.as_bytes(),
        );
        assert_eq!(document.kind(), Kind::Json);
        assert_eq!(
            lines(&document),
            vec![
                "{",
                "  \"a\": [",
                "    1,",
                "    2",
                "  ],",
                "  \"b\": \"é\"",
                "}"
            ]
        );
        assert_eq!(document.text(), lines(&document).join("\n"));
        assert_eq!(document.max_line_chars(), 10);
    }

    #[test]
    fn json_spans_by_token() {
        let document = Document::from_text(Kind::Json, r#"{"k":"v","n":-1.5e2,"t":true,"z":null}"#);
        let spans = document.spans(1);
        let line = document.line(1);
        let token_of = |text: &str| {
            let at = line.find(text).unwrap();
            spans
                .iter()
                .find(|span| span.range.contains(&at))
                .unwrap()
                .token
        };
        assert_eq!(token_of("\"k\""), Token::Key);
        assert_eq!(token_of("\"v\""), Token::String);
        assert_eq!(token_of(":"), Token::Punct);
        let number_line = document.line(2);
        assert_eq!(document.spans(2)[1].token, Token::Key, "{number_line}");
        assert!(
            document
                .spans(2)
                .iter()
                .any(|span| span.token == Token::Number)
        );
        assert!(
            document
                .spans(3)
                .iter()
                .any(|span| span.token == Token::Literal)
        );
        assert!(
            document
                .spans(4)
                .iter()
                .any(|span| span.token == Token::Literal)
        );
    }

    #[test]
    fn invalid_json_falls_back_to_original_text_with_tolerant_highlighting() {
        let body = "{\"a\": 1,\n  \"b\": \"multi\nline\", oops }";
        let document = Document::prepare(Some("application/json"), body.as_bytes());
        assert_eq!(document.kind(), Kind::Json);
        assert_eq!(document.text(), body);
        assert_eq!(document.line_count(), 3);
        assert_spans_cover_lines(&document);
        assert!(
            document
                .spans(2)
                .iter()
                .any(|span| span.token == Token::Error)
        );
        assert_eq!(
            document.spans(2)[0].token,
            Token::String,
            "continuation of the multi-line string"
        );
    }

    #[test]
    fn crlf_is_normalized_for_every_text_kind() {
        for kind in [Kind::Text, Kind::Json, Kind::Xml, Kind::Html] {
            let document = Document::from_text(kind, "a\r\nb\r\n");
            assert!(!document.text().contains('\r'), "{kind:?}");
        }
        let document = Document::prepare(Some("text/plain"), b"one\r\ntwo\r\n\r\nfour");
        assert_eq!(lines(&document), vec!["one", "two", "", "four"]);
    }

    #[test]
    fn text_keeps_lines_and_trailing_newline_does_not_add_a_line() {
        let document = Document::prepare(Some("text/plain"), b"a\n\nb\n");
        assert_eq!(lines(&document), vec!["a", "", "b"]);
        assert!(document.spans(1).is_empty());
        assert_eq!(
            document.spans(0),
            vec![Span {
                range: 0..1,
                token: Token::Plain
            }]
        );
        assert_eq!(document.line(99), "");
        assert!(document.spans(99).is_empty());
    }

    #[test]
    fn empty_body_has_no_lines() {
        let document = Document::prepare(None, b"");
        assert_eq!(document.line_count(), 0);
        assert_eq!(document.text(), "");
        assert_eq!(document.max_line_chars(), 0);
    }

    fn assert_spans_cover_prefix(line: &str, spans: &[Span], limit: usize) {
        let mut expected = 0;
        for span in spans {
            assert_eq!(span.range.start, expected, "gap in {line:?}: {spans:?}");
            assert!(span.range.end > span.range.start, "empty span in {spans:?}");
            assert!(line.is_char_boundary(span.range.start));
            assert!(line.is_char_boundary(span.range.end));
            expected = span.range.end;
        }
        assert_eq!(expected, limit, "short coverage of {line:?}: {spans:?}");
    }

    #[test]
    fn bounded_spans_cover_the_prefix_and_leave_the_full_line_alone() {
        let body = format!("{{\"blob\":\"{}\"}}", "é".repeat(200));
        let document = Document::prepare(Some("application/json"), body.as_bytes());
        assert_eq!(document.line_count(), 3);
        let index = 1;
        let line = document.line(index);

        let (spans, hidden) = document.spans_bounded(index, 12);
        assert!(hidden);
        assert_spans_cover_prefix(line, &spans, 11);

        let full = document.spans(index);
        assert_eq!(full.last().unwrap().range.end, line.len());
    }

    #[test]
    fn bounded_spans_are_the_full_spans_when_the_line_fits() {
        let document = Document::from_text(Kind::Json, "{\"a\": 1}");
        let (spans, hidden) = document.spans_bounded(0, usize::MAX);
        assert!(!hidden);
        assert_eq!(spans, document.spans(0));
        assert_eq!(document.spans_bounded(99, 10), (Vec::new(), false));
    }

    #[test]
    fn bounded_spans_floor_to_a_char_boundary() {
        let document = Document::from_text(Kind::Text, "ééé");
        let (spans, hidden) = document.spans_bounded(0, 3);
        assert!(hidden);
        assert_eq!(
            spans,
            vec![Span {
                range: 0..2,
                token: Token::Plain
            }]
        );
        assert_eq!(document.spans_bounded(0, 6), (document.spans(0), false));
    }

    #[test]
    fn bom_is_stripped() {
        let document = Document::prepare(None, b"\xEF\xBB\xBF{\"a\":1}");
        assert_eq!(document.line(0), "{");
    }

    #[test]
    fn binary_is_hex_dumped_with_summary_line() {
        let document = Document::prepare(Some("application/octet-stream"), &[0, 1, 2, 0xFF, b'A']);
        assert_eq!(document.kind(), Kind::Binary);
        assert_eq!(document.line_count(), 2);
        assert!(document.line(0).starts_with("00000000  00 01 02 ff 41"));
        assert!(document.line(0).ends_with("|....A|"));
        assert_eq!(document.line(1), "-- 5 bytes total --");
        assert_eq!(document.spans(1)[0].token, Token::Comment);
        assert_spans_cover_lines(&document);
    }

    #[test]
    fn xml_document_highlights_and_tracks_multiline_comment() {
        let document = Document::prepare(
            Some("application/xml"),
            b"<a><!-- one\ntwo --><b x=\"1\"/></a>",
        );
        assert_eq!(document.kind(), Kind::Xml);
        assert_eq!(
            lines(&document),
            vec!["<a>", "  <!-- one", "two -->", "  <b x=\"1\"/>", "</a>"]
        );
        assert_eq!(document.spans(1)[1].token, Token::Comment);
        assert_eq!(document.spans(2)[0].token, Token::Comment);
        assert!(
            document
                .spans(3)
                .iter()
                .any(|span| span.token == Token::Attr)
        );
        assert_spans_cover_lines(&document);
    }

    #[test]
    fn html_document_with_script_lines() {
        let document = Document::prepare(
            Some("text/html"),
            b"<script>\nif (a<b) {}\n</script><p>x</p>",
        );
        assert_eq!(
            document.spans(1),
            vec![Span {
                range: 0..11,
                token: Token::Plain
            }]
        );
        assert_spans_cover_lines(&document);
    }

    #[test]
    fn find_is_per_line_capped_and_case_aware() {
        let document = Document::from_text(Kind::Text, "Foo foo\nbar FOO\nfoofoo");
        assert_eq!(
            document.find("foo", false),
            vec![(0, 4..7), (2, 0..3), (2, 3..6)]
        );
        assert_eq!(
            document.find("foo", true),
            vec![(0, 0..3), (0, 4..7), (1, 4..7), (2, 0..3), (2, 3..6)]
        );
        assert!(document.find("", false).is_empty());
        assert!(document.find("o\nb", false).is_empty());
        assert!(document.find("missing", true).is_empty());

        let many = Document::from_text(Kind::Text, &"x\n".repeat(20_000));
        assert_eq!(many.find("x", false).len(), MAX_FIND_HITS);
    }

    #[test]
    fn find_ranges_slice_the_line_on_char_boundaries() {
        let document = Document::from_text(Kind::Text, "héllo wörld\nwörld");
        for (line, range) in document.find("wörld", false) {
            assert_eq!(&document.line(line)[range], "wörld");
        }
    }

    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as usize
        }
    }

    const FRAGMENTS: &[&str] = &[
        "{",
        "}",
        "[",
        "]",
        ",",
        ":",
        "\"",
        "\\",
        "\"k\"",
        "\"é日本\"",
        "12.5e+3",
        "-",
        "true",
        "null",
        "nul",
        "<",
        ">",
        "</",
        "/>",
        "<a",
        "<b x=\"1\">",
        "</a>",
        "<!--",
        "-->",
        "<![CDATA[",
        "]]>",
        "<?xml",
        "?>",
        "<script>",
        "</script>",
        "<style>",
        "'",
        "=",
        "&amp;",
        " ",
        "  ",
        "\t",
        "é",
        "日本語",
        "😀",
        "text",
        "\n",
        "\n",
        "\r\n",
    ];

    fn random_text(rng: &mut Rng) -> String {
        (0..rng.next() % 40)
            .map(|_| FRAGMENTS[rng.next() % FRAGMENTS.len()])
            .collect()
    }

    #[test]
    fn span_invariants_hold_for_random_input_in_every_kind() {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        for _ in 0..3000 {
            let text = random_text(&mut rng);
            for kind in [Kind::Json, Kind::Xml, Kind::Html, Kind::Text, Kind::Binary] {
                assert_spans_cover_lines(&Document::from_text(kind, &text));
            }
        }
    }

    #[test]
    fn markup_formatting_is_idempotent_for_random_input() {
        let mut rng = Rng(0x1234_5678_9ABC_DEF1);
        for _ in 0..3000 {
            let text = random_text(&mut rng);
            for kind in [Kind::Xml, Kind::Html] {
                let once = Document::from_text(kind, &text);
                let twice = Document::from_text(kind, once.text());
                assert_eq!(twice.text(), once.text(), "{kind:?} input {text:?}");
            }
        }
    }

    #[test]
    fn spans_are_memoized_once_per_line_and_the_cache_stays_bounded() {
        let body = format!(
            "[{}]",
            (0..3000)
                .map(|index| index.to_string())
                .collect::<Vec<_>>()
                .join(",")
        );
        let document = Document::from_text(Kind::Json, &body);
        assert!(document.line_count() > SPAN_CACHE_LINES);

        let first = document.spans(1);
        let second = document.spans(1);
        assert_eq!(first, second);
        for _ in 0..100 {
            document.spans(1);
        }
        assert_eq!(
            document.span_cache().entries.len(),
            1,
            "repeated calls reuse one entry per line"
        );

        for index in 0..document.line_count() {
            document.spans(index);
        }
        let cache = document.span_cache();
        assert!(cache.entries.len() <= SPAN_CACHE_LINES);
        assert!(cache.total_spans <= SPAN_CACHE_SPANS);
    }

    #[test]
    fn document_stays_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<Document>();
    }

    #[test]
    fn json_formatting_is_idempotent_and_stable_for_valid_random_documents() {
        let mut rng = Rng(0xDEAD_BEEF_CAFE_F00D);
        for _ in 0..500 {
            let json = random_json(&mut rng, 0);
            let once = Document::from_text(Kind::Json, &json);
            let twice = Document::from_text(Kind::Json, once.text());
            assert_eq!(twice.text(), once.text(), "{json}");
            assert!(once.text().lines().count() >= 1);
            assert_spans_cover_lines(&once);
        }
    }

    fn random_json(rng: &mut Rng, depth: usize) -> String {
        match rng.next() % if depth > 3 { 4 } else { 6 } {
            0 => "\"s\\n\\u00e9 é\"".to_string(),
            1 => format!("{}", rng.next() as i64 - 1000),
            2 => "true".to_string(),
            3 => "null".to_string(),
            4 => {
                let items: Vec<String> = (0..rng.next() % 4)
                    .map(|_| random_json(rng, depth + 1))
                    .collect();
                format!("[{}]", items.join(","))
            }
            _ => {
                let items: Vec<String> = (0..rng.next() % 4)
                    .map(|index| format!("\"k{index}\":{}", random_json(rng, depth + 1)))
                    .collect();
                format!("{{{}}}", items.join(","))
            }
        }
    }
}
