use std::collections::HashSet;

const FALLBACK: &str = "untitled";

/// Lowercase, filesystem-safe name. Underscore is dropped on purpose so a slug can never equal
/// the reserved `_folder` file.
pub fn slugify(name: &str) -> String {
    let mut slug = String::with_capacity(name.len());
    let mut pending_dash = false;
    for ch in name.chars() {
        if ch.is_alphanumeric() {
            if pending_dash && !slug.is_empty() {
                slug.push('-');
            }
            pending_dash = false;
            slug.extend(ch.to_lowercase());
        } else {
            pending_dash = true;
        }
    }
    if slug.is_empty() {
        FALLBACK.to_string()
    } else {
        slug
    }
}

/// First free slug for `name`: `base`, `base-2`, `base-3`... `taken` holds lowercase slugs.
pub fn unique_slug(name: &str, taken: &HashSet<String>) -> String {
    first_free(slugify(name), taken)
}

pub(crate) fn first_free(base: String, taken: &HashSet<String>) -> String {
    if !taken.contains(&base.to_lowercase()) {
        return base;
    }
    (2..)
        .map(|n| format!("{base}-{n}"))
        .find(|candidate| !taken.contains(candidate))
        .expect("unbounded range")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugify_collapses_punctuation_and_lowercases() {
        assert_eq!(slugify("Create  User (v2)!"), "create-user-v2");
        assert_eq!(slugify("  --Hello_World--"), "hello-world");
        assert_eq!(slugify("Ünï Cödé"), "ünï-cödé");
    }

    #[test]
    fn slugify_never_returns_empty_or_reserved() {
        assert_eq!(slugify("***"), "untitled");
        assert_eq!(slugify(""), "untitled");
        assert_ne!(slugify("_folder"), "_folder");
    }

    #[test]
    fn unique_slug_appends_counter() {
        let taken: HashSet<String> = ["a", "a-2"].iter().map(|s| s.to_string()).collect();
        assert_eq!(unique_slug("A", &taken), "a-3");
        assert_eq!(unique_slug("b", &taken), "b");
    }

    #[test]
    fn slugify_keeps_digits_and_collapses_leading_and_trailing_dashes() {
        assert_eq!(slugify("-- 200 OK --"), "200-ok");
        assert_eq!(slugify("v1.2.3"), "v1-2-3");
        assert_eq!(slugify("a---b"), "a-b");
    }

    #[test]
    fn slugify_drops_underscores_so_it_cannot_collide_with_folder_meta() {
        assert_eq!(slugify("_folder"), "folder");
        assert_eq!(slugify("_folder.toml"), "folder-toml");
    }

    #[test]
    fn unique_slug_compares_case_insensitively() {
        let taken: HashSet<String> = ["readme".to_string()].into_iter().collect();
        assert_eq!(unique_slug("README", &taken), "readme-2");
    }

    #[test]
    fn first_free_starts_at_two_and_skips_every_taken_counter() {
        let taken: HashSet<String> = ["x", "x-2", "x-3"].iter().map(|s| s.to_string()).collect();
        assert_eq!(first_free("x".into(), &taken), "x-4");
        assert_eq!(first_free("y".into(), &taken), "y");
    }
}
