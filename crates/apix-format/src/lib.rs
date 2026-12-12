//! Response body preparation for a virtualized, highlighted viewer. API contract is fixed;
//! bodies are stubs until implemented. Everything here is pure and runs off the UI thread.

use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Json,
    Xml,
    Html,
    Text,
    Binary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Token {
    Plain,
    Key,
    String,
    Number,
    Literal,
    Punct,
    Tag,
    Attr,
    Comment,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub range: Range<usize>,
    pub token: Token,
}

/// A prepared body: pretty-printed text plus a line index, so the viewer only touches the
/// lines on screen. Highlighting is computed per visible line, so there is no size cap.
pub struct Document {}

impl Document {
    pub fn prepare(content_type: Option<&str>, body: &[u8]) -> Document {
        let _ = (content_type, body);
        todo!("apix-format prepare")
    }

    pub fn kind(&self) -> Kind {
        todo!()
    }

    /// The pretty text, used for copy and search.
    pub fn text(&self) -> &str {
        todo!()
    }

    pub fn line_count(&self) -> usize {
        todo!()
    }

    pub fn line(&self, index: usize) -> &str {
        let _ = index;
        todo!()
    }

    /// Spans cover the line exactly, in order, ranges in bytes of `line(index)`.
    pub fn spans(&self, index: usize) -> Vec<Span> {
        let _ = index;
        todo!()
    }

    /// Length in chars of the longest line, for horizontal scroll extent.
    pub fn max_line_chars(&self) -> usize {
        todo!()
    }
}

pub fn detect(content_type: Option<&str>, body: &[u8]) -> Kind {
    let _ = (content_type, body);
    todo!()
}
