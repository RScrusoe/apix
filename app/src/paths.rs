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

    pub fn environments_file(&self, collection: &str) -> PathBuf {
        self.app_support
            .join("environments")
            .join(format!("{}.toml", apix_store::slugify(collection)))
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

    /// Deleted requests and folders wait here until the retention period ends.
    pub fn trash_root(&self) -> PathBuf {
        self.app_support.join("trash")
    }

    /// User-editable theme JSON files.
    pub fn themes_dir(&self) -> PathBuf {
        self.app_support.join("themes")
    }

    pub fn theme_file(&self) -> PathBuf {
        self.themes_dir().join("theme.toml")
    }

    /// The theme file from before the TOML format; read once so an old customization survives.
    pub fn legacy_theme_file(&self) -> PathBuf {
        self.themes_dir().join("theme.json")
    }

    /// The global log of sent requests and their responses.
    pub fn request_history_file(&self) -> PathBuf {
        self.app_support.join("request-history.json")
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

    #[test]
    fn environments_live_outside_collection_folders() {
        let paths = Paths::under(Path::new("/tmp/x"));
        assert_eq!(
            paths.environments_file("My Store"),
            Path::new("/tmp/x/environments/my-store.toml")
        );
    }

    #[test]
    fn theme_trash_history_and_log_files_share_the_app_support_root() {
        let paths = Paths::under(Path::new("/tmp/x"));
        assert_eq!(paths.theme_file(), Path::new("/tmp/x/themes/theme.toml"));
        assert_eq!(
            paths.legacy_theme_file(),
            Path::new("/tmp/x/themes/theme.json")
        );
        assert_eq!(paths.trash_root(), Path::new("/tmp/x/trash"));
        assert_eq!(paths.history_root(), Path::new("/tmp/x/history"));
        assert_eq!(
            paths.request_history_file(),
            Path::new("/tmp/x/request-history.json")
        );
        assert_eq!(
            paths.collection_dir("Scratch"),
            Path::new("/tmp/x/collections/Scratch")
        );
    }

    #[test]
    fn a_folder_history_dir_mirrors_the_folder_path() {
        let paths = Paths::under(Path::new("/tmp/x"));
        assert_eq!(
            paths.history_dir("Scratch", "users/admin"),
            Path::new("/tmp/x/history/Scratch/users/admin")
        );
        assert_eq!(
            paths.history_file("Scratch", "top.toml"),
            Path::new("/tmp/x/history/Scratch/top.json")
        );
        assert_eq!(
            paths.history_file("Scratch", "already.json"),
            Path::new("/tmp/x/history/Scratch/already.json.json"),
            "only the .toml extension is replaced"
        );
    }

    #[test]
    fn system_paths_sit_under_the_home_application_support_dir() {
        let Some(paths) = Paths::system() else {
            return;
        };
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap();
        assert_eq!(
            paths.workspace(),
            home.join("Library/Application Support/apix/collections")
        );
    }
}
