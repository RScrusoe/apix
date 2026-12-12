use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{path}: {message}")]
    Malformed { path: PathBuf, message: String },
    #[error("cannot write {path}: {message}")]
    Serialize { path: PathBuf, message: String },
    #[error("path must be relative and stay inside the collection: {0}")]
    InvalidPath(PathBuf),
    #[error("not found: {0}")]
    NotFound(PathBuf),
    #[error("cannot move a folder into itself: {0}")]
    MoveIntoSelf(PathBuf),
    #[error("{0} is not a request file")]
    NotARequest(PathBuf),
}

impl StoreError {
    pub(crate) fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        StoreError::Io {
            path: path.into(),
            source,
        }
    }
}

/// A file that was skipped while loading; the rest of the collection still loads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadWarning {
    pub path: PathBuf,
    pub message: String,
}
