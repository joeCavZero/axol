//! What comes before the files in a `.axol`: a header of a fixed size and the
//! index.
//!
//! ```text
//! header   MAGIC, FORMAT (u32), the version of Axol that made it (32 bytes,
//!          the ones left over are 0), size (u64) and CRC32 of the index
//! index    whether it is a program or a library, where a program starts, and
//!          the packages, with their compiled modules and the list of their
//!          files. The modules of a library also have an outline, for editors
//! files    the bytes of each file, in the order of the index
//! ```
//!
//! Nothing is compressed. The files are only read when they are extracted.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

use super::bytes::{AxolCrc32, AxolDamage, AxolReader, AxolWriter};
use crate::debug::source::FireFunctionSpan;

pub const AXOL_EXTENSION: &str = "axol";

/// The first byte is not text, and the line breaks show if something changed
/// them.
const MAGIC: [u8; 8] = *b"\x89AXOL\r\n\x1a";

/// The number of the format of a `.axol`. An Axol only runs the files that
/// have its own.
///
/// It is not the version of Axol, and does not go up with it. It goes up only
/// when a file made before would not run, or would do something else:
///
/// - the bytes of the header, of the index or of the code change;
/// - an instruction of Fire goes away or does something else;
/// - a global of the prelude (`is`, `impls`, `throw`, `import`) goes away.
///
/// An instruction that is only new gets a number of its own in `code`. Files
/// that use it do not run in an older Axol, so then it goes up too.
///
/// `tests/fixtures/small.axol` tells when it was forgotten.
pub const FORMAT: u32 = 1;

/// The version of Axol that is running.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const VERSION_SIZE: usize = 32;
const _: () = assert!(VERSION.len() <= VERSION_SIZE);

/// Up to here, the header is the same in every format: any Axol can tell
/// which one made a file.
const FIXED_SIZE: usize = MAGIC.len() + 4 + VERSION_SIZE;

const HEADER_SIZE: usize = FIXED_SIZE + 8 + 4;

/// What a `.axol` is for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AxolBundleKind {
    /// `axol run` runs it.
    #[default]
    Program,

    /// Projects import it.
    Library,
}

/// The index of a `.axol`. Every path has `/` and starts at the folder of its
/// package.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AxolIndex {
    pub kind: AxolBundleKind,

    /// The module where the program starts, of the first package. A library has
    /// none, and it is empty.
    pub start: String,

    /// The project that was built and then its libraries.
    pub packages: Vec<AxolBundledPackage>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AxolBundledPackage {
    /// The ones of its `axol.toml`.
    pub name: String,
    pub version: String,

    /// The folder where `/...` imports start; empty if it is the package's.
    pub root: String,

    /// The entry file, and whether there is one: a library's is not a module
    /// here, but importing it is still another error than a missing file.
    pub entry: String,
    pub has_entry: bool,

    pub tests: String,

    /// The symbolic links that imports may go through, and where each leads.
    pub links: Vec<(String, String)>,

    /// The name of each dependency and the number of its package.
    pub dependencies: Vec<(String, usize)>,

    pub modules: Vec<AxolBundledModule>,
    pub files: Vec<AxolBundledFile>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AxolBundledModule {
    pub path: String,

    /// For the stack trace of errors.
    pub functions: Vec<FireFunctionSpan>,

    /// See `code`.
    pub code: Vec<u8>,

    /// Only in a library: a program leaves it empty.
    pub outline: AxolModuleOutline,
}

/// What a module exports, as an editor shows it: see `lsp::contour`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AxolModuleOutline {
    /// Fire code, with declarations only.
    pub text: String,

    /// The types in `text` that the author did not write, in order.
    pub inferred: Vec<AxolInferredHint>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AxolInferredHint {
    /// The token of `text` where it starts.
    pub token: usize,

    /// Whether the code leaves no doubt about it, as in `const p = Point(1);`.
    /// The others are only to be shown.
    pub is_certain: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AxolBundledFile {
    pub path: String,
    pub size: u64,
    pub crc: u32,
    pub executable: bool,
}

/// Whether a path of the index stays inside the folder of its package in
/// every system.
pub fn is_safe_path(path: &str) -> bool {
    !path.contains(['\\', ':', '\0'])
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

impl AxolIndex {
    /// The header and the index.
    pub fn to_bytes(&self) -> Result<Vec<u8>, String> {
        let mut index = AxolWriter::new();

        let is_library = self.kind == AxolBundleKind::Library;

        index.bool(is_library);

        if !is_library {
            index.text(&self.start)?;
        }

        index.size(self.packages.len())?;

        for package in &self.packages {
            package.write(&mut index, is_library)?;
        }

        let mut version = [0; VERSION_SIZE];
        version[..VERSION.len()].copy_from_slice(VERSION.as_bytes());

        let mut out = AxolWriter::new();
        out.bytes.extend(MAGIC);
        out.u32(FORMAT);
        out.bytes.extend(version);
        out.u64(index.bytes.len() as u64);
        out.u32(AxolCrc32::of(&index.bytes));
        out.bytes.extend(index.bytes);

        Ok(out.bytes)
    }

    /// Reads the header and the index of `file`, called `shown` in errors, which
    /// is wanted for `wanted`. Also gives where the bytes of the files start.
    pub fn read(
        file: &mut File,
        shown: &str,
        wanted: AxolBundleKind,
    ) -> Result<(Self, u64), String> {
        let unreadable = |e: std::io::Error| format!("failed to read '{shown}': {e}");

        let length = file.metadata().map_err(unreadable)?.len();
        let header = read_header(file).map_err(unreadable)?;

        if !header.starts_with(&MAGIC) {
            let kind = match wanted {
                AxolBundleKind::Program => "program",
                AxolBundleKind::Library => "library",
            };

            return Err(format!(
                "'{shown}' is not an Axol {kind}: 'axol build' did not make it"
            ));
        }

        let mut reader = AxolReader::new(&header[MAGIC.len()..]);
        let damaged = |problem: AxolDamage| damaged(shown, &problem);

        let format = reader.u32().map_err(damaged)?;
        let version = reader.take(VERSION_SIZE).map_err(damaged)?;

        // Before anything else: the rest is of that format.
        if format != FORMAT {
            // Who has a library may not be who can build it.
            let advice = match wanted {
                AxolBundleKind::Program => "can't run it: build it again with this version",

                AxolBundleKind::Library => {
                    "can't use it: ask its author for a new file, or build it again with this version"
                }
            };

            return Err(format!(
                "'{shown}' was made by Axol {}, and this is Axol {VERSION}, which {advice}",
                shown_version(version)
            ));
        }

        let size = reader.u64().map_err(damaged)?;
        let crc = reader.u32().map_err(damaged)?;
        let left = length.saturating_sub(HEADER_SIZE as u64);

        if size > left {
            return Err(damaged("it ends too early".to_string()));
        }

        let mut bytes = Vec::new();

        file.take(size)
            .read_to_end(&mut bytes)
            .map_err(unreadable)?;

        if bytes.len() as u64 != size || AxolCrc32::of(&bytes) != crc {
            return Err(damaged("its index changed".to_string()));
        }

        let index = Self::parse(&bytes).map_err(damaged)?;

        match (index.kind, wanted) {
            (AxolBundleKind::Program, AxolBundleKind::Library) => {
                return Err(format!(
                    "'{shown}' is a program, not a library: build the library with 'axol build --lib'"
                ));
            }

            (AxolBundleKind::Library, AxolBundleKind::Program) => {
                return Err(format!(
                    "'{shown}' is a library, which does not run: add it to a project with 'axol add --path {shown}', and import it there with import(\"@name\")"
                ));
            }

            _ => {}
        }

        let files = index
            .packages
            .iter()
            .flat_map(|package| &package.files)
            .try_fold(0u64, |total, file| total.checked_add(file.size));

        if files != Some(left - size) {
            return Err(damaged("it does not have the size it should".to_string()));
        }

        Ok((index, HEADER_SIZE as u64 + size))
    }

    fn parse(bytes: &[u8]) -> Result<Self, AxolDamage> {
        let mut reader = AxolReader::new(bytes);
        let is_library = reader.bool()?;

        let (kind, start) = if is_library {
            (AxolBundleKind::Library, String::new())
        } else {
            (AxolBundleKind::Program, read_path(&mut reader)?)
        };

        let mut packages = Vec::new();

        for _ in 0..reader.size()? {
            packages.push(AxolBundledPackage::read(&mut reader, is_library)?);
        }

        reader.finish()?;

        let Some(main) = packages.first() else {
            return Err("it has no package".to_string());
        };

        if !is_library && !main.modules.iter().any(|module| module.path == start) {
            return Err(format!("the entry '{start}' is not there"));
        }

        let missing = packages
            .iter()
            .flat_map(|package| &package.dependencies)
            .find(|(_, number)| *number >= packages.len());

        if let Some((name, number)) = missing {
            return Err(format!("package {number}, '{name}', is not there"));
        }

        Ok(Self {
            kind,
            start,
            packages,
        })
    }
}

/// The bytes of the header, or fewer if the file ends before.
pub fn read_header(file: &mut File) -> std::io::Result<Vec<u8>> {
    let mut header = Vec::new();

    file.seek(SeekFrom::Start(0))?;
    file.take(HEADER_SIZE as u64).read_to_end(&mut header)?;

    Ok(header)
}

/// The error of a file that is not as `axol build` left it.
pub fn damaged(shown: &str, problem: &str) -> String {
    format!("'{shown}' is damaged ({problem}): get it again, or build it again")
}

fn shown_version(bytes: &[u8]) -> String {
    let end = bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(bytes.len());

    // It is written to a terminal, and nothing checks it.
    String::from_utf8_lossy(&bytes[..end])
        .chars()
        .filter(|c| !c.is_control())
        .collect()
}

fn read_path(reader: &mut AxolReader) -> Result<String, AxolDamage> {
    let path = reader.text()?;

    if is_safe_path(&path) {
        Ok(path)
    } else {
        Err(format!("'{}' is not a valid path", path.escape_debug()))
    }
}

impl AxolBundledPackage {
    fn write(&self, out: &mut AxolWriter, is_library: bool) -> Result<(), String> {
        out.text(&self.name)?;
        out.text(&self.version)?;
        out.text(&self.root)?;
        out.text(&self.entry)?;
        out.bool(self.has_entry);
        out.text(&self.tests)?;

        out.size(self.links.len())?;

        for (link, target) in &self.links {
            out.text(link)?;
            out.text(target)?;
        }

        out.size(self.dependencies.len())?;

        for (name, number) in &self.dependencies {
            out.text(name)?;
            out.size(*number)?;
        }

        out.size(self.modules.len())?;

        for module in &self.modules {
            out.text(&module.path)?;
            out.size(module.functions.len())?;

            for FireFunctionSpan { name, start, end } in &module.functions {
                out.text(name)?;

                for number in [start.0, start.1, end.0, end.1] {
                    out.size(number)?;
                }
            }

            out.blob(&module.code)?;

            if is_library {
                out.text(&module.outline.text)?;
                out.size(module.outline.inferred.len())?;

                for hint in &module.outline.inferred {
                    out.size(hint.token)?;
                    out.bool(hint.is_certain);
                }
            }
        }

        out.size(self.files.len())?;

        for file in &self.files {
            out.text(&file.path)?;
            out.u64(file.size);
            out.u32(file.crc);
            out.bool(file.executable);
        }

        Ok(())
    }

    fn read(reader: &mut AxolReader, is_library: bool) -> Result<Self, AxolDamage> {
        let mut package = Self {
            name: reader.text()?,
            version: reader.text()?,
            root: reader.text()?,
            entry: read_path(reader)?,
            has_entry: reader.bool()?,
            tests: read_path(reader)?,
            ..Self::default()
        };

        if !package.root.is_empty() && !is_safe_path(&package.root) {
            return Err("the root of a package is not a valid path".to_string());
        }

        for _ in 0..reader.size()? {
            let link = read_path(reader)?;
            let target = reader.text()?;

            if !target.is_empty() && !is_safe_path(&target) {
                return Err(format!("the link '{link}' leads out of its package"));
            }

            package.links.push((link, target));
        }

        for _ in 0..reader.size()? {
            package.dependencies.push((reader.text()?, reader.size()?));
        }

        for _ in 0..reader.size()? {
            let path = read_path(reader)?;
            let mut functions = Vec::new();

            for _ in 0..reader.size()? {
                functions.push(FireFunctionSpan {
                    name: reader.text()?,
                    start: (reader.size()?, reader.size()?),
                    end: (reader.size()?, reader.size()?),
                });
            }

            let code = reader.blob()?.to_vec();
            let mut outline = AxolModuleOutline::default();

            if is_library {
                outline.text = reader.text()?;

                for _ in 0..reader.size()? {
                    outline.inferred.push(AxolInferredHint {
                        token: reader.size()?,
                        is_certain: reader.bool()?,
                    });
                }
            }

            package.modules.push(AxolBundledModule {
                path,
                functions,
                code,
                outline,
            });
        }

        for _ in 0..reader.size()? {
            package.files.push(AxolBundledFile {
                path: read_path(reader)?,
                size: reader.u64()?,
                crc: reader.u32()?,
                executable: reader.bool()?,
            });
        }

        Ok(package)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index(path: &str) -> AxolIndex {
        AxolIndex {
            kind: AxolBundleKind::Program,
            start: "src/main.fire".into(),
            packages: vec![AxolBundledPackage {
                name: "game".into(),
                version: "0.1.0".into(),
                root: "src".into(),
                entry: "src/main.fire".into(),
                has_entry: true,
                tests: "tests".into(),
                links: vec![("src/a".into(), "src/b".into())],
                dependencies: vec![("lib".into(), 0)],
                modules: vec![AxolBundledModule {
                    path: "src/main.fire".into(),
                    functions: vec![FireFunctionSpan {
                        name: "main".into(),
                        start: (1, 13),
                        end: (3, 1),
                    }],
                    code: vec![1, 2, 3],
                    outline: AxolModuleOutline::default(),
                }],
                files: vec![AxolBundledFile {
                    path: path.into(),
                    size: 9,
                    crc: 7,
                    executable: true,
                }],
            }],
        }
    }

    fn library() -> AxolIndex {
        let mut index = index("a");

        index.kind = AxolBundleKind::Library;
        index.start = String::new();
        index.packages[0].modules[0].outline = AxolModuleOutline {
            text: "const x: int;\n".into(),
            inferred: vec![AxolInferredHint {
                token: 3,
                is_certain: true,
            }],
        };

        index
    }

    #[test]
    fn an_index_round_trips() {
        for index in [index("assets/icon.png"), library()] {
            let bytes = index.to_bytes().unwrap();

            assert_eq!(AxolIndex::parse(&bytes[HEADER_SIZE..]), Ok(index));
        }
    }

    #[test]
    fn a_program_has_no_outlines() {
        let mut index = library();
        index.kind = AxolBundleKind::Program;
        index.start = "src/main.fire".into();

        let bytes = index.to_bytes().unwrap();
        assert!(!bytes.windows(7).any(|window| window == b"const x"));

        index.packages[0].modules[0].outline = AxolModuleOutline::default();
        assert_eq!(AxolIndex::parse(&bytes[HEADER_SIZE..]), Ok(index));
    }

    /// What a file made on purpose could have.
    #[test]
    fn paths_can_not_leave_the_package() {
        for path in [
            "",
            "..",
            "../x",
            "a/../../x",
            "/etc/x",
            "a//b",
            "a/",
            "./a",
            "C:/x",
            "C:x",
            "a\\b",
            "..\\x",
            "a\0b",
        ] {
            assert!(!is_safe_path(path), "{path}");

            let bytes = index(path).to_bytes().unwrap();
            let error = AxolIndex::parse(&bytes[HEADER_SIZE..]).unwrap_err();
            assert!(error.contains("is not a valid path"), "{path}: {error}");
        }

        for path in ["a", "a..b/...", ".a/b c", "ação"] {
            assert!(is_safe_path(path), "{path}");
        }
    }

    /// With the CRC32 right, or it would stop there.
    #[test]
    fn any_change_in_the_index_is_an_error_or_harmless() {
        for index in [index("a"), library()] {
            let bytes = index.to_bytes().unwrap();
            let bytes = &bytes[HEADER_SIZE..];

            for at in 0..bytes.len() {
                assert!(AxolIndex::parse(&bytes[..at]).is_err());

                for value in [0, 1, 0x7F, 0xFF] {
                    let mut changed = bytes.to_vec();
                    changed[at] = value;
                    let _ = AxolIndex::parse(&changed);
                }
            }
        }
    }
}
