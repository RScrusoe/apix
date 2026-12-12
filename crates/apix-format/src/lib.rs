//! Response body preparation for a virtualized, highlighted viewer. Everything here is pure;
//! `Document::prepare` is meant for a worker thread, `line`/`spans` for the UI thread.

mod detect;
mod document;
mod hex;
mod json;
mod line_state;
mod markup;

use std::ops::Range;

pub use detect::detect;
pub use document::Document;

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
