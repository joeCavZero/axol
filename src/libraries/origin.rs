//! Where a git library comes from, and where it is kept.

use std::path::PathBuf;

use crate::project::{AxolDependencySource, AxolGitReference, AxolSourceFields};

/// How many digits of the commit name a library's folder.
const COMMIT_DIGITS: usize = 12;

/// A git repository and what to use from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AxolOrigin {
    url: String,
    reference: AxolGitReference,

    /// The repository's folder in `libs/`: its host and path.
    folder: Vec<String>,
}

impl AxolOrigin {
    /// `url` is one accepted in an `axol.toml`.
    pub fn new(url: &str, reference: &AxolGitReference) -> Result<Self, String> {
        // They would have a meaning of their own in what `git fetch` gets.
        if let AxolGitReference::Version(name) | AxolGitReference::Branch(name) = reference
            && name.contains([':', '*', '?', '[', '\\', '^', '~'])
        {
            return Err(format!("'{name}' is not a valid tag or branch name"));
        }

        match repository_folder(url) {
            Ok(folder) => Ok(Self {
                url: url.to_string(),
                reference: reference.clone(),
                folder,
            }),

            Err(problem) => Err(problem),
        }
    }

    /// Reads back a `key()`.
    pub fn from_key(key: &str) -> Result<Self, String> {
        let mut fields = AxolSourceFields::default();

        let (url, reference) = match key.split_once(' ') {
            Some(parts) => parts,
            None => return Err("expected 'repository version=...'".to_string()),
        };

        let (field, value) = match reference.split_once('=') {
            Some((field, value)) => (field, Some(value.to_string())),
            None => (reference, None),
        };

        fields.git = Some(url.to_string());

        match field {
            "version" => fields.version = value,
            "branch" => fields.branch = value,
            "commit" => fields.commit = value,
            _ => return Err(format!("unknown field '{field}'")),
        }

        match fields.into_source() {
            Ok(AxolDependencySource::Git { url, reference }) => Self::new(&url, &reference),
            Ok(AxolDependencySource::Path(_)) => Err("expected a git repository".to_string()),
            Err(problem) => Err(problem),
        }
    }

    pub fn reference(&self) -> &AxolGitReference {
        &self.reference
    }

    /// The tag, the branch or the start of the commit.
    pub fn label(&self) -> String {
        match &self.reference {
            AxolGitReference::Version(name) | AxolGitReference::Branch(name) => name.clone(),
            AxolGitReference::Commit(commit) => {
                short_commit(&commit.to_ascii_lowercase()).to_string()
            }
        }
    }

    /// The commit, when the origin itself names it.
    pub fn commit(&self) -> Option<String> {
        match &self.reference {
            AxolGitReference::Commit(commit) => Some(commit.to_ascii_lowercase()),
            _ => None,
        }
    }

    /// The repository, as in `axol.lock`: `github:joecavzero/vec2`.
    pub fn repository(&self) -> String {
        if self.url.starts_with("github:") {
            self.url.to_ascii_lowercase()
        } else {
            self.url.clone()
        }
    }

    /// The origin's name in `axol.lock`:
    /// `github:joecavzero/vec2 version=v1.0.0`.
    pub fn key(&self) -> String {
        let url = self.repository();

        match &self.reference {
            AxolGitReference::Version(name) => format!("{url} version={name}"),
            AxolGitReference::Branch(name) => format!("{url} branch={name}"),
            AxolGitReference::Commit(commit) => {
                format!("{url} commit={}", commit.to_ascii_lowercase())
            }
        }
    }

    /// However each one writes it.
    pub fn same_repository(&self, other: &Self) -> bool {
        self.folder == other.folder
    }

    /// The address `git` uses.
    pub fn fetch_url(&self) -> String {
        fetch_url(&self.url)
    }

    /// The library's folder for `commit`, inside `libs/`. The same repository
    /// and commit give the same folder, however the origin is written.
    pub fn folder(&self, commit: &str) -> PathBuf {
        let mut folder: PathBuf = self.folder.iter().collect();
        folder.push(short_commit(commit));

        folder
    }
}

/// The start of a commit, as in the name of its folder.
pub fn short_commit(commit: &str) -> &str {
    &commit[..COMMIT_DIGITS.min(commit.len())]
}

/// The address `git` uses for a repository of an `axol.toml`.
pub fn fetch_url(url: &str) -> String {
    match url.strip_prefix("github:") {
        Some(path) => format!("https://github.com/{path}"),
        None => url.to_string(),
    }
}

/// Whether a folder of `libs/` is named after a commit, so it holds a
/// library. No folder of a repository's path is.
pub fn is_commit_folder(name: &str) -> bool {
    name.len() == COMMIT_DIGITS
        && name
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
}

/// The host and path of a repository, as folder names.
fn repository_folder(url: &str) -> Result<Vec<String>, String> {
    let url = fetch_url(url);

    let rest = match url.split_once("://") {
        Some((_, rest)) => rest,
        None => return Err("the repository's address has no host".to_string()),
    };

    let (authority, path) = match rest.split_once('/') {
        Some(parts) => parts,
        None => return Err("the repository's address has no path".to_string()),
    };

    let host = match authority.rsplit_once('@') {
        Some((_, host)) => host,
        None => authority,
    };

    let host = host.to_ascii_lowercase();
    let path = path.strip_suffix(".git").unwrap_or(path);

    let path = if host == "github.com" {
        path.to_ascii_lowercase()
    } else {
        path.to_string()
    };

    let mut folder = Vec::new();

    for part in std::iter::once(host.as_str()).chain(path.split('/')) {
        if matches!(part, "" | "." | "..") {
            return Err("the repository's address has an empty, '.' or '..' part".to_string());
        }

        let mut name: String = part
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                    c
                } else {
                    '_'
                }
            })
            .collect();

        // It would look like a library, and could even be inside one.
        if is_commit_folder(&name) {
            name.push('_');
        }

        folder.push(name);
    }

    Ok(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMMIT: &str = "3f9c2ab81d0423456789abcdef0123456789abcd";

    fn folder(url: &str) -> Result<String, String> {
        AxolOrigin::new(url, &AxolGitReference::Version("v1".into()))
            .map(|origin| origin.folder(COMMIT).to_string_lossy().replace('\\', "/"))
    }

    #[test]
    fn folders() {
        let cases = [
            ("github:Dono/Repo", "github.com/dono/repo"),
            ("https://github.com/Dono/Repo.git", "github.com/dono/repo"),
            ("ssh://git@github.com/dono/repo", "github.com/dono/repo"),
            ("https://GitLab.com/Ana/x.git", "gitlab.com/Ana/x"),
            ("ssh://git@host:22/~ana/a+b", "host_22/_ana/a_b"),
            ("https://host/a/0123456789ab/c", "host/a/0123456789ab_/c"),
        ];

        for (url, expected) in cases {
            assert_eq!(folder(url), Ok(format!("{expected}/3f9c2ab81d04")), "{url}");
        }

        for url in [
            "https://host/a//b",
            "https://host/a/",
            "https://host/./a",
            "https://host/../a",
            "https://host/a/..",
            "https://host/a/.git",
            "https://host/a/...git",
            "https://../a",
        ] {
            assert!(folder(url).is_err(), "{url}: {:?}", folder(url));
        }
    }

    #[test]
    fn keys() {
        let origin = |url: &str, reference| AxolOrigin::new(url, &reference).unwrap();

        let cases = [
            (
                origin(
                    "github:joeCavZero/Vec2",
                    AxolGitReference::Version("V1.0.0".into()),
                ),
                "github:joecavzero/vec2 version=V1.0.0".to_string(),
            ),
            (
                origin(
                    "https://host/Ana/x.git",
                    AxolGitReference::Branch("a=b".into()),
                ),
                "https://host/Ana/x.git branch=a=b".to_string(),
            ),
            (
                origin(
                    "github:a/b",
                    AxolGitReference::Commit(COMMIT.to_uppercase()),
                ),
                format!("github:a/b commit={COMMIT}"),
            ),
        ];

        for (origin, expected) in cases {
            assert_eq!(origin.key(), expected);
            assert_eq!(AxolOrigin::from_key(&expected).unwrap().key(), expected);
        }

        for key in [
            "",
            "github:a/b",
            "github:a/b v1",
            "github:a/b version=",
            "github:a/b tag=v1",
            "../a version=v1",
            "github:a/b commit=123",
        ] {
            assert!(AxolOrigin::from_key(key).is_err(), "{key}");
        }
    }

    #[test]
    fn reference_names_are_not_patterns() {
        for name in ["a:refs/heads/b", "*", "a^", "a~1"] {
            let error =
                AxolOrigin::new("github:a/b", &AxolGitReference::Branch(name.into())).unwrap_err();
            assert!(error.contains("not a valid tag or branch"), "{error}");
        }
    }
}
