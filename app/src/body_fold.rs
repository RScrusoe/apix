//! Read-only folded view of the raw request body. The editable body is a Rune text input,
//! which cannot hide lines, so the folded view renders the same text through the response's
//! document + fold machinery instead. Toggling never touches the text.

use std::cell::RefCell;
use std::sync::Arc;

use apix_format::{Document, Kind};

use crate::fold::FoldState;

/// Whether `content_type` is JSON enough for the folded view.
pub fn is_json(content_type: &str) -> bool {
    content_type.to_ascii_lowercase().contains("json")
}

#[derive(Clone, Default)]
struct Cache {
    content_type: String,
    document: Option<Arc<Document>>,
    folds: FoldState,
}

/// The toggle plus the cached document and folds of one request body. It sits in the draft,
/// so every open tab keeps its own folded view.
#[derive(Clone, Default)]
pub struct BodyFold {
    pub open: bool,
    cache: RefCell<Cache>,
}

impl BodyFold {
    /// The document of `text`, built once and reused until the body changes.
    pub fn document(&self, content_type: &str, text: &str) -> Option<Arc<Document>> {
        if !is_json(content_type) {
            return None;
        }
        let mut cache = self.cache.borrow_mut();
        if cache.document.is_none() || cache.content_type != content_type {
            cache.content_type = content_type.to_owned();
            cache.document = Some(Arc::new(Document::from_text_exact(Kind::Json, text)));
            cache.folds = FoldState::default();
        }
        cache.document.clone()
    }

    /// Forgets the document and its folds; the next view rebuilds them from the current text,
    /// so no fold can point at the wrong lines after an edit.
    pub fn invalidate(&self) {
        let mut cache = self.cache.borrow_mut();
        cache.document = None;
        cache.folds = FoldState::default();
    }

    /// Invalidates only when `text` differs from the cached document, so focus changes (which
    /// Rune reports through the same edit callback) never drop the folds. `Some(true)` means it
    /// dropped the cached view, `Some(false)` that the cached text is unchanged, and `None`
    /// that nothing was cached.
    pub fn refresh(&self, text: &str) -> Option<bool> {
        let mut cache = self.cache.borrow_mut();
        let stale = {
            let document = cache.document.as_ref()?;
            document.text() != text
        };
        if stale {
            cache.document = None;
            cache.folds = FoldState::default();
        }
        Some(stale)
    }

    /// A handle on `document`'s closed blocks, empty for any other document.
    pub fn snapshot(&self, document: &Document) -> crate::fold::FoldSnapshot {
        self.cache.borrow().folds.snapshot_for(document)
    }

    pub fn toggle(&self, document: &Document, line: usize) {
        self.cache.borrow_mut().folds.toggle(document, line);
    }

    pub fn fold_all(&self, document: &Document) {
        self.cache.borrow_mut().folds.fold_all(document);
    }

    pub fn unfold_all(&self) {
        self.cache.borrow_mut().folds.unfold_all();
    }

    /// Reopens the closed block hiding `line`, so a find hit inside it is shown.
    pub fn reveal(&self, document: &Document, line: usize) -> bool {
        self.cache.borrow_mut().folds.reveal(document, line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_json_content_types_fold() {
        assert!(is_json("application/json"));
        assert!(is_json("Application/Problem+JSON"));
        assert!(!is_json("text/plain"));
        assert!(!is_json("application/xml"));
    }

    #[test]
    fn the_document_keeps_the_text_verbatim() {
        let fold = BodyFold::default();
        let text = r#"{"a":[1,2]}"#;
        let document = fold.document("application/json", text).unwrap();
        assert_eq!(document.text(), text);
        assert_eq!(document.line_count(), 1);
    }

    #[test]
    fn folds_survive_reads_and_reset_when_the_body_changes() {
        let fold = BodyFold::default();
        let document = fold
            .document("application/json", "{\n  \"a\": 1\n}")
            .unwrap();
        fold.toggle(&document, 0);
        assert_eq!(fold.snapshot(&document).get(0), Some(2));
        assert_eq!(fold.snapshot(&document).len(), 1, "still closed");

        fold.invalidate();
        let rebuilt = fold
            .document("application/json", "{\n  \"a\": 1\n}")
            .unwrap();
        assert!(
            fold.snapshot(&rebuilt).is_empty(),
            "an edit reopens every block"
        );
    }

    #[test]
    fn a_content_type_change_rebuilds_without_folds() {
        let fold = BodyFold::default();
        let json = fold
            .document("application/json", "{\n  \"a\": 1\n}")
            .unwrap();
        fold.toggle(&json, 0);
        let other = fold
            .document("application/problem+json", "{\n  \"a\": 1\n}")
            .unwrap();
        assert!(fold.snapshot(&other).is_empty());
        assert!(fold.document("text/plain", "{}").is_none());
    }

    #[test]
    fn refresh_drops_folds_only_when_the_text_changed() {
        let fold = BodyFold::default();
        assert_eq!(fold.refresh("anything"), None, "nothing cached yet");
        let document = fold
            .document("application/json", "{\n  \"a\": 1\n}")
            .unwrap();
        fold.toggle(&document, 0);
        assert_eq!(
            fold.refresh("{\n  \"a\": 1\n}"),
            Some(false),
            "an unchanged text (a focus sync) keeps the folds"
        );
        assert_eq!(fold.snapshot(&document).len(), 1);
        assert_eq!(fold.refresh("{\n  \"a\": 2\n}"), Some(true));
        assert!(fold.snapshot(&document).is_empty());
    }

    #[test]
    fn fold_all_and_unfold_all_cover_every_block() {
        let fold = BodyFold::default();
        let document = fold
            .document("application/json", "{\n  \"a\": [\n    1\n  ]\n}")
            .unwrap();
        fold.fold_all(&document);
        assert_eq!(fold.snapshot(&document).len(), 1);
        fold.unfold_all();
        assert!(fold.snapshot(&document).is_empty());
    }
}
