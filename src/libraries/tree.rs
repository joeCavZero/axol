//! `axol libs`: the libraries of a project as a tree, from what is on disk.

use std::path::{Path, PathBuf};

use crate::libraries::AxolLibraries;
use crate::libraries::origin::AxolOrigin;
use crate::project::{AxolDependency, AxolDependencySource, MANIFEST, find_project, load_project};

/// Shows the libraries of the project around `cwd`. Never uses the network
/// nor writes anything.
pub fn libs(cwd: &Path) -> Result<String, String> {
    let project = match find_project(cwd) {
        Ok(project) => project,
        Err(problem) => return Err(problem),
    };

    let dir = crate::project::canonicalize(&project.root).unwrap_or(project.root);
    let manifest = project.manifest;

    let mut tree = AxolTree {
        installed: AxolLibraries::new(&dir),
        lines: vec![format!("{} {}", manifest.name, manifest.version)],
        open: vec![dir],
    };

    match tree.add(&manifest.dependencies, "") {
        Ok(()) => Ok(tree.lines.join("\n")),
        Err(problem) => Err(problem),
    }
}

struct AxolTree {
    installed: AxolLibraries,
    lines: Vec<String>,

    /// The packages from the project down to the one being shown: finding
    /// one of them again is a cycle.
    open: Vec<PathBuf>,
}

impl AxolTree {
    /// Adds the dependencies of the last package of `open`, after `indent`.
    fn add(&mut self, dependencies: &[AxolDependency], indent: &str) -> Result<(), String> {
        for (index, dependency) in dependencies.iter().enumerate() {
            let (branch, inner) = if index + 1 == dependencies.len() {
                ("└── ", "    ")
            } else {
                ("├── ", "│   ")
            };

            let (mut text, dir) = match self.describe(dependency) {
                Ok(described) => described,
                Err(problem) => return Err(format!("library '{}': {problem}", dependency.name)),
            };

            let dir = dir.filter(|dir| {
                let cycle = self.open.contains(dir);

                if cycle {
                    text.push_str(" (cycle)");
                }

                !cycle
            });

            self.lines.push(format!("{indent}{branch}{text}"));

            let Some(dir) = dir else {
                continue;
            };

            let library = match load_project(&dir) {
                Ok(library) => library,
                Err(problem) => return Err(format!("library '{}': {problem}", dependency.name)),
            };

            self.open.push(dir);

            match self.add(&library.manifest.dependencies, &format!("{indent}{inner}")) {
                Ok(()) => {}
                Err(problem) => return Err(problem),
            }

            self.open.pop();
        }

        Ok(())
    }

    /// The text of a dependency of the last package of `open`, and the
    /// library's folder, if it is there.
    fn describe(&self, dependency: &AxolDependency) -> Result<(String, Option<PathBuf>), String> {
        let name = &dependency.name;

        let (url, reference) = match &dependency.source {
            AxolDependencySource::Path(path) => {
                let dir = match self.open.last() {
                    Some(dir) => dir.join(path),
                    None => PathBuf::from(path),
                };

                let text = format!("{name} path {path}");

                return match crate::project::canonicalize(dir) {
                    Ok(dir) if dir.join(MANIFEST).is_file() => Ok((text, Some(dir))),
                    // `axol install` would not bring this one.
                    _ => Ok((format!("{text} (not found)"), None)),
                };
            }

            AxolDependencySource::Git { url, reference } => (url, reference),
        };

        let origin = match AxolOrigin::new(url, reference) {
            Ok(origin) => origin,
            Err(problem) => return Err(problem),
        };

        let dir = match self.installed.find(&origin) {
            Ok(dir) => dir,
            Err(problem) => return Err(problem),
        };

        // The folder is named after the commit.
        let commit = match dir.as_deref().and_then(Path::file_name) {
            Some(commit) => commit.to_string_lossy().into_owned(),
            None => "not installed".to_string(),
        };

        let reference = match origin.commit() {
            Some(_) => "commit".to_string(),
            None => origin.label(),
        };

        Ok((format!("{name} {reference} ({commit}) {url}"), dir))
    }
}
