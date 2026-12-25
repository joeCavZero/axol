//! `axol install`, `axol add`, `axol update` and `axol remove`. Each one gets
//! the current folder, works on the project around it, and returns what to
//! tell the user.

use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::libraries::edit::{add_dependency, remove_dependency};
use crate::libraries::git::AxolRemoteRefs;
use crate::libraries::install::{AxolChanges, AxolInstaller, AxolManifestEdit, write_manifest};
use crate::libraries::origin::{AxolOrigin, fetch_url};
use crate::project::{
    AxolDependency, AxolDependencySource, AxolGitReference, AxolPackage, AxolProject,
    AxolSourceFields, MANIFEST, MODULE_FILE, check_git_url, find_project, is_dependency_name,
    load_project, parse_manifest,
};

/// What `axol add` adds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AxolAddRequest {
    /// `path` is relative to the current folder. `git` may come without a
    /// version, branch or commit.
    pub source: AxolSourceFields,

    /// `--as`; the library's own name by default.
    pub name: Option<String>,
}

/// What a command that worked tells the user.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AxolReport {
    pub message: String,
    pub warnings: Vec<String>,
}

/// Installs what is missing and removes what is not used.
pub fn install(cwd: &Path) -> Result<AxolReport, String> {
    let project = match find_project(cwd) {
        Ok(project) => project,
        Err(problem) => return Err(problem),
    };

    let mut installer = match AxolInstaller::new(&project.root, true) {
        Ok(installer) => installer,
        Err(problem) => return Err(problem),
    };

    let plan = match installer.plan(&project.manifest) {
        Ok(plan) => plan.unwrap_or_default(),
        Err(problem) => return Err(problem),
    };

    let message = match installer.apply(&plan, None) {
        Ok(changes) if changes == AxolChanges::default() => {
            "Nothing to do: every library is installed".to_string()
        }

        Ok(changes) => describe(&changes),

        Err(problem) => return Err(problem),
    };

    Ok(AxolReport {
        message,
        warnings: plan.warnings(),
    })
}

/// Moves the branches in `axol.lock` to their newest commits, for the
/// dependency `name` and the ones it has, or for all of them. Never changes
/// `axol.toml`.
pub fn update(cwd: &Path, name: Option<&str>) -> Result<AxolReport, String> {
    let project = match find_project(cwd) {
        Ok(project) => project,
        Err(problem) => return Err(problem),
    };

    let mut chosen = project.manifest.dependencies.clone();

    if let Some(name) = name {
        chosen.retain(|dependency| dependency.name == name);

        if chosen.is_empty() {
            return Err(not_a_dependency(name, &project));
        }
    }

    let mut installer = match AxolInstaller::new(&project.root, true) {
        Ok(installer) => installer,
        Err(problem) => return Err(problem),
    };

    let update = match installer.update(&chosen) {
        Ok(update) => update,
        Err(problem) => return Err(problem),
    };

    let plan = match installer.plan(&project.manifest) {
        Ok(plan) => plan.unwrap_or_default(),
        Err(problem) => return Err(problem),
    };

    match installer.apply(&plan, None) {
        Ok(_) => {}
        Err(problem) => return Err(problem),
    }

    let message = if update.lines.is_empty() {
        "Nothing to update".to_string()
    } else {
        update.lines.join("\n")
    };

    let mut warnings = update.warnings;
    warnings.extend(plan.warnings());

    Ok(AxolReport { message, warnings })
}

/// Adds a dependency to `axol.toml` and installs it.
pub fn add(cwd: &Path, request: &AxolAddRequest) -> Result<AxolReport, String> {
    let (project, text) = match open_project(cwd) {
        Ok(opened) => opened,
        Err(problem) => return Err(problem),
    };

    // Known before anything is downloaded.
    if let Some(name) = &request.name {
        match check_new_name(name, &project) {
            Ok(()) => {}
            Err(problem) => return Err(problem),
        }
    }

    let mut installer = match AxolInstaller::new(&project.root, true) {
        Ok(installer) => installer,
        Err(problem) => return Err(problem),
    };

    let found = match &request.source.path {
        Some(_) => path_library(cwd, installer.dir(), &request.source),
        None => git_library(&mut installer, request),
    };

    let (source, files) = match found {
        Ok(found) => found,
        Err(problem) => return Err(problem),
    };

    let name = match &request.name {
        Some(name) => name.clone(),

        None => match library_name(&files, &project) {
            Ok(name) => name,
            Err(problem) => return Err(problem),
        },
    };

    let dependency = AxolDependency { name, source };

    let edit = match add_dependency(&text, &dependency) {
        Ok(new) => AxolManifestEdit { old: text, new },
        Err(problem) => return Err(problem),
    };

    let mut manifest = project.manifest;
    manifest.dependencies.push(dependency.clone());

    let plan = match installer.plan(&manifest) {
        Ok(plan) => plan.unwrap_or_default(),
        Err(problem) => return Err(problem),
    };

    match installer.apply(&plan, Some(&edit)) {
        Ok(_) => Ok(AxolReport {
            message: format!(
                "Added {}\nImport it with import(\"@{}\")",
                dependency.to_line(),
                dependency.name
            ),
            warnings: plan.warnings(),
        }),
        Err(problem) => Err(problem),
    }
}

/// Removes a dependency from `axol.toml`, and what only it used. Never uses
/// the network.
pub fn remove(cwd: &Path, name: &str) -> Result<String, String> {
    let (project, text) = match open_project(cwd) {
        Ok(opened) => opened,
        Err(problem) => return Err(problem),
    };

    let edit = match remove_dependency(&text, name) {
        Some(new) => AxolManifestEdit { old: text, new },

        None => {
            return Err(not_a_dependency(name, &project));
        }
    };

    let mut installer = match AxolInstaller::new(&project.root, false) {
        Ok(installer) => installer,
        Err(problem) => return Err(problem),
    };

    let mut manifest = project.manifest;
    manifest
        .dependencies
        .retain(|dependency| dependency.name != name);

    match installer.plan(&manifest) {
        Ok(Some(plan)) => match installer.apply(&plan, Some(&edit)) {
            Ok(_) => Ok(format!("Removed {name}")),
            Err(problem) => Err(problem),
        },

        // What the others need is unknown, so nothing else is removed.
        Ok(None) | Err(_) => match write_manifest(installer.dir(), &edit) {
            Ok(()) => Ok(format!(
                "Removed {name}. Other libraries are missing: run 'axol install' to install them and clean up"
            )),
            Err(problem) => Err(problem),
        },
    }
}

fn not_a_dependency(name: &str, project: &AxolProject) -> String {
    format!(
        "library '{name}' is not in the [dependencies] of '{}'",
        project.root.join(MANIFEST).to_string_lossy()
    )
}

/// The project around `cwd` and the text of its `axol.toml`.
fn open_project(cwd: &Path) -> Result<(AxolProject, String), String> {
    let mut project = match find_project(cwd) {
        Ok(project) => project,
        Err(problem) => return Err(problem),
    };

    let path = project.root.join(MANIFEST);

    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) => return Err(format!("failed to read '{}': {e}", path.to_string_lossy())),
    };

    // From this very text, which is the one to be edited.
    match parse_manifest(&text) {
        Ok(manifest) => {
            project.manifest = manifest;
            Ok((project, text))
        }

        Err(problem) => Err(format!("invalid '{}': {problem}", path.to_string_lossy())),
    }
}

fn check_new_name(name: &str, project: &AxolProject) -> Result<(), String> {
    if !is_dependency_name(name) {
        return Err(format!(
            "invalid dependency name '{name}': use a-z, 0-9, '_' and '-', starting with a letter (choose one with --as <name>)"
        ));
    }

    let used = project
        .manifest
        .dependencies
        .iter()
        .any(|dependency| dependency.name == name);

    if used {
        return Err(format!(
            "'{name}' is already in [dependencies]: choose another name with --as <name>"
        ));
    }

    Ok(())
}

/// The name the library in `dir` gives itself.
fn library_name(dir: &Path, project: &AxolProject) -> Result<String, String> {
    match load_project(dir) {
        Ok(library) => {
            let name = library.manifest.name;

            check_new_name(&name, project).map(|()| name)
        }

        Err(problem) => Err(problem),
    }
}

/// Downloads the library of `axol add --git`. Returns its source, with a
/// version or branch if none was asked for, and the folder of its files.
fn git_library(
    installer: &mut AxolInstaller,
    request: &AxolAddRequest,
) -> Result<(AxolDependencySource, PathBuf), String> {
    let mut fields = request.source.clone();

    if let Some(url) = &fields.git
        && fields.version.is_none()
        && fields.branch.is_none()
        && fields.commit.is_none()
    {
        // `git` must not see an address that was not checked.
        match check_git_url(url) {
            Ok(()) => {}
            Err(problem) => return Err(problem),
        }

        let chosen =
            AxolRemoteRefs::read(&fetch_url(url), installer.dir()).and_then(|refs| refs.choose());

        match chosen {
            Ok(AxolGitReference::Version(name)) => fields.version = Some(name),
            Ok(AxolGitReference::Branch(name)) => fields.branch = Some(name),
            Ok(AxolGitReference::Commit(name)) => fields.commit = Some(name),
            Err(problem) => return Err(format!("failed to read '{url}': {problem}")),
        }
    }

    let source = match fields.into_source() {
        Ok(source) => source,
        Err(problem) => return Err(problem),
    };

    let (url, origin) = match &source {
        AxolDependencySource::Git { url, reference } => (url, AxolOrigin::new(url, reference)),
        AxolDependencySource::Path(_) => return Err("expected a git repository".to_string()),
    };

    let name = request.name.as_deref().unwrap_or(url);

    match origin.and_then(|origin| installer.library(name, &origin)) {
        Ok(Some((_, folder))) => {
            let files = installer.files(&folder);
            Ok((source, files))
        }

        Ok(None) => Err(format!("library '{name}' is not installed")),
        Err(problem) => Err(problem),
    }
}

/// Checks the library of `axol add --path`. Returns its source, relative to
/// `project_dir` (canonical), and its folder.
fn path_library(
    cwd: &Path,
    project_dir: &Path,
    fields: &AxolSourceFields,
) -> Result<(AxolDependencySource, PathBuf), String> {
    let typed = match fields.clone().into_source() {
        Ok(AxolDependencySource::Path(path)) => path,
        Ok(AxolDependencySource::Git { .. }) => return Err("expected a path".to_string()),
        Err(problem) => return Err(problem),
    };

    let dir = match crate::project::canonicalize(cwd.join(&typed)) {
        Ok(dir) => dir,
        Err(e) => return Err(format!("failed to open '{typed}': {e}")),
    };

    if !dir.join(MANIFEST).is_file() {
        return Err(format!("no {MANIFEST} in '{}'", dir.to_string_lossy()));
    }

    let root = match load_project(&dir).and_then(|library| AxolPackage::new(&library)) {
        Ok(package) => package.root,
        Err(problem) => return Err(problem),
    };

    if !root.join(MODULE_FILE).is_file() {
        return Err(format!(
            "the library exports nothing: no {MODULE_FILE} in '{}'",
            root.to_string_lossy()
        ));
    }

    match relative_path(project_dir, &dir) {
        Some(path) => Ok((AxolDependencySource::Path(path), dir)),
        None => Err(format!(
            "'{}' can't be written relative to '{}'",
            dir.to_string_lossy(),
            project_dir.to_string_lossy()
        )),
    }
}

/// The path from one folder to another, both canonical, with `/`.
fn relative_path(from: &Path, to: &Path) -> Option<String> {
    let from: Vec<Component> = from.components().collect();
    let to: Vec<Component> = to.components().collect();

    let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();

    // Different drives.
    if common == 0 {
        return None;
    }

    let mut parts = vec![".."; from.len() - common];

    for component in &to[common..] {
        parts.push(component.as_os_str().to_str()?);
    }

    if parts.is_empty() {
        parts.push(".");
    }

    Some(parts.join("/"))
}

fn describe(changes: &AxolChanges) -> String {
    let count = |count: usize| match count {
        1 => "1 library".to_string(),
        count => format!("{count} libraries"),
    };

    match (changes.installed, changes.removed) {
        (installed, 0) => format!("Installed {}", count(installed)),
        (0, removed) => format!("Removed {} no longer used", count(removed)),
        (installed, removed) => format!(
            "Installed {}, removed {} no longer used",
            count(installed),
            count(removed)
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_paths() {
        let cases = [
            ("/a/b", "/a/c", "../c"),
            ("/a/b", "/a/b/c/d", "c/d"),
            ("/a/b/c", "/x", "../../../x"),
            ("/a", "/a", "."),
        ];

        for (from, to, expected) in cases {
            assert_eq!(
                relative_path(Path::new(from), Path::new(to)).as_deref(),
                Some(expected)
            );
        }
    }
}
