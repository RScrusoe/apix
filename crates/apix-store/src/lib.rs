//! Folder-based collections as plain files: a directory per folder, one `<slug>.toml` per
//! request, and an optional `_folder.toml` holding the display name and child order.

mod disk;
mod dto;
mod error;
mod load;
mod ops;
mod slug;

pub use error::{LoadWarning, StoreError};
pub use load::{LoadedCollection, PathNode, load_collection};
pub use ops::{
    append_collection, collection_order, create_folder, create_request, delete,
    duplicate_collection, duplicate_folder, duplicate_request, move_item, move_item_between,
    place_collection_after, rename, rename_collection, reorder, save_collection, save_request,
    set_collection_order,
};
pub use slug::{slugify, unique_slug};

#[cfg(test)]
mod tests;
