//! curl command lines to `apix_core::Request` and back.
//!
//! Export is intentionally lossy in a few places (see `to_curl`): the request name, API-key
//! auth (becomes a plain header or query parameter), disabled rows, and a few body corner
//! cases are normalised so that `parse(to_curl(r))` is stable rather than identical.

mod codec;
mod export;
mod httpie;
mod multipart;
mod options;
mod parse;
mod tokenizer;

pub use export::to_curl;
pub use httpie::looks_like_httpie;
pub use parse::{ParseError, Parsed, looks_like_curl, parse};
