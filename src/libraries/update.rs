//! What `axol update` finds in the repositories.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use crate::libraries::git::{AxolRemoteRefs, is_newer};
use crate::libraries::origin::{AxolOrigin, short_commit};
use crate::project::AxolGitReference;

/// Looks up each origin once, and keeps what to tell the user in the end.
#[derive(Debug, Default)]
pub struct AxolUpdate {
    /// By address: a repository is asked only once.
    remotes: BTreeMap<String, AxolRemoteRefs>,
    seen: HashSet<String>,

    pub lines: Vec<String>,
    pub warnings: Vec<String>,
}

impl AxolUpdate {
    /// The commit to use from now on for the library `name`, whose commit in
    /// the lock is `locked`; `None` to keep that one. `user` is the library
    /// that asks for it, `None` for the project.
    pub fn commit(
        &mut self,
        name: &str,
        origin: &AxolOrigin,
        locked: Option<&str>,
        user: Option<&str>,
        dir: &Path,
    ) -> Result<Option<String>, String> {
        // A commit is always the same, with nothing to ask.
        if origin.commit().is_some() || !self.seen.insert(origin.key()) {
            return Ok(None);
        }

        let url = origin.fetch_url();

        if !self.remotes.contains_key(&url) {
            match AxolRemoteRefs::read(&url, dir) {
                Ok(refs) => {
                    self.remotes.insert(url.clone(), refs);
                }

                Err(problem) => {
                    return Err(format!(
                        "failed to update library '{name}' ({}): {problem}",
                        origin.key()
                    ));
                }
            }
        }

        let refs = &self.remotes[&url];

        match origin.reference() {
            AxolGitReference::Branch(branch) => {
                let Some(commit) = refs.branch(branch) else {
                    return Err(format!(
                        "failed to update library '{name}' ({}): the repository has no branch '{branch}'",
                        origin.key()
                    ));
                };

                if let Some(locked) = locked
                    && locked != commit
                {
                    self.lines.push(format!(
                        "{name}: {} -> {}",
                        short_commit(locked),
                        short_commit(commit)
                    ));
                }

                Ok(Some(commit.to_string()))
            }

            AxolGitReference::Version(version) => {
                if let Some(newest) = refs.highest_version()
                    && is_newer(newest, version)
                {
                    let advice = match user {
                        None => format!("{newest} is available: change version in axol.toml"),
                        Some(user) => {
                            format!("{newest} is available, but {user} asks for {version}")
                        }
                    };

                    self.lines.push(format!("{name}: {version} ({advice})"));
                }

                if let Some(locked) = locked {
                    let kept = short_commit(locked);

                    match refs.tag(version) {
                        Some(commit) if commit == locked => {}

                        Some(commit) => self.warnings.push(format!(
                            "{name}: the tag {version} now points to {}, another commit: keeping {kept}, from axol.lock",
                            short_commit(commit)
                        )),

                        None => self.warnings.push(format!(
                            "{name}: the repository no longer has the tag {version}: keeping {kept}, from axol.lock"
                        )),
                    }
                }

                Ok(None)
            }

            AxolGitReference::Commit(_) => Ok(None),
        }
    }
}
