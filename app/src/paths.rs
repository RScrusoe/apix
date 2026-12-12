//! Where the app keeps things on disk. Injected into `State` so tests and scenes never touch
//! the real home directory.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paths {
    workspace: PathBuf,
    app_support: PathBuf,
}

impl Paths {
    /// `~/Library/Application Support/apix`, with collections in its `collections` folder.
    pub fn system() -> Option<Self> {
        let home = std::env::var_os("HOME").map(PathBuf::from)?;
        Some(Self::under(
            &home
                .join("Library")
                .join("Application Support")
                .join("apix"),
        ))
    }

    pub fn under(app_support: &Path) -> Self {
        Self {
            workspace: app_support.join("collections"),
            app_support: app_support.to_path_buf(),
        }
    }

    pub fn workspace(&self) -> &Path {
        &self.workspace
    }

    pub fn preferences_file(&self) -> PathBuf {
        self.app_support.join("preferences.toml")
    }

    pub fn collection_dir(&self, collection: &str) -> PathBuf {
        self.workspace.join(collection)
    }

    /// Histories live beside the collections, never inside them, so syncing a collection
    /// folder does not carry response bodies along.
    pub fn history_file(&self, collection: &str, request_rel: &str) -> PathBuf {
        let rel = request_rel.strip_suffix(".toml").unwrap_or(request_rel);
        self.history_dir(collection, "").join(format!("{rel}.json"))
    }

    pub fn history_root(&self) -> PathBuf {
        self.app_support.join("history")
    }

    /// Everything recorded under a collection (`rel` empty) or one of its folders.
    pub fn history_dir(&self, collection: &str, folder_rel: &str) -> PathBuf {
        self.app_support
            .join("history")
            .join(collection)
            .join(folder_rel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_hangs_off_the_injected_root() {
        let paths = Paths::under(Path::new("/tmp/x"));
        assert_eq!(paths.workspace(), Path::new("/tmp/x/collections"));
        assert_eq!(
            paths.preferences_file(),
            Path::new("/tmp/x/preferences.toml")
        );
    }

    #[test]
    fn history_mirrors_the_request_path_outside_the_collection() {
        let paths = Paths::under(Path::new("/tmp/x"));
        assert_eq!(
            paths.history_file("Scratch", "users/list.toml"),
            Path::new("/tmp/x/history/Scratch/users/list.json")
        );
    }
}
