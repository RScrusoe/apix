//! Shared request/response model. No I/O, no UI: every other crate speaks these types.

mod auth;
mod model;
mod response;

pub use auth::{ApiKeyLocation, Auth};
pub use model::{Body, Collection, Item, KeyValue, Method, Part, PartValue, Request};
pub use response::{Response, Size, Timing};
