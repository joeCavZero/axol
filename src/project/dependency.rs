//! The `[dependencies]` of an `axol.toml`, one per line:
//!
//! ```toml
//! vec2 = { git = "github:joeCavZero/vec2", version = "v1.0.0" }
//! util = { path = "../util" }
//! draw = { path = "libs/draw.axol" }
//! ```

use super::project::{quote, take_string};

/// A library a project uses, imported with `import("@name")`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AxolDependency {
    pub name: String,
    pub source: AxolDependencySource,
}

/// Where a library comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AxolDependencySource {
    /// A folder or a `.axol` file, relative to the folder of the `axol.toml` that declares it.
    Path(String),

    /// A git repository: `github:owner/repo`, `https://...` or `ssh://...`.
    Git {
        url: String,
        reference: AxolGitReference,
    },
}

/// What to use from a git repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AxolGitReference {
    /// The exact name of a tag.
    Version(String),
    Branch(String),
    /// 40 hexadecimal digits.
    Commit(String),
}

impl AxolDependency {
    /// The dependency's line in an `axol.toml`.
    pub fn to_line(&self) -> String {
        let fields = match &self.source {
            AxolDependencySource::Path(path) => format!("path = {}", quote(path)),

            AxolDependencySource::Git { url, reference } => {
                let (field, value) = match reference {
                    AxolGitReference::Version(name) => ("version", name),
                    AxolGitReference::Branch(name) => ("branch", name),
                    AxolGitReference::Commit(commit) => ("commit", commit),
                };

                format!("git = {}, {field} = {}", quote(url), quote(value))
            }
        };

        format!("{} = {{ {fields} }}", self.name)
    }
}

/// The fields of a dependency as they were written, not checked yet.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AxolSourceFields {
    pub path: Option<String>,
    pub git: Option<String>,
    pub version: Option<String>,
    pub branch: Option<String>,
    pub commit: Option<String>,
}

/// Whether `name` can name a dependency: `a-z`, `0-9`, `_` and `-`, starting
/// with a letter.
pub fn is_dependency_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

/// Parses the two sides of a `name = { field = "value", ... }` line.
pub(super) fn parse_dependency(name: &str, value: &str) -> Result<AxolDependency, String> {
    if !is_dependency_name(name) {
        return Err(format!(
            "invalid dependency name '{name}': use a-z, 0-9, '_' and '-', starting with a letter"
        ));
    }

    let source = match parse_fields(value) {
        Ok(fields) => parse_source(fields),
        Err(problem) => Err(problem),
    };

    match source {
        Ok(source) => Ok(AxolDependency {
            name: name.to_string(),
            source,
        }),

        Err(problem) => Err(format!("dependency '{name}': {problem}")),
    }
}

/// The fields of a `{ field = "value", ... }` table, in order.
fn parse_fields(text: &str) -> Result<Vec<(&str, String)>, String> {
    let mut fields = Vec::new();

    let mut rest = match text.strip_prefix('{') {
        Some(rest) => rest.trim_start(),

        None => {
            return Err(
                "expected '{ field = \"value\", ... }' (name, version, entry and out go before [dependencies])"
                    .to_string(),
            );
        }
    };

    if let Some(after) = rest.strip_prefix('}') {
        return end_of_table(after, fields);
    }

    loop {
        let (field, after) = match rest.split_once('=') {
            Some((field, after)) => (field.trim_end(), after.trim_start()),
            None => return Err("expected 'field = \"value\"'".to_string()),
        };

        let is_field = !field.is_empty()
            && field
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');

        if !is_field {
            return Err("expected 'field = \"value\"'".to_string());
        }

        let (value, after) = match take_string(after) {
            Some((value, after)) => (value, after.trim_start()),

            None => {
                return Err(format!(
                    "the value of '{field}' must be a string in double quotes"
                ));
            }
        };

        fields.push((field, value));

        if let Some(after) = after.strip_prefix(',') {
            rest = after.trim_start();
        } else if let Some(after) = after.strip_prefix('}') {
            return end_of_table(after, fields);
        } else {
            return Err(format!("expected ',' or '}}' after the value of '{field}'"));
        }
    }
}

fn end_of_table<'a>(
    after: &str,
    fields: Vec<(&'a str, String)>,
) -> Result<Vec<(&'a str, String)>, String> {
    if after.trim().is_empty() {
        Ok(fields)
    } else {
        Err("unexpected text after '}'".to_string())
    }
}

fn parse_source(fields: Vec<(&str, String)>) -> Result<AxolDependencySource, String> {
    let mut source = AxolSourceFields::default();

    for (field, value) in fields {
        let slot = match field {
            "path" => &mut source.path,
            "git" => &mut source.git,
            "version" => &mut source.version,
            "branch" => &mut source.branch,
            "commit" => &mut source.commit,

            _ => {
                return Err(format!(
                    "unknown field '{field}' (fields: path, git, version, branch, commit)"
                ));
            }
        };

        if slot.is_some() {
            return Err(format!("'{field}' is set twice"));
        }

        *slot = Some(value);
    }

    source.into_source()
}

impl AxolSourceFields {
    /// Checks the fields and how they are combined.
    pub fn into_source(self) -> Result<AxolDependencySource, String> {
        let Self {
            path,
            git,
            version,
            branch,
            commit,
        } = self;

        let url = match (path, git) {
            (Some(path), None) => {
                if version.is_some() || branch.is_some() || commit.is_some() {
                    return Err("'path' can't be combined with other fields".to_string());
                }

                if path.is_empty() {
                    return Err("'path' must not be empty".to_string());
                }

                return Ok(AxolDependencySource::Path(path));
            }

            (None, Some(url)) => url,

            (Some(_), Some(_)) => {
                return Err("'path' can't be combined with other fields".to_string());
            }

            (None, None) => return Err("needs a 'path' or a 'git' field".to_string()),
        };

        match check_git_url(&url) {
            Ok(()) => {}
            Err(problem) => return Err(problem),
        }

        let reference = match (version, branch, commit) {
            (Some(version), None, None) => match check_ref_name("version", &version) {
                Ok(()) => AxolGitReference::Version(version),
                Err(problem) => return Err(problem),
            },

            (None, Some(branch), None) => match check_ref_name("branch", &branch) {
                Ok(()) => AxolGitReference::Branch(branch),
                Err(problem) => return Err(problem),
            },

            (None, None, Some(commit)) => {
                if commit.len() != 40 || !commit.chars().all(|c| c.is_ascii_hexdigit()) {
                    return Err("'commit' must have 40 hexadecimal digits".to_string());
                }

                AxolGitReference::Commit(commit)
            }

            _ => {
                return Err(
                    "'git' needs exactly one of 'version', 'branch' or 'commit'".to_string()
                );
            }
        };

        Ok(AxolDependencySource::Git { url, reference })
    }
}

/// A tag or branch name, which will be an argument of `git`: it can't look
/// like a flag.
fn check_ref_name(field: &str, name: &str) -> Result<(), String> {
    if name.is_empty() {
        Err(format!("'{field}' must not be empty"))
    } else if name.starts_with('-') {
        Err(format!("'{field}' can't start with '-'"))
    } else if name.chars().any(|c| c.is_whitespace() || c.is_control()) {
        Err(format!("'{field}' can't have spaces or control characters"))
    } else {
        Ok(())
    }
}

/// Checks a repository address. Its errors never show the address, which may
/// hold a password.
pub fn check_git_url(url: &str) -> Result<(), String> {
    let invalid = || {
        Err(
            "'git' must be 'github:owner/repo', 'https://host/repo' or 'ssh://host/repo'"
                .to_string(),
        )
    };

    // A name that `git` or `ssh` can't take for a flag.
    let is_name = |text: &str, others: &str| {
        !text.is_empty()
            && !text.starts_with('-')
            && text
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || others.contains(c))
    };

    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("'git' can't have spaces or control characters".to_string());
    }

    if let Some(repository) = url.strip_prefix("github:") {
        return match repository.split_once('/') {
            Some((owner, repo))
                if is_name(owner, "-_")
                    && is_name(repo, "-_.")
                    && !repo.chars().all(|c| c == '.') =>
            {
                Ok(())
            }

            _ => invalid(),
        };
    }

    let (rest, is_ssh) = match (url.strip_prefix("https://"), url.strip_prefix("ssh://")) {
        (Some(rest), _) => (rest, false),
        (None, Some(rest)) => (rest, true),
        (None, None) => return invalid(),
    };

    let (authority, path) = match rest.find(['/', '?', '#']) {
        Some(end) => rest.split_at(end),
        None => (rest, ""),
    };

    let host = match authority.rsplit_once('@') {
        Some((user, host)) => {
            // Over https, even a user alone may be an access token.
            if !is_ssh || !is_name(user, "-_.") {
                return Err(
                    "'git' can't have a password or token (only 'ssh://user@host/...' can name a user)"
                        .to_string(),
                );
            }

            host
        }

        None => authority,
    };

    if path.contains(['?', '#']) {
        return Err("'git' can't have a '?' or '#' part".to_string());
    }

    if !is_name(host, "-.:[]") || host.starts_with(':') || path.trim_matches('/').is_empty() {
        return invalid();
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(value: &str) -> Result<AxolDependencySource, String> {
        parse_dependency("lib", value).map(|dependency| dependency.source)
    }

    fn git(url: &str) -> Result<AxolDependencySource, String> {
        source(&format!("{{ git = \"{url}\", version = \"v1\" }}"))
    }

    #[test]
    fn parses_every_source() {
        let commit = "0123456789abcdef0123456789ABCDEF01234567";

        let references = [
            (
                "version = \"v1.0.0\"".to_string(),
                AxolGitReference::Version("v1.0.0".into()),
            ),
            (
                "branch = \"feat/x\"".to_string(),
                AxolGitReference::Branch("feat/x".into()),
            ),
            (
                format!("commit = \"{commit}\""),
                AxolGitReference::Commit(commit.into()),
            ),
        ];

        for (field, reference) in references {
            let expected = Ok(AxolDependencySource::Git {
                url: "github:ana/lib".into(),
                reference,
            });

            assert_eq!(
                source(&format!("{{ git = \"github:ana/lib\", {field} }}")),
                expected
            );
            assert_eq!(
                source(&format!("{{{field},git=\"github:ana/lib\"}}")),
                expected
            );
        }

        assert_eq!(
            source("{ path = \"../a, b} # \\\"c\\\" = d\" }"),
            Ok(AxolDependencySource::Path("../a, b} # \"c\" = d".into()))
        );
    }

    #[test]
    fn dependency_names() {
        for name in ["a", "vec2", "my-lib_2"] {
            assert!(is_dependency_name(name), "{name}");
        }

        for name in [
            "", "2d", "_a", "-a", "Vec", "a.b", "a b", "é", "aé", "\"a\"",
        ] {
            let error = parse_dependency(name, "{ path = \"x\" }").unwrap_err();
            assert!(error.contains("invalid dependency name"), "{name}: {error}");
        }
    }

    #[test]
    fn rejects_bad_tables() {
        let cases = [
            ("\"../a\"", "expected '{ field = \"value\", ... }'"),
            ("{}", "needs a 'path' or a 'git' field"),
            ("{ version = \"v1\" }", "needs a 'path' or a 'git' field"),
            ("{ path = \"a\"", "expected ',' or '}'"),
            ("{ path = \"a\" git = \"b\" }", "expected ',' or '}'"),
            ("{ path = \"a\", }", "expected 'field = \"value\"'"),
            ("{ path }", "expected 'field = \"value\"'"),
            ("{ = \"a\" }", "expected 'field = \"value\"'"),
            ("{ path = a }", "the value of 'path' must be a string"),
            ("{ path = \"a }", "the value of 'path' must be a string"),
            ("{ path = \"a\" } x", "unexpected text after '}'"),
            ("{ path = \"\" }", "'path' must not be empty"),
            ("{ path = \"a\", path = \"b\" }", "'path' is set twice"),
            ("{ path = \"a\", tag = \"b\" }", "unknown field 'tag'"),
            (
                "{ path = \"a\", version = \"v1\" }",
                "'path' can't be combined",
            ),
            (
                "{ path = \"a\", git = \"github:a/b\" }",
                "'path' can't be combined",
            ),
            ("{ git = \"github:a/b\" }", "needs exactly one of"),
            (
                "{ git = \"github:a/b\", version = \"v1\", branch = \"main\" }",
                "needs exactly one of",
            ),
            (
                "{ git = \"github:a/b\", commit = \"abc123\" }",
                "40 hexadecimal digits",
            ),
            (
                "{ git = \"github:a/b\", commit = \"g123456789abcdef0123456789abcdef01234567\" }",
                "40 hexadecimal digits",
            ),
        ];

        for (value, expected) in cases {
            let error = source(value).unwrap_err();
            assert!(error.contains(expected), "{value}: {error}");
        }

        for field in ["version", "branch"] {
            for (name, expected) in [
                ("", "must not be empty"),
                ("-x", "can't start with '-'"),
                ("a b", "can't have spaces"),
                ("a\tb", "can't have spaces"),
                ("a\u{7}", "can't have spaces or control"),
            ] {
                let error = source(&format!("{{ git = \"github:a/b\", {field} = \"{name}\" }}"))
                    .unwrap_err();

                assert!(
                    error.contains(&format!("'{field}' {expected}")),
                    "{name:?}: {error}"
                );
            }
        }
    }

    #[test]
    fn git_addresses() {
        for url in [
            "github:joeCavZero/vec2",
            "github:a/b.c",
            "https://gitlab.com/ana/fisica.git",
            "https://host:8443/a",
            "https://host/@scope/a",
            "ssh://host/a.git",
            "ssh://git@host/a.git",
            "ssh://git@host:22/a.git",
        ] {
            assert!(git(url).is_ok(), "{url}: {:?}", git(url));
        }

        for url in [
            "",
            "github:a",
            "github:a/",
            "github:/b",
            "github:a/b/c",
            "github:a/..",
            "http://host/a",
            "git@host:a/b.git",
            "file:///a",
            "../a",
            "https://",
            "https:///a",
            "https://host",
            "https://host/",
            "ssh://-oProxyCommand=x/a",
        ] {
            let error = git(url).unwrap_err();
            assert!(error.contains("'git' must be"), "{url}: {error}");
        }

        for url in [
            "https://ana:secret@host/a",
            "https://secret@host/a",
            "https://x:secret@y@host/a",
            "ssh://git:secret@host/a",
            "ssh://git%3Asecret@host/a",
            "ssh://-secret@host/a",
        ] {
            let error = git(url).unwrap_err();
            assert!(
                error.contains("can't have a password or token"),
                "{url}: {error}"
            );
            assert!(!error.contains("secret"), "{error}");
        }

        for (url, expected) in [
            ("https://host/a?token=secret", "'?' or '#'"),
            ("https://host/a b", "can't have spaces"),
        ] {
            let error = git(url).unwrap_err();
            assert!(error.contains(expected), "{url}: {error}");
            assert!(!error.contains("secret"), "{error}");
        }
    }
}
