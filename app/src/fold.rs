//! Collapsible blocks for the response body. Only the blocks the user closed are stored; the
//! end of a block is found by scanning its brackets once, when it is closed, so a huge body
//! costs nothing until something is actually folded.
//!
//! The hidden-line total and a prefix index of the merged hidden ranges are rebuilt whenever
//! the blocks change, so a frame maps a visible row to its source line by binary search
//! instead of walking every closed block.

use std::collections::BTreeMap;
use std::sync::Arc;

use apix_format::Document;

#[derive(Default, Clone)]
struct Index {
    /// First line of a closed block -> its last line.
    collapsed: BTreeMap<usize, usize>,
    /// The hidden ranges merged and sorted; overlapping blocks count their lines once.
    ranges: Vec<(usize, usize)>,
    /// Hidden lines through the end of each range, parallel to `ranges`.
    prefix: Vec<usize>,
    /// The visible row each range starts at, parallel to `ranges`.
    row_starts: Vec<usize>,
    hidden: usize,
    /// Bumped by every change, so views keyed on the fold state rebuild.
    version: u64,
}

impl Index {
    fn rebuild(&mut self) {
        self.ranges.clear();
        self.prefix.clear();
        self.row_starts.clear();
        for (start, end) in &self.collapsed {
            if end <= start {
                continue;
            }
            match self.ranges.last_mut() {
                Some((_, last_end)) if *start <= *last_end => *last_end = (*last_end).max(*end),
                _ => self.ranges.push((*start, *end)),
            }
        }
        let mut total = 0;
        for (start, end) in &self.ranges {
            self.row_starts.push(start - total);
            total += end - start;
            self.prefix.push(total);
        }
        self.hidden = total;
        self.version = self.version.wrapping_add(1);
    }

    /// Hidden lines above visible row `row`: every range that starts before it.
    fn hidden_above(&self, row: usize) -> usize {
        let before = self.row_starts.partition_point(|start| row > *start);
        before.checked_sub(1).map_or(0, |last| self.prefix[last])
    }
}

/// A cheap, owned look at one document's folds: a handle on the index, never a copy of it.
#[derive(Clone, Default)]
pub struct FoldSnapshot {
    index: Arc<Index>,
}

impl FoldSnapshot {
    /// Lines hidden by the closed blocks.
    pub fn hidden(&self) -> usize {
        self.index.hidden
    }

    /// Changes whenever the folds change, for view caches.
    pub fn version(&self) -> u64 {
        self.index.version
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.index.collapsed.len()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.index.collapsed.is_empty()
    }

    /// The last line of the block closed on `line`, if any.
    pub fn get(&self, line: usize) -> Option<usize> {
        self.index.collapsed.get(&line).copied()
    }

    /// The source line shown at visible row `index`.
    pub fn source_line(&self, index: usize) -> usize {
        index + self.index.hidden_above(index)
    }

    /// The visible row that shows source line `line`, once it is not hidden.
    pub fn row_of(&self, line: usize) -> usize {
        line.saturating_sub(self.index.hidden_above(line))
    }

    #[cfg(test)]
    pub fn collapsed(&self) -> &BTreeMap<usize, usize> {
        &self.index.collapsed
    }
}

#[derive(Default, Clone)]
pub struct FoldState {
    /// The document the stored blocks belong to: its address and line count, so a new
    /// response never inherits the closed blocks of the previous one.
    document: Option<(usize, usize)>,
    index: Arc<Index>,
}

fn key(document: &Document) -> (usize, usize) {
    (document as *const Document as usize, document.line_count())
}

impl FoldState {
    /// A handle on `document`'s folds; empty for any other document.
    pub fn snapshot_for(&self, document: &Document) -> FoldSnapshot {
        if self.document == Some(key(document)) {
            FoldSnapshot {
                index: self.index.clone(),
            }
        } else {
            FoldSnapshot::default()
        }
    }

    /// Closes the block opened on `line`, or reopens it when it was closed.
    pub fn toggle(&mut self, document: &Document, line: usize) {
        self.adopt(document);
        let index = Arc::make_mut(&mut self.index);
        if index.collapsed.remove(&line).is_some() {
            index.rebuild();
            return;
        }
        // A line inside an already closed block is not on screen, so it cannot be closed.
        if index
            .collapsed
            .iter()
            .any(|(start, end)| *start < line && line <= *end)
        {
            return;
        }
        if let Some(end) = block_end(document, line) {
            index.collapsed.insert(line, end);
            index.rebuild();
        }
    }

    /// Closes every outermost foldable block, so only their opening lines stay visible.
    pub fn fold_all(&mut self, document: &Document) {
        self.adopt(document);
        let index = Arc::make_mut(&mut self.index);
        let mut line = 0;
        while line < document.line_count() {
            let end = is_foldable(document.line(line))
                .then(|| block_end(document, line))
                .flatten();
            match end {
                Some(end) => {
                    index.collapsed.insert(line, end);
                    line = end + 1;
                }
                None => line += 1,
            }
        }
        index.rebuild();
    }

    /// Reopens every closed block hiding `line`, so a find hit inside one becomes visible.
    /// Returns whether anything was reopened.
    pub fn reveal(&mut self, document: &Document, line: usize) -> bool {
        self.adopt(document);
        let index = Arc::make_mut(&mut self.index);
        let before = index.collapsed.len();
        index
            .collapsed
            .retain(|start, end| !(*start < line && line <= *end));
        if index.collapsed.len() == before {
            return false;
        }
        index.rebuild();
        true
    }

    /// Reopens every closed block.
    pub fn unfold_all(&mut self) {
        let index = Arc::make_mut(&mut self.index);
        if index.collapsed.is_empty() {
            return;
        }
        index.collapsed.clear();
        index.rebuild();
    }

    /// Points the state at `document`, forgetting another document's blocks.
    fn adopt(&mut self, document: &Document) {
        if self.document != Some(key(document)) {
            self.document = Some(key(document));
            self.index = Arc::default();
        }
    }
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

    fn visible(document: &Document, folds: &FoldState) -> Vec<usize> {
        let snapshot = folds.snapshot_for(document);
        (0..document.line_count() - snapshot.hidden())
            .map(|index| snapshot.source_line(index))
            .collect()
    }

    #[test]
    fn a_block_is_hidden_between_its_first_and_last_line() {
        let document = json("{\n  \"a\": [\n    1,\n    2\n  ],\n  \"b\": 3\n}");
        let mut folds = FoldState::default();
        folds.toggle(&document, 0);
        let snapshot = folds.snapshot_for(&document);
        assert_eq!(snapshot.get(0), Some(6));
        assert_eq!(snapshot.hidden(), 6);
    }

    #[test]
    fn visible_rows_skip_the_hidden_lines() {
        let document = json("{\n  \"a\": [\n    1,\n    2\n  ],\n  \"b\": 3\n}");
        let mut folds = FoldState::default();
        folds.toggle(&document, 0);
        assert_eq!(visible(&document, &folds), vec![0]);
    }

    #[test]
    fn two_closed_blocks_map_independently() {
        let document = json("{\n  \"a\": {\n    1\n  },\n  \"b\": {\n    2\n  }\n}");
        let mut folds = FoldState::default();
        folds.toggle(&document, 1);
        folds.toggle(&document, 4);
        let snapshot = folds.snapshot_for(&document);
        assert_eq!(snapshot.hidden(), 4);
        assert_eq!(visible(&document, &folds), vec![0, 1, 4, 7]);
    }

    #[test]
    fn overlapping_blocks_hide_their_lines_once() {
        let document = json("{\n  \"a\": [\n    1\n  ]\n}");
        let mut folds = FoldState::default();
        folds.toggle(&document, 1);
        folds.toggle(&document, 0);
        let snapshot = folds.snapshot_for(&document);
        assert_eq!(snapshot.len(), 2);
        assert_eq!(snapshot.hidden(), 4, "lines 1..=4, counted once");
        assert_eq!(visible(&document, &folds), vec![0]);
    }

    #[test]
    fn a_row_inside_a_hidden_range_maps_by_its_prefix() {
        let document = json("{\n  \"a\": [\n    1,\n    2\n  ],\n  \"b\": 3\n}");
        let mut folds = FoldState::default();
        folds.toggle(&document, 0);
        let snapshot = folds.snapshot_for(&document);
        assert_eq!(snapshot.source_line(0), 0);
        assert_eq!(snapshot.source_line(1), 7, "the row after the block");
    }

    #[test]
    fn the_version_changes_with_every_fold_change() {
        let document = json("{\n  \"a\": {\n    1\n  }\n}");
        let mut folds = FoldState::default();
        let before = folds.snapshot_for(&document).version();
        folds.toggle(&document, 0);
        let closed = folds.snapshot_for(&document).version();
        folds.toggle(&document, 0);
        let reopened = folds.snapshot_for(&document).version();
        assert!(closed != before && reopened != closed);
    }

    #[test]
    fn fold_all_closes_the_outermost_blocks_and_unfold_all_reopens() {
        let document = json("{\n  \"a\": {\n    1\n  },\n  \"b\": {\n    2\n  }\n}");
        let mut folds = FoldState::default();
        folds.fold_all(&document);
        let snapshot = folds.snapshot_for(&document);
        assert_eq!(snapshot.get(0), Some(7));
        assert_eq!(snapshot.hidden(), 7);
        folds.unfold_all();
        assert!(folds.snapshot_for(&document).is_empty());
    }

    #[test]
    fn fold_all_skips_the_inside_of_a_block_it_already_closed() {
        let document = json("{\n  \"a\": [\n    1,\n    2\n  ],\n  \"b\": [\n    3\n  ]\n}");
        let mut folds = FoldState::default();
        folds.fold_all(&document);
        let snapshot = folds.snapshot_for(&document);
        assert_eq!(snapshot.len(), 1);
        assert_eq!(snapshot.get(0), Some(8));
    }

    #[test]
    fn reveal_reopens_the_block_hiding_a_line() {
        let document = json("{\n  \"a\": [\n    1,\n    2\n  ]\n}");
        let mut folds = FoldState::default();
        folds.toggle(&document, 0);
        let snapshot = folds.snapshot_for(&document);
        assert_eq!(snapshot.hidden(), 5);
        assert_eq!(snapshot.row_of(0), 0);

        assert!(folds.reveal(&document, 3));
        assert!(folds.snapshot_for(&document).is_empty());
        assert_eq!(folds.snapshot_for(&document).row_of(3), 3);
        assert!(!folds.reveal(&document, 3), "nothing left to reopen");
    }

    #[test]
    fn a_second_document_starts_unfolded() {
        let first = json("{\n  \"a\": 1\n}");
        let second = json("{\n  \"b\": 2\n}");
        let mut folds = FoldState::default();
        folds.toggle(&first, 0);
        assert!(folds.snapshot_for(&first).get(0).is_some());
        assert!(folds.snapshot_for(&second).is_empty());
        folds.toggle(&second, 0);
        assert!(folds.snapshot_for(&first).is_empty());
        assert!(folds.snapshot_for(&second).get(0).is_some());
    }

    #[test]
    fn a_line_inside_a_closed_block_cannot_be_closed_again() {
        let document = json("{\n  \"a\": [\n    1\n  ]\n}");
        let mut folds = FoldState::default();
        folds.toggle(&document, 0);
        folds.toggle(&document, 1);
        let snapshot = folds.snapshot_for(&document);
        assert_eq!(snapshot.len(), 1);
        assert_eq!(snapshot.get(0), Some(4));
    }

    #[test]
    fn toggling_twice_reopens() {
        let document = json("{\n  \"a\": 1\n}");
        let mut folds = FoldState::default();
        folds.toggle(&document, 0);
        folds.toggle(&document, 0);
        assert!(folds.snapshot_for(&document).is_empty());
    }

    #[test]
    fn brackets_inside_strings_do_not_count() {
        assert!(!is_foldable("  \"a\": \"{[(\","));
        assert!(is_foldable("  \"a\": ["));
        let document = json("{\n  \"brace\": \"}\",\n  \"tail\": 1\n}");
        let mut folds = FoldState::default();
        folds.toggle(&document, 0);
        assert_eq!(folds.snapshot_for(&document).get(0), Some(3));
    }

    #[test]
    fn a_one_line_block_is_not_foldable() {
        assert!(!is_foldable("  \"a\": [1, 2],"));
        assert!(!is_foldable("  \"a\": 1,"));
    }
}
