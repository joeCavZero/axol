//! `axol build`: makes `<name>.axol`, a program or a library, from a project that
//! `axol check` found no errors in.
//!
//! It has the code of the project and of every library it can reach, compiled,
//! and the other files of their folders. Each of them is a package, in the
//! order they are found from the project. A library that is already a `.axol`
//! goes as it is, with its own libraries. The same project always gives the same
//! bytes, so nothing here follows the order of a `HashMap`.

use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::thread;

use fire::lexer::lex_source;
use fire::prelude::*;

use super::bundle::AxolBundle;
use super::code::encode_unit;
use super::extract::copy_with_crc;
use super::files::{AxolDataFile, find_data_files, name_in};
use super::index::{
    AXOL_EXTENSION, AxolBundleKind, AxolBundledFile, AxolBundledModule, AxolBundledPackage,
    AxolIndex, AxolModuleOutline,
};
use crate::check::literal_imports;
use crate::debug::error::{format_fire_errors_with_env, format_message};
use crate::debug::source::FireSourceFile;
use crate::execute::{AxolEnvironment, AxolRunOptions, missing_entry, prepare, project_entry};
use crate::libraries::unique_name;
use crate::lsp::analyze::MIN_STACK;
use crate::lsp::contour::contour;
use crate::lsp::resolve::AxolWorkspace;
use crate::project::{
    AxolFileSearch, AxolPackage, AxolPackages, AxolProject, AxolStorage, MANIFEST, MODULE_FILE,
    TESTS_DIR, load_project,
};
use crate::standard::import::{
    AxolImportTarget, AxolImporter, AxolImports, compile_file, find_import, resolve_import,
};
use crate::standard::utils::fail;

/// The most bytes that every system accepts in the name of a file.
const MAX_NAME: usize = 255;

/// What `axol build` was asked for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AxolBuildRequest {
    /// `--lib`: a library, even if the project has an entry file.
    pub lib: bool,

    /// `--out`, relative to the current folder.
    pub out: Option<String>,
}

/// What is to be made, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AxolBuildPlan {
    pub kind: AxolBundleKind,

    /// It may not exist.
    pub folder: PathBuf,

    /// The name of the file.
    pub name: String,
}

/// What `build` made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AxolBuild {
    pub path: PathBuf,
    pub size: u64,

    /// How many `.fire` files are in it.
    pub modules: usize,

    /// The other files, and their sizes. The ones of a library that it uses start
    /// with its name: `@vec2/LICENSE`.
    pub files: Vec<(String, u64)>,

    pub warnings: Vec<String>,
}

/// Decides what to make of the project, from the folder `cwd`. Nothing is
/// written.
pub fn plan(
    project: &AxolProject,
    request: &AxolBuildRequest,
    cwd: &Path,
) -> Result<AxolBuildPlan, String> {
    let entry = project.entry_file();
    let root = entry.parent().unwrap_or(&project.root);

    let kind = if !request.lib && entry.is_file() {
        AxolBundleKind::Program
    } else if root.join(MODULE_FILE).is_file() {
        AxolBundleKind::Library
    } else if request.lib {
        return Err(format!(
            "this project is not a library: it exports nothing, with no {MODULE_FILE} in '{}'",
            root.to_string_lossy()
        ));
    } else {
        return Err(missing_entry(project));
    };

    let name = file_name(&project.manifest.name)?;

    let folder = match (&request.out, &project.manifest.out) {
        (Some(out), _) => check_folder("--out", out, cwd, &name)?,
        (None, Some(out)) => check_folder("out", out, &project.root, &name)?,
        (None, None) => project.root.clone(),
    };

    Ok(AxolBuildPlan { kind, folder, name })
}

/// The folder `out`, from `base`, that `option` asks for. `name` is the one of the
/// file that goes there.
fn check_folder(option: &str, out: &str, base: &Path, name: &str) -> Result<PathBuf, String> {
    if out.is_empty() {
        return Err(format!("'{option}' must not be empty"));
    }

    let folder = base.join(out);

    let is_named = folder.extension().is_some_and(|e| e == AXOL_EXTENSION);

    if is_named || folder.is_file() {
        let what = if folder.is_file() {
            "is a file"
        } else {
            "is the name of a file"
        };

        return Err(format!(
            "'{option}' takes a folder, and '{out}' {what}: the .axol is put inside the folder, and is always called '{name}'"
        ));
    }

    Ok(folder)
}

/// Builds a project that was already checked. The error is already formatted.
/// If there is one, nothing new is left on the disk.
pub fn build(project: &AxolProject, plan: &AxolBuildPlan) -> Result<AxolBuild, String> {
    let message = |problem: String| format_message(&problem);
    let is_library = plan.kind == AxolBundleKind::Library;

    let (entry, package) = if is_library {
        (None, AxolPackage::new(project).map_err(message)?)
    } else {
        let (entry, package) = project_entry(project).map_err(message)?;

        (Some(entry), package)
    };

    let mut environment = prepare(FireEnv::new(), Some(package), &AxolRunOptions::default())?;

    let Some(package) = environment.package.clone() else {
        return Err(message("the project was not prepared".to_string()));
    };

    let packages = find_packages(package, &environment.imports.packages).map_err(message)?;
    let compiled = compile(&mut environment, &packages, entry.as_deref())?;

    let mut index = compiled.index;
    index.kind = plan.kind;

    if is_library {
        add_contours(&mut index, &packages, compiled.sources).map_err(message)?;
    }

    let mut data = Vec::new();
    let mut skipped = Vec::new();

    for (number, (package, _)) in packages.iter().enumerate() {
        if let AxolStorage::Bundle(bundle) = environment.imports.packages.storage_of(package) {
            for file in bundle.files(package) {
                index.packages[number].files.push(file.0.clone());

                data.push(Data {
                    package: number,
                    described: file.0.clone(),
                    source: Source::Bundle(bundle.clone(), file.1),
                });
            }

            continue;
        }

        let found = find_data_files(package).map_err(message)?;

        for file in found.files {
            let described = describe(&file).map_err(message)?;

            index.packages[number].files.push(described.clone());

            data.push(Data {
                package: number,
                described,
                source: Source::Disk(file.path),
            });
        }

        skipped.extend(found.skipped_links.into_iter().map(|name| (number, name)));
    }

    // Written with another name, so nobody sees half of it. The guards delete
    // it, and then the folders made for it, if anything fails.
    let mut folder = NewFolder::create(&plan.folder).map_err(message)?;
    let written = Temporary(plan.folder.join(format!(".axol-build-{}", unique_name())));
    let target = plan.folder.join(&plan.name);

    write(&written.0, &index, &data).map_err(message)?;

    let bundle =
        AxolBundle::open_as(&written.0, Path::new(&plan.name), plan.kind).map_err(message)?;

    check_imports(&environment, &bundle, &compiled.imports)?;

    let shown = |number: usize, path: &str| {
        let dir = &bundle.package(number).dir;
        let dir = dir.strip_prefix(&plan.name).unwrap_or(dir);

        match number {
            0 => path.to_string(),
            _ => format!("{}/{path}", dir.to_string_lossy()),
        }
    };

    let size = match fs::metadata(&written.0) {
        Ok(metadata) => metadata.len(),
        Err(e) => return Err(message(cannot_write(&written.0, e))),
    };

    let built = AxolBuild {
        path: target.clone(),
        size,
        modules: index.packages.iter().map(|p| p.modules.len()).sum(),
        files: data
            .iter()
            .map(|file| {
                (
                    shown(file.package, &file.described.path),
                    file.described.size,
                )
            })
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
        Ok(()) => {
            folder.keep();
            Ok(built)
        }

        Err(e) => Err(message(cannot_write(&target, e))),
    }
}

/// The folders that were made for a file. They go away if it did not get there.
struct NewFolder(Vec<PathBuf>);

impl NewFolder {
    fn create(folder: &Path) -> Result<Self, String> {
        let missing: Vec<PathBuf> = folder
            .ancestors()
            .take_while(|folder| !folder.as_os_str().is_empty() && !folder.exists())
            .map(Path::to_path_buf)
            .collect();

        // Before it is tried: it may make only some of them.
        let created = Self(missing);

        match fs::create_dir_all(folder) {
            Ok(()) => Ok(created),
            Err(e) => Err(format!(
                "failed to create the folder '{}': {e}",
                folder.to_string_lossy()
            )),
        }
    }

    fn keep(&mut self) {
        self.0.clear();
    }
}

impl Drop for NewFolder {
    fn drop(&mut self) {
        // From the innermost one. One with something in it stays.
        for folder in &self.0 {
            let _ = fs::remove_dir(folder);
        }
    }
}

/// A file that goes as it is.
struct Data {
    /// The number of its package.
    package: usize,
    described: AxolBundledFile,
    source: Source,
}

enum Source {
    Disk(PathBuf),

    /// In another `.axol`, from this byte on.
    Bundle(Rc<AxolBundle>, u64),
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

        let libraries = match packages.libraries(&package) {
            Ok(libraries) => libraries,
            Err(problem) if next == 0 => return Err(problem),

            Err(problem) => {
                return Err(format!(
                    "{problem} (used by the library in '{}')",
                    package.dir.to_string_lossy()
                ));
            }
        };

        for (name, library) in libraries {
            let number = match found.iter().position(|(known, _)| known.dir == library.dir) {
                Some(number) => number,

                None => {
                    found.push((library, Vec::new()));
                    found.len() - 1
                }
            };

            found[next].1.push((name, number));
        }

        next += 1;
    }

    Ok(found)
}

struct Compiled {
    /// Without the files.
    index: AxolIndex,
    imports: Vec<FoundImport>,
    sources: Vec<ModuleSource>,
}

/// Where the source code of a module is, for its contour.
struct ModuleSource {
    /// The numbers of its package and of the module in it.
    package: usize,
    module: usize,
    file: PathBuf,

    /// The names that a program finds in it.
    exported: BTreeSet<String>,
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
/// starts; a library has none. The error is already formatted.
fn compile(
    environment: &mut AxolEnvironment,
    packages: &[Numbered],
    entry: Option<&Path>,
) -> Result<Compiled, String> {
    let AxolEnvironment { fire, imports, .. } = environment;

    let mut index = AxolIndex::default();
    let mut found = Vec::new();
    let mut sources = Vec::new();
    let mut errors = Vec::new();

    for (number, (package, dependencies)) in packages.iter().enumerate() {
        // It was compiled, and its imports checked, when it was built.
        if let AxolStorage::Bundle(bundle) = imports.packages.storage_of(package) {
            index.packages.extend(
                bundle
                    .described(package)
                    .map(|described| AxolBundledPackage {
                        dependencies: dependencies.clone(),
                        files: Vec::new(),
                        ..described.clone()
                    }),
            );

            continue;
        }

        let main = entry.filter(|_| number == 0);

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
                Ok((module, exported)) => {
                    sources.push(ModuleSource {
                        package: number,
                        module: described.modules.len(),
                        file: importer.file.clone(),
                        exported,
                    });

                    described.modules.push(module);
                }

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
            sources,
        })
    } else {
        Err(format_fire_errors_with_env(
            &errors,
            &imports.error_sources,
            fire,
        ))
    }
}

/// Adds the contours of the modules in `sources`, the ones that were compiled now.
/// Those of a `.axol` have theirs already.
fn add_contours(
    index: &mut AxolIndex,
    packages: &[Numbered],
    sources: Vec<ModuleSource>,
) -> Result<(), String> {
    let packages: Vec<AxolPackage> = packages
        .iter()
        .map(|(package, _)| (**package).clone())
        .collect();

    // As in the editor: it goes from file to file, and the stack of the first
    // thread is small in some systems.
    let contours = thread::Builder::new()
        .stack_size(MIN_STACK)
        .spawn(move || find_contours(&packages, &sources))
        .map(thread::JoinHandle::join);

    let contours = match contours {
        Ok(Ok(contours)) => contours?,
        Ok(Err(_)) => return Err("the library could not be described for editors".to_string()),
        Err(e) => return Err(format!("failed to start a thread: {e}")),
    };

    for (package, module, contour) in contours {
        index.packages[package].modules[module].outline = contour;
    }

    Ok(())
}

/// The contour of each module, after the numbers of its package and its own.
fn find_contours(
    packages: &[AxolPackage],
    sources: &[ModuleSource],
) -> Result<Vec<(usize, usize, AxolModuleOutline)>, String> {
    let main = &packages[0];

    let known = AxolPackages::new(main);
    let owners: Vec<Rc<AxolPackage>> = packages
        .iter()
        .map(|package| Rc::new(package.clone()))
        .collect();

    // It starts at no file: each one is loaded in its turn.
    let workspace = AxolWorkspace::of(
        main.dir.join(MANIFEST),
        Arc::default(),
        Some(main.clone()),
        known,
    );

    let mut found = Vec::new();

    for source in sources {
        let shown = source.file.to_string_lossy();

        let Some(file) = workspace.load(source.file.clone(), owners[source.package].clone()) else {
            return Err(format!("failed to read '{shown}'"));
        };

        match contour(&workspace, &file, &source.exported) {
            Ok(outline) => found.push((source.package, source.module, outline)),
            Err(problem) => return Err(format!("'{shown}': {problem}")),
        }
    }

    Ok(found)
}

/// A package without its modules, and the `.fire` files they come from, sorted
/// by name. `entry` is the one of a program; a library leaves its own out.
fn describe_package(
    package: &AxolPackage,
    dependencies: &[(String, usize)],
    entry: Option<&Path>,
) -> Result<(AxolBundledPackage, Vec<(String, PathBuf)>), String> {
    let manifest = load_project(&package.dir)?.manifest;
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
        name: manifest.name,
        version: manifest.version,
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

/// The module, and the names that it exports.
fn compile_module(
    fire: &mut FireEnv,
    imports: &Rc<AxolImports>,
    importer: &AxolImporter,
    name: String,
) -> Result<(AxolBundledModule, BTreeSet<String>), FireError> {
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

    // As `exported_module` chooses them.
    let exported = unit
        .globals()
        .keys()
        .filter_map(|name| fire.get_pooled_name(*name))
        .filter(|name| !name.starts_with('_'))
        .cloned()
        .collect();

    match encode_unit(fire, &unit, &prelude) {
        Ok(code) => Ok((
            AxolBundledModule {
                path: name,
                functions: FireSourceFile::new(&source).into_functions(),
                code,
                outline: AxolModuleOutline::default(),
            },
            exported,
        )),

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
fn write(path: &Path, index: &AxolIndex, data: &[Data]) -> Result<(), String> {
    let failed = |e: std::io::Error| cannot_write(path, e);

    let created = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(failed)?;

    let mut out = BufWriter::new(created);

    out.write_all(&index.to_bytes()?).map_err(failed)?;

    for file in data {
        let described = &file.described;

        let from = match &file.source {
            Source::Disk(from) => from,

            Source::Bundle(bundle, offset) => {
                bundle.copy(&(described.clone(), *offset), &mut out)?;
                continue;
            }
        };

        let copied = File::open(from)
            .and_then(|mut opened| copy_with_crc(&mut opened, &mut out))
            .map_err(|e| format!("failed to copy '{}': {e}", from.to_string_lossy()))?;

        if copied != (described.size, described.crc) {
            return Err(format!(
                "'{}' changed while the project was being built",
                from.to_string_lossy()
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
