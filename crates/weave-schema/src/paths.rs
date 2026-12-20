//! The user's home folder and `~/` paths on every platform.

use std::path::PathBuf;

/// The user's home folder: `%USERPROFILE%` on Windows, `$HOME` elsewhere
/// (each falls back to the other, e.g. `HOME` set by Git Bash).
pub fn user_home() -> Option<PathBuf> {
    let vars: [&str; 2] = if cfg!(windows) {
        ["USERPROFILE", "HOME"]
    } else {
        ["HOME", "USERPROFILE"]
    };
    vars.iter()
        .filter_map(std::env::var_os)
        .find(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// The rest of a path that starts with `~/` (or `~\` on Windows).
pub fn strip_tilde(p: &str) -> Option<&str> {
    p.strip_prefix("~/")
        .or_else(|| cfg!(windows).then(|| p.strip_prefix("~\\")).flatten())
}

/// Expand a leading `~/` to the home folder; other paths are returned as is.
pub fn expand_tilde(p: &str) -> PathBuf {
    match (strip_tilde(p), user_home()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(p),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tilde() {
        assert_eq!(strip_tilde("~/a/b"), Some("a/b"));
        assert_eq!(strip_tilde("a/~/b"), None);
        assert_eq!(expand_tilde("/abs"), PathBuf::from("/abs"));
        if let Some(home) = user_home() {
            assert_eq!(expand_tilde("~/x"), home.join("x"));
        }
    }
}
