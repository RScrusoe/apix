//! Collapsible blocks for the response body. Only the blocks the user closed are stored; the
//! end of a block is found by scanning its brackets once, when it is closed, so a huge body
//! costs nothing until something is actually folded.

use std::collections::BTreeMap;

use apix_format::Document;

static EMPTY: BTreeMap<usize, usize> = BTreeMap::new();

#[derive(Default, Clone)]
pub struct FoldState {
    /// The document the stored blocks belong to: its address and line count, so a new
    /// response never inherits the closed blocks of the previous one.
    document: Option<(usize, usize)>,
    /// First line of a closed block -> its last line.
    collapsed: BTreeMap<usize, usize>,
}

fn key(document: &Document) -> (usize, usize) {
    (document as *const Document as usize, document.line_count())
}

impl FoldState {
    /// The closed blocks of `document`; empty for any other document.
    pub fn collapsed_for(&self, document: &Document) -> &BTreeMap<usize, usize> {
        if self.document == Some(key(document)) {
            &self.collapsed
        } else {
            &EMPTY
        }
    }

    /// Closes the block opened on `line`, or reopens it when it was closed.
    pub fn toggle(&mut self, document: &Document, line: usize) {
        self.adopt(document);
        if self.collapsed.remove(&line).is_some() {
            return;
        }
        // A line inside an already closed block is not on screen, so it cannot be closed.
        if self
            .collapsed
            .iter()
            .any(|(start, end)| *start < line && line <= *end)
        {
            return;
        }
        if let Some(end) = block_end(document, line) {
            self.collapsed.insert(line, end);
        }
    }

    /// Closes every outermost foldable block, so only their opening lines stay visible.
    pub fn fold_all(&mut self, document: &Document) {
        self.adopt(document);
        let mut line = 0;
        while line < document.line_count() {
            let end = is_foldable(document.line(line))
                .then(|| block_end(document, line))
                .flatten();
            match end {
                Some(end) => {
                    self.collapsed.insert(line, end);
                    line = end + 1;
                }
                None => line += 1,
            }
        }
    }

    /// Reopens every closed block.
    pub fn unfold_all(&mut self) {
        self.collapsed.clear();
    }

    /// Points the state at `document`, forgetting another document's blocks.
    fn adopt(&mut self, document: &Document) {
        if self.document != Some(key(document)) {
            self.document = Some(key(document));
            self.collapsed.clear();
        }
    }
}

/// Lines hidden by the closed blocks.
pub fn hidden(collapsed: &BTreeMap<usize, usize>) -> usize {
    collapsed
        .iter()
        .map(|(start, end)| end - start)
        .sum::<usize>()
}

/// The source line shown at visible row `index`.
pub fn source_line(index: usize, collapsed: &BTreeMap<usize, usize>) -> usize {
    let mut line = index;
    for (start, end) in collapsed {
        if line > *start {
            line += end - start;
        } else {
            break;
        }
    }
    line
}

/// Whether `line` opens a block that continues on later lines, so it can be folded.
pub fn is_foldable(line: &str) -> bool {
    net_depth(line) > 0
}

/// Bracket depth left open at the end of `line`, counting only brackets outside strings.
fn net_depth(line: &str) -> isize {
    let mut depth = 0;
    let mut in_string = false;
    let mut escaped = false;
    for ch in line.chars() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '{' | '[' => depth += 1,
            '}' | ']' => depth -= 1,
            _ => {}
        }
    }
    depth
}

/// The last line of the block opened on `start`, by bracket counting from that line.
fn block_end(document: &Document, start: usize) -> Option<usize> {
    let mut depth = 0;
    let mut in_string = false;
    let mut escaped = false;
    for line in start..document.line_count() {
        for ch in document.line(line).chars() {
            if in_string {
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == '"' {
                    in_string = false;
                }
                continue;
            }
            match ch {
                '"' => in_string = true,
                '{' | '[' => depth += 1,
                '}' | ']' => {
                    depth -= 1;
                    // A one-line block closes on its own line and has nothing to hide.
                    if depth == 0 && line > start {
                        return Some(line);
                    }
                }
                _ => {}
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use apix_format::Kind;

    use super::*;

    fn json(text: &str) -> Document {
        Document::from_text(Kind::Json, text)
    }

    #[test]
    fn a_block_is_hidden_between_its_first_and_last_line() {
        let document = json("{\n  \"a\": [\n    1,\n    2\n  ],\n  \"b\": 3\n}");
        let mut folds = FoldState::default();
        folds.toggle(&document, 0);
        let collapsed = folds.collapsed_for(&document);
        assert_eq!(collapsed.get(&0), Some(&6));
        assert_eq!(hidden(collapsed), 6);
    }

    #[test]
    fn visible_rows_skip_the_hidden_lines() {
        let document = json("{\n  \"a\": [\n    1,\n    2\n  ],\n  \"b\": 3\n}");
        let mut folds = FoldState::default();
        folds.toggle(&document, 0);
        let collapsed = folds.collapsed_for(&document);
        let visible: Vec<usize> = (0..document.line_count() - hidden(collapsed))
            .map(|index| source_line(index, collapsed))
            .collect();
        assert_eq!(visible, vec![0]);
    }

    #[test]
    fn two_closed_blocks_map_independently() {
        let document = json("{\n  \"a\": {\n    1\n  },\n  \"b\": {\n    2\n  }\n}");
        let mut folds = FoldState::default();
        folds.toggle(&document, 1);
        folds.toggle(&document, 4);
        let collapsed = folds.collapsed_for(&document);
        assert_eq!(hidden(collapsed), 4);
        let visible: Vec<usize> = (0..document.line_count() - hidden(collapsed))
            .map(|index| source_line(index, collapsed))
            .collect();
        assert_eq!(visible, vec![0, 1, 4, 7]);
    }

    #[test]
    fn fold_all_closes_the_outermost_blocks_and_unfold_all_reopens() {
        let document = json("{\n  \"a\": {\n    1\n  },\n  \"b\": {\n    2\n  }\n}");
        let mut folds = FoldState::default();
        folds.fold_all(&document);
        let collapsed = folds.collapsed_for(&document);
        assert_eq!(collapsed.get(&0), Some(&7));
        assert_eq!(hidden(collapsed), 7);
        folds.unfold_all();
        assert!(folds.collapsed_for(&document).is_empty());
    }

    #[test]
    fn fold_all_skips_the_inside_of_a_block_it_already_closed() {
        let document = json("{\n  \"a\": [\n    1,\n    2\n  ],\n  \"b\": [\n    3\n  ]\n}");
        let mut folds = FoldState::default();
        folds.fold_all(&document);
        assert_eq!(folds.collapsed_for(&document).len(), 1);
        assert_eq!(folds.collapsed_for(&document).get(&0), Some(&8));
    }

    #[test]
    fn a_second_document_starts_unfolded() {
        let first = json("{\n  \"a\": 1\n}");
        let second = json("{\n  \"b\": 2\n}");
        let mut folds = FoldState::default();
        folds.toggle(&first, 0);
        assert!(folds.collapsed_for(&first).contains_key(&0));
        assert!(folds.collapsed_for(&second).is_empty());
        folds.toggle(&second, 0);
        assert!(folds.collapsed_for(&first).is_empty());
        assert!(folds.collapsed_for(&second).contains_key(&0));
    }

    #[test]
    fn a_line_inside_a_closed_block_cannot_be_closed_again() {
        let document = json("{\n  \"a\": [\n    1\n  ]\n}");
        let mut folds = FoldState::default();
        folds.toggle(&document, 0);
        folds.toggle(&document, 1);
        let collapsed = folds.collapsed_for(&document);
        assert_eq!(collapsed.len(), 1);
        assert_eq!(collapsed.get(&0), Some(&4));
    }

    #[test]
    fn toggling_twice_reopens() {
        let document = json("{\n  \"a\": 1\n}");
        let mut folds = FoldState::default();
        folds.toggle(&document, 0);
        folds.toggle(&document, 0);
        assert!(folds.collapsed_for(&document).is_empty());
    }

    #[test]
    fn brackets_inside_strings_do_not_count() {
        assert!(!is_foldable("  \"a\": \"{[(\","));
        assert!(is_foldable("  \"a\": ["));
        let document = json("{\n  \"brace\": \"}\",\n  \"tail\": 1\n}");
        let mut folds = FoldState::default();
        folds.toggle(&document, 0);
        assert_eq!(folds.collapsed_for(&document).get(&0), Some(&3));
    }

    #[test]
    fn a_one_line_block_is_not_foldable() {
        assert!(!is_foldable("  \"a\": [1, 2],"));
        assert!(!is_foldable("  \"a\": 1,"));
    }
}
