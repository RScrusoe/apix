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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_error_names_the_path_that_failed() {
        let path = PathBuf::from("collections/Scratch/user.toml");
        let cases = [
            StoreError::io(
                &path,
                std::io::Error::new(std::io::ErrorKind::NotFound, "gone"),
            ),
            StoreError::Malformed {
                path: path.clone(),
                message: "bad toml".into(),
            },
            StoreError::Serialize {
                path: path.clone(),
                message: "nope".into(),
            },
            StoreError::InvalidPath(path.clone()),
            StoreError::NotFound(path.clone()),
            StoreError::MoveIntoSelf(path.clone()),
            StoreError::NotARequest(path.clone()),
        ];
        for error in cases {
            let message = error.to_string();
            assert!(
                message.contains("user.toml") || message.contains("Scratch"),
                "{message}"
            );
        }
    }

    #[test]
    fn messages_say_what_went_wrong() {
        assert_eq!(
            StoreError::NotFound("a/b".into()).to_string(),
            "not found: a/b"
        );
        assert_eq!(
            StoreError::NotARequest("a/b".into()).to_string(),
            "a/b is not a request file"
        );
        assert!(
            StoreError::Malformed {
                path: "x.toml".into(),
                message: "expected =".into()
            }
            .to_string()
            .contains("expected =")
        );
    }
}
