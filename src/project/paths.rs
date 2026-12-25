//! Paths that come from Windows in another form.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The longest path that every Windows program accepts without `\\?\`.
const WINDOWS_MAX_PATH: usize = 260;

/// `fs::canonicalize`, without the `\\?\` that Windows puts before the drive:
/// `C:\a`, not `\\?\C:\a`. It stays when the path needs it.
pub fn canonicalize(path: impl AsRef<Path>) -> io::Result<PathBuf> {
    match fs::canonicalize(path) {
        Ok(path) if cfg!(windows) => Ok(without_verbatim(path)),
        result => result,
    }
}

fn without_verbatim(path: PathBuf) -> PathBuf {
    match path.to_str().and_then(|text| text.strip_prefix(r"\\?\")) {
        Some(rest) if rest.len() < WINDOWS_MAX_PATH && rest.as_bytes().get(1) == Some(&b':') => {
            PathBuf::from(rest)
        }
        _ => path,
    }
}

/// A path as shown to the user: the ones from the project's folder have `/`
/// in every system, as in `axol.toml` and in `axol test <name>`.
pub fn shown_path(path: &Path) -> String {
    let text = path.to_string_lossy().into_owned();

    if cfg!(windows) && path.is_relative() {
        text.replace('\\', "/")
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verbatim_paths() {
        let long = format!(r"\\?\C:\{}", "a".repeat(300));

        for (path, expected) in [
            (r"\\?\C:\a\b", r"C:\a\b"),
            (r"C:\a", r"C:\a"),
            (r"\\?\UNC\server\a", r"\\?\UNC\server\a"),
            (&long, &long),
        ] {
            assert_eq!(
                without_verbatim(PathBuf::from(path)),
                PathBuf::from(expected)
            );
        }
    }
}
