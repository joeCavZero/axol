//! `axol libs`: the libraries of a project as a tree, from what is on disk.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::bundle::AxolBundle;
use crate::libraries::AxolLibraries;
use crate::libraries::origin::AxolOrigin;
use crate::project::{
    AxolDependency, AxolDependencySource, AxolPackage, MANIFEST, find_project, library_file,
    load_project,
};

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

/// ` (0.1.0)`: the version that a package of `bundle` was built with.
fn version_of(bundle: &AxolBundle, package: &AxolPackage) -> String {
    // It goes to a terminal, and anyone can have written it.
    let version: String = bundle
        .described(package)
        .iter()
        .flat_map(|described| described.version.chars())
        .filter(|c| !c.is_control())
        .collect();

    format!(" ({version})")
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

            if let AxolDependencySource::Path(path) = &dependency.source
                && let Some(file) = self
                    .open
                    .last()
                    .and_then(|dir| library_file(&dir.join(path)))
            {
                self.add_file(
                    &format!("{} path {path}", dependency.name),
                    file,
                    (&format!("{indent}{branch}"), &format!("{indent}{inner}")),
                )?;

                continue;
            }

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

    /// Adds a library that is a `.axol`, after `first`, and the ones it has inside,
    /// after `indent`.
    fn add_file(
        &mut self,
        text: &str,
        file: Result<PathBuf, String>,
        (first, indent): (&str, &str),
    ) -> Result<(), String> {
        let Ok(file) = file else {
            self.lines.push(format!("{first}{text} (not found)"));
            return Ok(());
        };

        let name = text.split(' ').next().unwrap_or(text);

        let bundle = match AxolBundle::open_library(&file) {
            Ok(bundle) => bundle,
            Err(problem) => return Err(format!("library '{name}': {problem}")),
        };

        let package = bundle.package(0);

        self.lines
            .push(format!("{first}{text}{}", version_of(&bundle, &package)));

        self.add_inside(&bundle, &mut vec![package], indent);
        Ok(())
    }

    /// Adds the libraries of the last package of `open`, all of them of `bundle`.
    fn add_inside(&mut self, bundle: &AxolBundle, open: &mut Vec<Rc<AxolPackage>>, indent: &str) {
        let Some(package) = open.last() else {
            return;
        };

        let libraries = bundle.dependencies(package);
        let count = libraries.len();

        for (index, (name, library)) in libraries.into_iter().enumerate() {
            let (branch, inner) = if index + 1 == count {
                ("└── ", "    ")
            } else {
                ("├── ", "│   ")
            };

            let cycle = open.iter().any(|known| known.dir == library.dir);
            let mark = if cycle { " (cycle)" } else { "" };
            let version = version_of(bundle, &library);

            self.lines
                .push(format!("{indent}{branch}{name}{version}{mark}"));

            if !cycle {
                open.push(library);
                self.add_inside(bundle, open, &format!("{indent}{inner}"));
                open.pop();
            }
        }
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
