//! Maps per-line find hits onto byte ranges of the whole text, so an editable body can
//! highlight and select them.

use std::ops::Range;

/// Start offset of every line, split exactly like `apix_format::Document` does: a trailing
/// newline does not add an empty last line.
pub fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    starts.extend(
        text.bytes()
            .enumerate()
            .filter(|(_, byte)| *byte == b'\n')
            .map(|(at, _)| at + 1)
            .filter(|start| *start < text.len()),
    );
    starts
}

/// The absolute range of every `(line, range within line)` hit, dropping hits that fall
/// outside the text.
pub fn absolute_ranges(text: &str, hits: &[(usize, Range<usize>)]) -> Vec<Range<usize>> {
    let starts = line_starts(text);
    hits.iter()
        .filter_map(|(line, range)| {
            let start = *starts.get(*line)?;
            let from = start + range.start;
            let to = start + range.end;
            (to <= text.len()).then_some(from..to)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_split_like_the_document_index() {
        assert_eq!(line_starts(""), [0]);
        assert_eq!(line_starts("one"), [0]);
        assert_eq!(line_starts("one\ntwo"), [0, 4]);
        assert_eq!(line_starts("one\ntwo\n"), [0, 4]);
        assert_eq!(line_starts("\n\n"), [0, 1]);
    }

    #[test]
    fn hits_become_absolute_ranges() {
        let text = "alpha\nbeta alpha";
        assert_eq!(
            absolute_ranges(text, &[(0, 0..5), (1, 5..10)]),
            [0..5, 11..16]
        );
    }

    #[test]
    fn hits_outside_the_text_are_dropped() {
        let hits = absolute_ranges("one\ntwo", &[(7, 0..3), (1, 1..9), (1, 0..3)]);
        assert_eq!(hits.len(), 1);
        assert_eq!((hits[0].start, hits[0].end), (4, 7));
    }
}
