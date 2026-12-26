//! `axol build`: makes `<name>.axol`, next to the `axol.toml`, from a project
//! that `axol check` found no errors in.
//!
//! It has the code of the project and of every library it can reach, compiled,
//! and the other files of their folders. Each of them is a package, in the
//! order they are found from the project. The same project always gives the
//! same bytes, so nothing here follows the order of a `HashMap`.

use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use fire::lexer::lex_source;
use fire::prelude::*;

use super::bundle::AxolBundle;
use super::code::encode_unit;
use super::extract::copy_with_crc;
use super::files::{AxolDataFile, find_data_files, name_in};
use super::index::{
    AXOL_EXTENSION, AxolBundledFile, AxolBundledModule, AxolBundledPackage, AxolIndex,
};
use crate::check::literal_imports;
use crate::debug::error::{format_fire_errors_with_env, format_message};
use crate::debug::source::FireSourceFile;
use crate::execute::{AxolEnvironment, AxolRunOptions, prepare, project_entry};
use crate::libraries::unique_name;
use crate::project::{AxolFileSearch, AxolPackage, AxolPackages, AxolProject, TESTS_DIR};
use crate::standard::import::{
    AxolImportTarget, AxolImporter, AxolImports, compile_file, find_import, resolve_import,
};
use crate::standard::utils::fail;

/// The most bytes that every system accepts in the name of a file.
const MAX_NAME: usize = 255;

/// What `build` made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AxolBuild {
    /// The name of the file.
    pub name: String,
    pub size: u64,

    /// How many `.fire` files are in it.
    pub modules: usize,

    /// The other files, and their sizes. The ones of a library start with its
    /// name: `@vec2/LICENSE`.
    pub files: Vec<(String, u64)>,

    pub warnings: Vec<String>,
}

/// Whether the project is a program with a name that a file can have.
pub fn check_buildable(project: &AxolProject) -> Result<(), String> {
    match project_entry(project) {
        Ok(_) => file_name(&project.manifest.name).map(|_| ()),

        Err(problem) => Err(problem.replace(
            "this project is a library: nothing to run",
            "this project is a library: only a program can be built",
        )),
    }
}

/// Builds a project that was already checked. The error is already formatted.
pub fn build(project: &AxolProject) -> Result<AxolBuild, String> {
    let message = |problem: String| format_message(&problem);

    check_buildable(project).map_err(message)?;

    let name = file_name(&project.manifest.name).map_err(message)?;
    let (entry, package) = project_entry(project).map_err(message)?;
    let dir = package.dir.clone();

    let mut environment = prepare(FireEnv::new(), Some(package), &AxolRunOptions::default())?;

    let Some(package) = environment.package.clone() else {
        return Err(message("the project was not prepared".to_string()));
    };

    let packages = find_packages(package, &environment.imports.packages).map_err(message)?;
    let compiled = compile(&mut environment, &packages, &entry)?;

    let mut index = compiled.index;
    let mut data = Vec::new();
    let mut skipped = Vec::new();

    for (number, (package, _)) in packages.iter().enumerate() {
        let found = find_data_files(package).map_err(message)?;

        for file in found.files {
            let described = describe(&file).map_err(message)?;

            index.packages[number].files.push(described.clone());
            data.push((number, file, described));
        }

        skipped.extend(found.skipped_links.into_iter().map(|name| (number, name)));
    }

    // Written with another name, so nobody sees half of it. The guard deletes
    // it if anything fails.
    let written = Temporary(dir.join(format!(".axol-build-{}", unique_name())));
    let target = dir.join(&name);

    write(&written.0, &index, &data).map_err(message)?;

    let bundle = AxolBundle::open_as(&written.0, Path::new(&name)).map_err(message)?;

    check_imports(&environment, &bundle, &compiled.imports)?;

    let shown = |number: usize, path: &str| match number {
        0 => path.to_string(),
        _ => format!("{}/{path}", bundle.package(number).dir.to_string_lossy()),
    };

    let size = match fs::metadata(&written.0) {
        Ok(metadata) => metadata.len(),
        Err(e) => return Err(message(cannot_write(&written.0, e))),
    };

    let built = AxolBuild {
        name,
        size,
        modules: index.packages.iter().map(|p| p.modules.len()).sum(),
        files: data
            .iter()
            .map(|(number, _, file)| (shown(*number, &file.path), file.size))
            .collect(),
        warnings: skipped
            .iter()
            .map(|(number, name)| {
                format!(
                    "'{}' is a link to a folder: what is in there did not go by that name",
                    shown(*number, name)
                )
            })
            .collect(),
    };

    // Windows does not rename an open file.
    drop(bundle);

    match fs::rename(&written.0, &target) {
        Ok(()) => Ok(built),
        Err(e) => Err(message(cannot_write(&target, e))),
    }
}

/// `<name>.axol`, if every system accepts a file called that.
fn file_name(name: &str) -> Result<String, String> {
    let file = format!("{name}.{AXOL_EXTENSION}");
    let stem = name.split('.').next().unwrap_or(name).trim_end();

    // The names Windows keeps for devices, whatever comes after the dot.
    let is_device = ["CON", "PRN", "AUX", "NUL"]
        .iter()
        .any(|device| stem.eq_ignore_ascii_case(device))
        || ["COM", "LPT"].iter().any(|device| {
            stem.get(..3)
                .is_some_and(|start| start.eq_ignore_ascii_case(device))
                && matches!(
                    &stem[3..],
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
        });

    let has_bad_character = name
        .chars()
        .any(|c| c.is_control() || "/\\:*?\"<>|".contains(c));

    if has_bad_character || is_device || file.len() > MAX_NAME {
        return Err(format!(
            "the name in axol.toml, \"{}\", can't name a file in every system: change it to build the project",
            name.escape_debug()
        ));
    }

    Ok(file)
}

fn cannot_write(path: &Path, e: std::io::Error) -> String {
    format!("failed to write '{}': {e}", path.to_string_lossy())
}

/// A package and the number of each of its dependencies.
type Numbered = (Rc<AxolPackage>, Vec<(String, usize)>);

/// The project `main` and every library it can reach, each one once. Libraries
/// may use each other.
fn find_packages(main: Rc<AxolPackage>, packages: &AxolPackages) -> Result<Vec<Numbered>, String> {
    let mut found: Vec<Numbered> = vec![(main, Vec::new())];
    let mut next = 0;

    while next < found.len() {
        let package = found[next].0.clone();

        for dependency in &package.dependencies {
            let library = match packages.library(&dependency.name, &package) {
                Ok((library, _)) => library,

                Err(problem) if next == 0 => return Err(problem),

                Err(problem) => {
                    return Err(format!(
                        "{problem} (used by the library in '{}')",
                        package.dir.to_string_lossy()
                    ));
                }
            };

            let number = match found.iter().position(|(known, _)| known.dir == library.dir) {
                Some(number) => number,

                None => {
                    found.push((library, Vec::new()));
                    found.len() - 1
                }
            };

            found[next].1.push((dependency.name.clone(), number));
        }

        next += 1;
    }

    Ok(found)
}

struct Compiled {
    /// Without the files.
    index: AxolIndex,
    imports: Vec<FoundImport>,
}

/// An import written with a literal path, and what it leads to on disk.
struct FoundImport {
    path: String,
    position: FirePosition,

    /// The number of the package and the module, of who imports and of what
    /// is imported.
    importer: (usize, String),
    target: (usize, String),
}

/// Compiles the code of every package. `entry` is the file where the program
/// starts. The error is already formatted.
fn compile(
    environment: &mut AxolEnvironment,
    packages: &[Numbered],
    entry: &Path,
) -> Result<Compiled, String> {
    let AxolEnvironment { fire, imports, .. } = environment;

    let mut index = AxolIndex::default();
    let mut found = Vec::new();
    let mut errors = Vec::new();

    for (number, (package, dependencies)) in packages.iter().enumerate() {
        let main = (number == 0).then_some(entry);

        let (mut described, files) = match describe_package(package, dependencies, main) {
            Ok(described) => described,
            Err(problem) => {
                errors.push(fail(problem));
                continue;
            }
        };

        for (name, file) in files {
            let importer = AxolImporter {
                file,
                package: Some(package.clone()),
            };

            match compile_module(fire, imports, &importer, name.clone()) {
                Ok(module) => described.modules.push(module),
                Err(e) => errors.push(e),
            }

            let resolved = resolve_literals(imports, &importer, (number, name), packages);

            for import in resolved {
                match import {
                    Ok(import) => found.push(import),
                    Err(e) => errors.push(e),
                }
            }

            if main == Some(importer.file.as_path()) {
                index.start = described
                    .modules
                    .last()
                    .map(|module| module.path.clone())
                    .unwrap_or_default();
            }
        }

        index.packages.push(described);
    }

    if errors.is_empty() {
        Ok(Compiled {
            index,
            imports: found,
        })
    } else {
        Err(format_fire_errors_with_env(
            &errors,
            &imports.error_sources,
            fire,
        ))
    }
}

/// A package without its modules, and the `.fire` files they come from, sorted
/// by name. `entry` is the one of the main project; the others leave theirs
/// out.
fn describe_package(
    package: &AxolPackage,
    dependencies: &[(String, usize)],
    entry: Option<&Path>,
) -> Result<(AxolBundledPackage, Vec<(String, PathBuf)>), String> {
    let mut search = AxolFileSearch::new(package);

    match entry {
        Some(entry) => search.add_entry(entry),
        None => search.skip_entry(),
    }

    search.add_modules();

    let mut links = Vec::new();

    for (link, target) in search.links() {
        links.push((name_in(package, link)?, name_in(package, target)?));
    }

    links.sort();

    let (files, problems) = search.finish();

    if let Some(problem) = problems.into_iter().next() {
        return Err(problem.message);
    }

    let mut names = Vec::new();

    for file in files {
        names.push((name_in(package, &file)?, file));
    }

    names.sort();

    let described = AxolBundledPackage {
        root: name_in(package, &package.root)?,
        entry: name_in(package, &package.entry)?,
        has_entry: package.entry.is_file(),
        // A link that leads out: nothing of the package is there.
        tests: name_in(package, &package.tests).unwrap_or(TESTS_DIR.to_string()),
        links,
        dependencies: dependencies.to_vec(),
        modules: Vec::new(),
        files: Vec::new(),
    };

    Ok((described, names))
}

fn compile_module(
    fire: &mut FireEnv,
    imports: &Rc<AxolImports>,
    importer: &AxolImporter,
    name: String,
) -> Result<AxolBundledModule, FireError> {
    let source = match fs::read_to_string(&importer.file) {
        Ok(source) => source,

        Err(e) => {
            return Err(fail(format!(
                "failed to read '{}': {e}",
                importer.file.to_string_lossy()
            )));
        }
    };

    let (unit, prelude) = match compile_file(fire, imports, importer.clone(), &source) {
        Ok(compiled) => compiled,
        Err(e) => return Err(e),
    };

    match encode_unit(fire, &unit, &prelude) {
        Ok(code) => Ok(AxolBundledModule {
            path: name,
            functions: FireSourceFile::new(&source).into_functions(),
            code,
        }),

        Err(problem) => Err(fail(format!(
            "'{}' can't go in a .axol: {problem}",
            importer.file.to_string_lossy()
        ))),
    }
}

/// What each literal import of a file leads to, but for the std.
fn resolve_literals(
    imports: &AxolImports,
    importer: &AxolImporter,
    name: (usize, String),
    packages: &[Numbered],
) -> Vec<Result<FoundImport, FireError>> {
    let id = imports.error_sources.get_or_insert_path(&importer.file);

    // Compiling the file already gave these errors.
    let Ok(tokens) = fs::read_to_string(&importer.file)
        .map_err(|_| ())
        .and_then(|source| lex_source(source, id).map_err(|_| ()))
    else {
        return Vec::new();
    };

    let mut found = Vec::new();

    for (path, position) in literal_imports(&tokens) {
        let target = match find_import(path, importer, imports) {
            Ok(AxolImportTarget::Std(_)) => continue,

            Ok(AxolImportTarget::Local { file, package }) => packages
                .iter()
                .position(|(known, _)| known.dir == package.dir)
                .ok_or("its package was not found".to_string())
                .and_then(|number| Ok((number, name_in(&package, &file)?)))
                .map_err(fail),

            Err(e) => Err(e),
        };

        found.push(match target {
            Ok(target) => Ok(FoundImport {
                path: path.to_string(),
                position: position.clone(),
                importer: name.clone(),
                target,
            }),

            Err(e) => Err(FireError::new_positioned_error(e, position.clone())),
        });
    }

    found
}

/// Checks that the imports lead to the same files in the `.axol`. Hidden
/// folders do not go there, and names have to be written as they are, even if
/// the disk here takes `/Util` for `/util`.
fn check_imports(
    environment: &AxolEnvironment,
    bundle: &Rc<AxolBundle>,
    imports: &[FoundImport],
) -> Result<(), String> {
    let packages = AxolPackages::bundled(bundle.clone());
    let mut errors = Vec::new();

    let file = |(number, name): &(usize, String)| {
        name.split('/')
            .fold(bundle.package(*number).dir.clone(), |dir, part| {
                dir.join(part)
            })
    };

    for import in imports {
        let importer = AxolImporter {
            file: file(&import.importer),
            package: Some(bundle.package(import.importer.0)),
        };

        let problem = match resolve_import(&import.path, &importer, &packages) {
            Ok(AxolImportTarget::Local { file: found, .. }) if found == file(&import.target) => {
                continue;
            }
            Ok(_) => "it leads to another file".to_string(),
            Err(problem) => problem,
        };

        errors.push(FireError::new_positioned_error(
            fail(format!(
                "import(\"{}\") works here, but not in a .axol: {problem}",
                import.path
            )),
            import.position.clone(),
        ));
    }

    if errors.is_empty() {
        return Ok(());
    }

    Err(format_fire_errors_with_env(
        &errors,
        &environment.imports.error_sources,
        &environment.fire,
    ))
}

fn describe(file: &AxolDataFile) -> Result<AxolBundledFile, String> {
    let failed =
        |e: std::io::Error| format!("failed to read '{}': {e}", file.path.to_string_lossy());

    let mut opened = File::open(&file.path).map_err(failed)?;
    let executable = is_executable(&opened.metadata().map_err(failed)?);
    let (size, crc) = copy_with_crc(&mut opened, &mut std::io::sink()).map_err(failed)?;

    Ok(AxolBundledFile {
        path: file.name.clone(),
        size,
        crc,
        executable,
    })
}

#[cfg(unix)]
fn is_executable(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;

    metadata.permissions().mode() & 0o111 != 0
}

/// Windows has no such permission.
#[cfg(not(unix))]
fn is_executable(_: &fs::Metadata) -> bool {
    false
}

/// A file that is deleted if it was not renamed.
struct Temporary(PathBuf);

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Writes the whole `.axol` in `path`, which must not exist.
fn write(
    path: &Path,
    index: &AxolIndex,
    data: &[(usize, AxolDataFile, AxolBundledFile)],
) -> Result<(), String> {
    let failed = |e: std::io::Error| cannot_write(path, e);

    let created = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(failed)?;

    let mut out = BufWriter::new(created);

    out.write_all(&index.to_bytes()?).map_err(failed)?;

    for (_, file, described) in data {
        let copied = File::open(&file.path)
            .and_then(|mut opened| copy_with_crc(&mut opened, &mut out))
            .map_err(|e| format!("failed to copy '{}': {e}", file.path.to_string_lossy()))?;

        if copied != (described.size, described.crc) {
            return Err(format!(
                "'{}' changed while the project was being built",
                file.path.to_string_lossy()
            ));
        }
    }

    out.flush().map_err(failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_files() {
        for name in ["jogo", "my game", "a.b", "ação", "console", "com10", "com"] {
            assert_eq!(file_name(name), Ok(format!("{name}.axol")), "{name}");
        }

        let long = "a".repeat(251);

        for name in [
            "a/b", "a\\b", "a:b", "a*", "a?", "a\"b", "a<b", "a>b", "a|b", "a\nb", "a\0", "con",
            "NUL.txt", "Com1", "lpt9", &long,
        ] {
            let error = file_name(name).unwrap_err();
            assert!(error.contains("can't name a file"), "{name}: {error}");
        }
    }
}
