//! A tiny, fast Markdown subset for the AI transcript: headings, paragraphs, lists, fenced
//! code, tables, rules, and bold/italic/inline-code/link spans.
//!
//! No dependencies and one pass over the text, because model output can be long and this runs
//! while the panel is open. Nothing here runs at startup.

/// A parsed document, in source order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Document {
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Paragraph(Inline),
    Heading {
        level: u8,
        content: Inline,
    },
    Code {
        language: String,
        text: String,
    },
    List {
        ordered: bool,
        items: Vec<Inline>,
    },
    Table {
        header: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    Rule,
}

/// Text plus the byte ranges that carry a style.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Inline {
    pub text: String,
    pub spans: Vec<Span>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub style: Style,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Bold,
    Italic,
    Code,
    Link,
}

impl Inline {
    fn push(&mut self, text: &str) {
        self.text.push_str(text);
    }

    fn push_styled(&mut self, text: &str, style: Style) {
        if text.is_empty() {
            return;
        }
        let start = self.text.len();
        self.text.push_str(text);
        self.spans.push(Span {
            start,
            end: self.text.len(),
            style,
        });
    }
}

pub fn parse(source: &str) -> Document {
    let mut blocks = Vec::new();
    let mut lines = source.lines().peekable();
    while let Some(line) = lines.next() {
        let line = line.trim_end();
        if line.trim().is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("```") {
            let language = rest.trim().to_string();
            let mut text = String::new();
            for line in lines.by_ref() {
                if line.trim_end().starts_with("```") {
                    break;
                }
                text.push_str(line);
                text.push('\n');
            }
            blocks.push(Block::Code { language, text });
            continue;
        }
        if let Some(level) = heading_level(line) {
            let content = inline(line.trim_start_matches('#').trim_start());
            blocks.push(Block::Heading { level, content });
            continue;
        }
        if is_rule(line) {
            blocks.push(Block::Rule);
            continue;
        }
        if line.starts_with('|') {
            let mut raw = vec![line.to_string()];
            while let Some(next) = lines.peek() {
                let next = next.trim_end();
                if !next.starts_with('|') {
                    break;
                }
                raw.push(next.to_string());
                lines.next();
            }
            match table(&raw) {
                Some(block) => blocks.push(block),
                None => blocks.push(Block::Paragraph(inline(&raw.join(" ")))),
            }
            continue;
        }
        if let Some((ordered, first)) = list_item(line) {
            let mut items = vec![inline(first)];
            while let Some(next) = lines.peek() {
                let next = next.trim_end();
                match list_item(next) {
                    Some((kind, text)) if kind == ordered => {
                        items.push(inline(text));
                        lines.next();
                    }
                    _ => break,
                }
            }
            blocks.push(Block::List { ordered, items });
            continue;
        }
        let mut text = line.trim().to_string();
        while let Some(next) = lines.peek() {
            let next = next.trim_end();
            if next.trim().is_empty() || starts_block(next) {
                break;
            }
            text.push(' ');
            text.push_str(next.trim());
            lines.next();
        }
        blocks.push(Block::Paragraph(inline(&text)));
    }
    Document { blocks }
}

fn heading_level(line: &str) -> Option<u8> {
    let hashes = line.chars().take_while(|c| *c == '#').count();
    if (1..=6).contains(&hashes) && line[hashes..].starts_with(' ') {
        Some(hashes as u8)
    } else {
        None
    }
}

fn is_rule(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.len() >= 3
        && trimmed
            .chars()
            .all(|c| c == '-' || c == '*' || c == '_' || c == ' ')
        && trimmed.chars().filter(|c| *c != ' ').count() >= 3
        && {
            let mut marks = trimmed.chars().filter(|c| *c != ' ');
            let first = marks.next();
            first.is_some() && marks.all(|c| Some(c) == first)
        }
}

fn list_item(line: &str) -> Option<(bool, &str)> {
    let trimmed = line.trim_start();
    for marker in ["- ", "* ", "+ "] {
        if let Some(rest) = trimmed.strip_prefix(marker) {
            return Some((false, rest));
        }
    }
    let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 {
        let rest = &trimmed[digits..];
        if let Some(rest) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
            return Some((true, rest));
        }
    }
    None
}

fn starts_block(line: &str) -> bool {
    line.starts_with("```")
        || line.starts_with('|')
        || heading_level(line).is_some()
        || is_rule(line)
        || list_item(line).is_some()
}

fn table(lines: &[String]) -> Option<Block> {
    if lines.len() < 2 {
        return None;
    }
    let separator = &lines[1];
    if !separator
        .chars()
        .all(|c| matches!(c, '|' | '-' | ':' | ' '))
        || !separator.contains('-')
    {
        return None;
    }
    Some(Block::Table {
        header: cells(&lines[0]),
        rows: lines[2..].iter().map(|line| cells(line)).collect(),
    })
}

fn cells(line: &str) -> Vec<String> {
    line.trim()
        .trim_matches('|')
        .split('|')
        .map(|cell| cell.trim().to_string())
        .collect()
}

/// Inline styles: `**bold**`, `_bold_`, `*italic*`, `` `code` `` and `[label](url)` -> label.
fn inline(source: &str) -> Inline {
    let mut out = Inline::default();
    let mut rest = source;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("**")
            && let Some(end) = after.find("**")
        {
            out.push_styled(&after[..end], Style::Bold);
            rest = &after[end + 2..];
            continue;
        }
        if let Some(after) = rest.strip_prefix("__")
            && let Some(end) = after.find("__")
        {
            out.push_styled(&after[..end], Style::Bold);
            rest = &after[end + 2..];
            continue;
        }
        if let Some(after) = rest.strip_prefix('`')
            && let Some(end) = after.find('`')
        {
            out.push_styled(&after[..end], Style::Code);
            rest = &after[end + 1..];
            continue;
        }
        if let Some(after) = rest.strip_prefix('[')
            && let Some(close) = after.find("](")
            && let Some(end) = after[close + 2..].find(')')
        {
            out.push_styled(&after[..close], Style::Link);
            rest = &after[close + 2 + end + 1..];
            continue;
        }
        if let Some(marker) = rest.chars().next()
            && (marker == '*' || marker == '_')
        {
            let after = &rest[1..];
            if let Some(end) = after.find(marker)
                && end > 0
                && !after[..end].starts_with(' ')
            {
                out.push_styled(&after[..end], Style::Italic);
                rest = &after[end + 1..];
                continue;
            }
        }
        let ch = rest.chars().next().unwrap_or_default();
        out.push(&ch.to_string());
        rest = &rest[ch.len_utf8()..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_of(inline: &Inline) -> &str {
        &inline.text
    }

    #[test]
    fn headings_carry_their_level_and_text() {
        let doc = parse("# One\n\n### Three");
        assert_eq!(
            doc.blocks,
            vec![
                Block::Heading {
                    level: 1,
                    content: Inline {
                        text: "One".into(),
                        spans: vec![]
                    }
                },
                Block::Heading {
                    level: 3,
                    content: Inline {
                        text: "Three".into(),
                        spans: vec![]
                    }
                },
            ]
        );
        // A hash without a space is not a heading.
        assert_eq!(
            parse("#nope").blocks,
            vec![Block::Paragraph(Inline {
                text: "#nope".into(),
                spans: vec![]
            })]
        );
    }

    #[test]
    fn a_fenced_block_keeps_its_lines_and_language() {
        let doc = parse("```json\n{\n  \"a\": 1\n}\n```\nafter");
        assert_eq!(
            doc.blocks[0],
            Block::Code {
                language: "json".into(),
                text: "{\n  \"a\": 1\n}\n".into(),
            }
        );
        assert_eq!(text_of(&paragraph(&doc, 1)), "after");
    }

    #[test]
    fn an_unterminated_fence_runs_to_the_end() {
        let doc = parse("```\nline");
        assert_eq!(
            doc.blocks,
            vec![Block::Code {
                language: String::new(),
                text: "line\n".into()
            }]
        );
    }

    #[test]
    fn paragraphs_merge_soft_wrapped_lines() {
        let doc = parse("first line\nsecond line\n\nnext");
        assert_eq!(doc.blocks.len(), 2);
        assert_eq!(text_of(&paragraph(&doc, 0)), "first line second line");
        assert_eq!(text_of(&paragraph(&doc, 1)), "next");
    }

    #[test]
    fn bold_italic_code_and_links_become_spans() {
        let line = inline("a **b** *c* `d` [e](https://x) f");
        assert_eq!(line.text, "a b c d e f");
        let styles: Vec<_> = line.spans.iter().map(|span| span.style).collect();
        assert_eq!(
            styles,
            vec![Style::Bold, Style::Italic, Style::Code, Style::Link]
        );
        let bold = &line.spans[0];
        assert_eq!(&line.text[bold.start..bold.end], "b");
        let link = &line.spans[3];
        assert_eq!(&line.text[link.start..link.end], "e");
    }

    #[test]
    fn an_unclosed_marker_stays_literal() {
        let line = inline("a **b and `c");
        assert_eq!(line.text, "a **b and `c");
        assert!(line.spans.is_empty());
    }

    #[test]
    fn bullets_and_numbers_become_lists() {
        let doc = parse("- one\n- two\n\n1. first\n2. second");
        assert_eq!(
            doc.blocks,
            vec![
                Block::List {
                    ordered: false,
                    items: vec![inline("one"), inline("two")]
                },
                Block::List {
                    ordered: true,
                    items: vec![inline("first"), inline("second")]
                },
            ]
        );
    }

    #[test]
    fn a_pipe_table_needs_a_separator_row() {
        let doc = parse("| A | B |\n|---|---|\n| 1 | 2 |\n| 3 | 4 |");
        assert_eq!(
            doc.blocks,
            vec![Block::Table {
                header: vec!["A".into(), "B".into()],
                rows: vec![vec!["1".into(), "2".into()], vec!["3".into(), "4".into()]],
            }]
        );
        // Without the separator it stays a paragraph.
        assert!(matches!(
            parse("| A | B |\n| 1 | 2 |").blocks[0],
            Block::Paragraph(_)
        ));
    }

    #[test]
    fn rules_are_their_own_block() {
        assert_eq!(parse("---").blocks, vec![Block::Rule]);
        assert_eq!(parse("a\n***\nb").blocks.len(), 3);
    }

    #[test]
    fn empty_input_is_an_empty_document() {
        assert_eq!(parse(""), Document::default());
        assert_eq!(parse("\n \n"), Document::default());
    }

    fn paragraph(doc: &Document, index: usize) -> Inline {
        match doc.blocks.get(index) {
            Some(Block::Paragraph(inline)) => inline.clone(),
            other => panic!("expected a paragraph, got {other:?}"),
        }
    }
}
