//! Runs the installed `git`, always with separate arguments and never
//! through a shell.

use std::io::ErrorKind;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::libraries::lock::is_commit;
use crate::libraries::origin::AxolOrigin;
use crate::project::AxolGitReference;

/// Settings of the user that would change the files, or run something, are
/// turned off.
const SETTINGS: [&str; 6] = [
    "-c",
    "core.autocrlf=false",
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "submodule.recurse=false",
];

/// Variables that point `git` to another repository, set for example when
/// axol runs inside a git hook.
const REPOSITORY_VARIABLES: [&str; 6] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
    "GIT_NAMESPACE",
];

/// Runs `git` in the folder `dir` and returns its output, or its error
/// message.
fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let mut command = Command::new("git");

    command
        .args(SETTINGS)
        .args(args)
        .current_dir(dir)
        // Fail instead of asking for a password.
        .env("GIT_TERMINAL_PROMPT", "0")
        // Messages in English, which `lacks_access` recognizes.
        .env("LC_ALL", "C")
        .stdin(Stdio::null());

    for variable in REPOSITORY_VARIABLES {
        command.env_remove(variable);
    }

    let output = match command.output() {
        Ok(output) => output,

        Err(e) if e.kind() == ErrorKind::NotFound => {
            return Err(
                "git is not installed (or not in PATH): axol uses it to download libraries"
                    .to_string(),
            );
        }

        Err(e) => return Err(format!("failed to run git: {e}")),
    };

    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).trim().to_string());
    }

    let message = String::from_utf8_lossy(&output.stderr).trim().to_string();

    if message.is_empty() {
        Err(format!("git {} failed ({})", args[0], output.status))
    } else if lacks_access(&message) {
        Err(format!("{message}\n{NO_ACCESS}"))
    } else {
        Err(message)
    }
}

const NO_ACCESS: &str =
    "the repository doesn't exist or is private: check the address, or sign in to git";

/// Whether a message of `git` is about a repository that does not exist or
/// that needs credentials. Servers rarely tell one from the other.
fn lacks_access(message: &str) -> bool {
    const SIGNS: [&str; 8] = [
        // https
        "could not read Username",
        "could not read Password",
        "Authentication failed",
        "The requested URL returned error: 401",
        "The requested URL returned error: 403",
        // ssh
        "Permission denied (",
        "Repository not found",
        "does not appear to be a git repository",
    ];

    SIGNS.iter().any(|sign| message.contains(sign))
        || message
            .lines()
            .any(|line| line.starts_with("fatal: repository '") && line.ends_with("' not found"))
}

/// Downloads `origin` to the empty folder `dir`, at `commit` if it is
/// already known. Returns the commit.
pub fn download(origin: &AxolOrigin, commit: Option<&str>, dir: &Path) -> Result<String, String> {
    // No template: it could bring hooks.
    match git(dir, &["init", "--quiet", "--template="]) {
        Ok(_) => {}
        Err(problem) => return Err(problem),
    }

    let url = origin.fetch_url();

    let reference = match (commit, origin.reference()) {
        (Some(commit), _) => return download_commit(&url, commit, dir),
        (None, AxolGitReference::Commit(commit)) => {
            return download_commit(&url, &commit.to_ascii_lowercase(), dir);
        }
        (None, AxolGitReference::Version(name)) => format!("refs/tags/{name}"),
        (None, AxolGitReference::Branch(name)) => format!("refs/heads/{name}"),
    };

    match fetch_one(&url, &reference, dir) {
        Ok(_) => {}
        Err(problem) => return Err(problem),
    }

    // An annotated tag is an object of its own, which points to the commit.
    let commit = match git(dir, &["rev-parse", "--verify", "FETCH_HEAD^{commit}"]) {
        Ok(commit) => commit,
        Err(problem) => return Err(problem),
    };

    if !is_commit(&commit) {
        return Err(format!(
            "unsupported commit '{commit}': only SHA-1 repositories work"
        ));
    }

    checkout("FETCH_HEAD", dir).map(|()| commit)
}

/// Fetches only `reference` (a full name or a commit), without history.
fn fetch_one(url: &str, reference: &str, dir: &Path) -> Result<String, String> {
    git(
        dir,
        &[
            "fetch",
            "--quiet",
            "--depth",
            "1",
            "--no-tags",
            "--no-recurse-submodules",
            url,
            reference,
        ],
    )
}

fn checkout(what: &str, dir: &Path) -> Result<(), String> {
    git(dir, &["checkout", "--quiet", "--detach", what]).map(|_| ())
}

fn download_commit(url: &str, commit: &str, dir: &Path) -> Result<String, String> {
    if fetch_one(url, commit, dir).is_err() {
        // Some servers only give out branches and tags. Any other problem
        // happens again here, and is reported then.
        let all = git(
            dir,
            &[
                "fetch",
                "--quiet",
                "--no-tags",
                "--no-recurse-submodules",
                url,
                "+refs/heads/*:refs/remotes/origin/*",
                "+refs/tags/*:refs/tags/*",
            ],
        );

        if let Err(problem) = all {
            return Err(problem);
        }
    }

    // The digits may also be those of a tag object: only a commit is exact.
    match git(
        dir,
        &["rev-parse", "--verify", &format!("{commit}^{{commit}}")],
    ) {
        Ok(found) if found == commit => {}
        Ok(_) => return Err(format!("'{commit}' is not a commit")),

        Err(problem) => {
            return Err(format!(
                "commit {commit} is not in the repository's branches and tags: {problem}"
            ));
        }
    }

    checkout(commit, dir).map(|()| commit.to_string())
}

/// The branches and tags of a repository, without downloading it.
#[derive(Debug)]
pub struct AxolRemoteRefs {
    /// The output of `git ls-remote --symref`.
    text: String,
}

impl AxolRemoteRefs {
    /// `url` is the one `git` uses; `dir` is only where it runs.
    pub fn read(url: &str, dir: &Path) -> Result<Self, String> {
        match git(
            dir,
            &[
                "ls-remote",
                "--symref",
                url,
                "HEAD",
                "refs/heads/*",
                "refs/tags/*",
            ],
        ) {
            Ok(text) => Ok(Self { text }),
            Err(problem) => Err(problem),
        }
    }

    /// Pairs of a commit (or another reference) and a full name.
    fn lines(&self) -> impl Iterator<Item = (&str, &str)> {
        self.text.lines().filter_map(|line| line.split_once('\t'))
    }

    fn find(&self, full_name: &str) -> Option<&str> {
        self.lines()
            .find(|(target, name)| *name == full_name && !target.starts_with("ref: "))
            .map(|(target, _)| target)
    }

    /// The commit of a branch.
    pub fn branch(&self, name: &str) -> Option<&str> {
        self.find(&format!("refs/heads/{name}"))
    }

    /// The commit of a tag.
    pub fn tag(&self, name: &str) -> Option<&str> {
        // `^{}` is what an annotated tag points to.
        self.find(&format!("refs/tags/{name}^{{}}"))
            .or_else(|| self.find(&format!("refs/tags/{name}")))
    }

    /// The highest tag of the form `vX.Y.Z` or `X.Y.Z`.
    pub fn highest_version(&self) -> Option<&str> {
        self.lines()
            .filter_map(|(_, name)| name.strip_prefix("refs/tags/"))
            .filter_map(|tag| version_number(tag).map(|number| (number, tag)))
            .max()
            .map(|(_, tag)| tag)
    }

    /// What to use when nothing was asked for: the highest version, or else
    /// the default branch.
    pub fn choose(&self) -> Result<AxolGitReference, String> {
        if let Some(tag) = self.highest_version() {
            return Ok(AxolGitReference::Version(tag.to_string()));
        }

        let branch = self
            .lines()
            .filter(|(_, name)| *name == "HEAD")
            .find_map(|(target, _)| target.strip_prefix("ref: refs/heads/"));

        match branch {
            Some(branch) => Ok(AxolGitReference::Branch(branch.to_string())),
            None => Err(
                "the repository has no vX.Y.Z tag and no default branch: choose with --version, --branch or --commit"
                    .to_string(),
            ),
        }
    }
}

/// Whether the tag `candidate` is a higher version than `current`. A tag that
/// is not a version is never compared.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (version_number(candidate), version_number(current)) {
        (Some(candidate), Some(current)) => candidate > current,
        _ => false,
    }
}

/// The numbers of a `vX.Y.Z` or `X.Y.Z` tag.
fn version_number(tag: &str) -> Option<[u64; 3]> {
    let parts: Vec<&str> = tag.strip_prefix('v').unwrap_or(tag).split('.').collect();
    let mut numbers = [0; 3];

    if parts.len() != numbers.len() {
        return None;
    }

    for (number, part) in numbers.iter_mut().zip(parts) {
        if !part.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }

        *number = part.parse().ok()?;
    }

    Some(numbers)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refs(text: &str) -> AxolRemoteRefs {
        AxolRemoteRefs { text: text.into() }
    }

    #[test]
    fn finds_branches_and_tags() {
        let refs = refs(
            "ref: refs/heads/main\tHEAD\na\tHEAD\na\trefs/heads/main\n\
             x\trefs/remotes/o/refs/heads/dev\n\
             b\trefs/tags/v1\nc\trefs/tags/v2\nd\trefs/tags/v2^{}",
        );

        assert_eq!(refs.branch("main"), Some("a"));
        assert_eq!(refs.branch("dev"), None);
        assert_eq!(refs.tag("v1"), Some("b"));
        assert_eq!(refs.tag("v2"), Some("d"));
        assert_eq!(refs.tag("v3"), None);
    }

    #[test]
    fn recognizes_messages_about_access() {
        for message in [
            "fatal: could not read Username for 'https://github.com': terminal prompts disabled",
            "remote: Invalid username or token.\nfatal: Authentication failed for 'https://h/a/'",
            "remote: Not Found\nfatal: repository 'https://h/a/' not found",
            "fatal: unable to access 'https://h/a/': The requested URL returned error: 403",
            "git@h: Permission denied (publickey).\nfatal: Could not read from remote repository.",
            "ERROR: Repository not found.\nfatal: Could not read from remote repository.",
        ] {
            assert!(lacks_access(message), "{message}");
        }

        for message in [
            "fatal: couldn't find remote ref refs/tags/v9",
            "fatal: unable to access 'https://h/a/': Could not resolve host: h",
            "fatal: unable to access 'https://h/a/': The requested URL returned error: 500",
            "Host key verification failed.\nfatal: Could not read from remote repository.",
            "error: unable to create file x: Permission denied",
        ] {
            assert!(!lacks_access(message), "{message}");
        }
    }

    #[test]
    fn newer_versions() {
        assert!(is_newer("v1.10.0", "1.9.0"));
        assert!(!is_newer("v1.0.0", "1.0.0"));
        assert!(!is_newer("v1.0.0", "v2.0.0"));
        assert!(!is_newer("v1.0.0", "stable"));
    }

    #[test]
    fn versions_are_compared_as_numbers() {
        let text = "ref: refs/heads/main\tHEAD\nabc\tHEAD\n\
                    a\trefs/tags/v1.9.0\na\trefs/tags/v1.10.0\na\trefs/tags/v1.10.0^{}\n\
                    a\trefs/tags/1.2.3\na\trefs/tags/v2.0.0-beta\na\trefs/tags/v3\n\
                    a\trefs/tags/v+9.0.0\na\trefs/tags/x/v9.0.0\na\trefs/tags/v9..0";

        assert_eq!(
            refs(text).choose(),
            Ok(AxolGitReference::Version("v1.10.0".into()))
        );
    }

    #[test]
    fn without_versions_the_default_branch_is_used() {
        assert_eq!(
            refs("ref: refs/heads/a/b\tHEAD\nabc\tHEAD\na\trefs/tags/beta").choose(),
            Ok(AxolGitReference::Branch("a/b".into()))
        );
        assert!(refs("").choose().is_err());
        assert!(refs("abc\tHEAD").choose().is_err());
    }
}
