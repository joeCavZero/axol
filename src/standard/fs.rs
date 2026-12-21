//! The `fs` module: files and directories on disk.
//!
//! Paths are strings, relative to the current directory (`os:current_dir`).
//! Building and splitting paths is `path`.
//!
//! Every call blocks every Fire thread until the disk answers.

use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::time::UNIX_EPOCH;

use fire::prelude::*;

use crate::standard::utils::*;

const METADATA_FIELDS: [&str; 6] = [
    "size",
    "is_file",
    "is_dir",
    "is_symlink",
    "readonly",
    "modified_ms",
];

const OPEN_MODES: &str = "\"read\", \"write\", \"append\" or \"read_write\"";

/// An open file.
struct OpenFile {
    reader: BufReader<File>,
    path: String,
    mode: &'static str,
    readable: bool,
    writable: bool,
}

thread_local! {
    static FILES: AxolHandles<OpenFile> = AxolHandles::new("file");
}

#[derive(Clone, Copy)]
struct Types {
    file: FireHeapPtr,
    metadata: FireHeapPtr,
}

type FileMethod =
    fn(&mut FireNativeFunctionCallContext, Types) -> Result<FireBindedCell, FireError>;

pub fn setup(fire: &mut FireEnv) -> Result<FireUnit, FireError> {
    let mut module = FireUnit::library();

    let types = Types {
        file: new_type(fire, &mut module, "File", &[ID_FIELD]),
        metadata: new_type(fire, &mut module, "Metadata", &METADATA_FIELDS),
    };

    let functions: [(&str, AxolNativeFunction); 18] = [
        ("read", read),
        ("read_bytes", read_bytes),
        ("write", write),
        ("write_bytes", write_bytes),
        ("append", append),
        ("append_bytes", append_bytes),
        ("exists", exists),
        ("is_file", is_file),
        ("is_dir", is_dir),
        ("list_dir", list_dir),
        ("create_dir", create_dir),
        ("create_dir_all", create_dir_all),
        ("remove_file", remove_file),
        ("remove_dir", remove_dir),
        ("remove_dir_all", remove_dir_all),
        ("copy", copy),
        ("rename", rename),
        ("canonical", canonical),
    ];

    match register_functions(fire, &mut module, &functions) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    match module
        .register_immutable_native_function(fire, "metadata", move |ctx| metadata(ctx, types))
    {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    match module.register_immutable_native_function(fire, "open", move |ctx| open(ctx, types)) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let methods: [(&str, FileMethod); 10] = [
        ("read_line", file_read_line),
        ("read_all", file_read_all),
        ("read_bytes", file_read_bytes),
        ("write", file_write),
        ("write_bytes", file_write_bytes),
        ("flush", file_flush),
        ("seek", file_seek),
        ("position", file_position),
        ("path", file_path),
        ("close", file_close),
    ];

    for (name, method) in methods {
        add_method(fire, types.file, name, move |ctx| method(ctx, types));
    }

    Ok(module)
}

fn io_error(name: &str, what: &str, path: &str, e: io::Error) -> FireError {
    fail(format!("{name}() failed to {what} '{path}': {e}"))
}

/// Checks the arity and reads `count` string arguments.
fn strings_args(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    count: usize,
) -> Result<Vec<String>, FireError> {
    match expect_args(ctx, name, count) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let mut values = Vec::with_capacity(count);

    for index in 0..count {
        match arg_string(ctx, name, index) {
            Ok(value) => values.push(value),
            Err(e) => return Err(e),
        }
    }

    Ok(values)
}

fn not_utf8(name: &str, path: &str, bytes_variant: &str) -> FireError {
    fail(format!(
        "{name}() '{path}' is not valid UTF-8 text: use {bytes_variant} to read bytes"
    ))
}

// ======================
// Whole files
// ======================

/// `fs:read(p)`: the whole file as a string.
fn read(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "fs:read";

    let path = match strings_args(ctx, name, 1) {
        Ok(values) => values[0].clone(),
        Err(e) => return Err(e),
    };

    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) => return Err(io_error(name, "read", &path, e)),
    };

    match String::from_utf8(bytes) {
        Ok(text) => Ok(string_cell(ctx, text)),
        Err(_) => Err(not_utf8(name, &path, "fs:read_bytes(p)")),
    }
}

/// `fs:read_bytes(p)`: the whole file as a vec of byte.
fn read_bytes(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "fs:read_bytes";

    let path = match strings_args(ctx, name, 1) {
        Ok(values) => values[0].clone(),
        Err(e) => return Err(e),
    };

    match fs::read(&path) {
        Ok(bytes) => Ok(bytes_cell(ctx, &bytes)),
        Err(e) => Err(io_error(name, "read", &path, e)),
    }
}

/// Writes or appends `data` (argument 1, a string or bytes) to the file in
/// argument 0, creating it.
fn put(
    ctx: &mut FireNativeFunctionCallContext,
    name: &str,
    as_bytes: bool,
    append: bool,
) -> Result<FireBindedCell, FireError> {
    match expect_args(ctx, name, 2) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let path = match arg_string(ctx, name, 0) {
        Ok(path) => path,
        Err(e) => return Err(e),
    };

    let data = if as_bytes {
        match arg_bytes(ctx, name, 1) {
            Ok(bytes) => bytes,
            Err(e) => return Err(e),
        }
    } else {
        match arg_string(ctx, name, 1) {
            Ok(text) => text.into_bytes(),
            Err(e) => return Err(e),
        }
    };

    let result = if append {
        OpenOptions::new()
            .append(true)
            .create(true)
            .open(&path)
            .and_then(|mut file| file.write_all(&data))
    } else {
        fs::write(&path, &data)
    };

    match result {
        Ok(()) => nil(),
        Err(e) => Err(io_error(name, "write", &path, e)),
    }
}

/// `fs:write(p, s)`: replaces the file's content (creating it).
fn write(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    put(ctx, "fs:write", false, false)
}

/// `fs:write_bytes(p, v)`.
fn write_bytes(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    put(ctx, "fs:write_bytes", true, false)
}

/// `fs:append(p, s)`: adds to the end of the file (creating it).
fn append(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    put(ctx, "fs:append", false, true)
}

/// `fs:append_bytes(p, v)`.
fn append_bytes(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    put(ctx, "fs:append_bytes", true, true)
}

// ======================
// Tests and metadata
// ======================

fn test_path(
    ctx: &mut FireNativeFunctionCallContext,
    name: &str,
    test: fn(&std::path::Path) -> bool,
) -> Result<FireBindedCell, FireError> {
    match strings_args(ctx, name, 1) {
        Ok(values) => Ok(bool_cell(test(std::path::Path::new(&values[0])))),
        Err(e) => Err(e),
    }
}

/// `fs:exists(p)`: never an error; `false` when it cannot be checked.
fn exists(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    test_path(ctx, "fs:exists", |path| path.exists())
}

/// `fs:is_file(p)`: follows links.
fn is_file(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    test_path(ctx, "fs:is_file", |path| path.is_file())
}

/// `fs:is_dir(p)`: follows links.
fn is_dir(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    test_path(ctx, "fs:is_dir", |path| path.is_dir())
}

fn modified_ms(metadata: &Metadata) -> Option<isize> {
    let modified = metadata.modified().ok()?;

    match modified.duration_since(UNIX_EPOCH) {
        Ok(elapsed) => isize::try_from(elapsed.as_millis()).ok(),
        Err(e) => isize::try_from(e.duration().as_millis()).ok().map(|ms| -ms),
    }
}

/// `fs:metadata(p)`: a `fs:Metadata`. `size`, `is_file`, `is_dir`,
/// `readonly` and `modified_ms` describe what a link points to;
/// `is_symlink` says whether `p` itself is a link. `modified_ms` is `nil`
/// when the platform does not record it.
fn metadata(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "fs:metadata";

    let path = match strings_args(ctx, name, 1) {
        Ok(values) => values[0].clone(),
        Err(e) => return Err(e),
    };

    let is_symlink = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata.file_type().is_symlink(),
        Err(e) => return Err(io_error(name, "read the metadata of", &path, e)),
    };

    let metadata = match fs::metadata(&path) {
        Ok(metadata) => metadata,
        Err(e) => return Err(io_error(name, "read the metadata of", &path, e)),
    };

    let modified = match modified_ms(&metadata) {
        Some(ms) => int_cell(ms),
        None => nil_cell(),
    };

    let size = isize::try_from(metadata.len()).unwrap_or(isize::MAX);

    new_typed_object(
        ctx,
        types.metadata,
        vec![
            ("size", int_cell(size)),
            ("is_file", bool_cell(metadata.is_file())),
            ("is_dir", bool_cell(metadata.is_dir())),
            ("is_symlink", bool_cell(is_symlink)),
            ("readonly", bool_cell(metadata.permissions().readonly())),
            ("modified_ms", modified),
        ],
    )
}

// ======================
// Directories
// ======================

/// `fs:list_dir(p)`: the names (not paths) of the entries, sorted.
fn list_dir(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "fs:list_dir";

    let path = match strings_args(ctx, name, 1) {
        Ok(values) => values[0].clone(),
        Err(e) => return Err(e),
    };

    let entries = match fs::read_dir(&path) {
        Ok(entries) => entries,
        Err(e) => return Err(io_error(name, "list", &path, e)),
    };

    let mut names = Vec::new();

    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => return Err(io_error(name, "list", &path, e)),
        };

        match entry.file_name().into_string() {
            Ok(entry_name) => names.push(entry_name),

            Err(entry_name) => {
                return Err(fail(format!(
                    "{name}() '{path}' has an entry whose name is not valid UTF-8: {}",
                    entry_name.to_string_lossy()
                )));
            }
        }
    }

    names.sort();

    Ok(string_vec_cell(ctx, names))
}

/// A function of one path that returns nothing.
fn path_action(
    ctx: &mut FireNativeFunctionCallContext,
    name: &str,
    what: &str,
    action: fn(&str) -> io::Result<()>,
) -> Result<FireBindedCell, FireError> {
    let path = match strings_args(ctx, name, 1) {
        Ok(values) => values[0].clone(),
        Err(e) => return Err(e),
    };

    match action(&path) {
        Ok(()) => nil(),
        Err(e) => Err(io_error(name, what, &path, e)),
    }
}

/// `fs:create_dir(p)`: an error if it already exists.
fn create_dir(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    path_action(ctx, "fs:create_dir", "create", |path| fs::create_dir(path))
}

/// `fs:create_dir_all(p)`: creates the missing parents too; no error if it
/// exists.
fn create_dir_all(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    path_action(ctx, "fs:create_dir_all", "create", |path| {
        fs::create_dir_all(path)
    })
}

/// `fs:remove_file(p)`.
fn remove_file(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    path_action(ctx, "fs:remove_file", "remove", |path| {
        fs::remove_file(path)
    })
}

/// `fs:remove_dir(p)`: only an empty directory.
fn remove_dir(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    path_action(ctx, "fs:remove_dir", "remove", |path| fs::remove_dir(path))
}

/// `fs:remove_dir_all(p)`: the directory and everything in it.
fn remove_dir_all(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    path_action(ctx, "fs:remove_dir_all", "remove", |path| {
        fs::remove_dir_all(path)
    })
}

/// `fs:copy(from, to)`: copies a file and returns the bytes copied.
fn copy(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "fs:copy";

    let values = match strings_args(ctx, name, 2) {
        Ok(values) => values,
        Err(e) => return Err(e),
    };

    match fs::copy(&values[0], &values[1]) {
        Ok(size) => Ok(int_cell(isize::try_from(size).unwrap_or(isize::MAX))),

        Err(e) => Err(fail(format!(
            "{name}() failed to copy '{}' to '{}': {e}",
            values[0], values[1]
        ))),
    }
}

/// `fs:rename(from, to)`: moves a file or directory.
fn rename(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "fs:rename";

    let values = match strings_args(ctx, name, 2) {
        Ok(values) => values,
        Err(e) => return Err(e),
    };

    match fs::rename(&values[0], &values[1]) {
        Ok(()) => nil(),

        Err(e) => Err(fail(format!(
            "{name}() failed to rename '{}' to '{}': {e}",
            values[0], values[1]
        ))),
    }
}

/// `fs:canonical(p)`: the absolute path with links resolved; an error if it
/// does not exist.
fn canonical(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "fs:canonical";

    let path = match strings_args(ctx, name, 1) {
        Ok(values) => values[0].clone(),
        Err(e) => return Err(e),
    };

    let resolved = match fs::canonicalize(&path) {
        Ok(resolved) => resolved,
        Err(e) => return Err(io_error(name, "resolve", &path, e)),
    };

    match resolved.into_os_string().into_string() {
        Ok(resolved) => Ok(string_cell(ctx, resolved)),
        Err(_) => Err(fail(format!(
            "{name}() the path of '{path}' is not valid UTF-8"
        ))),
    }
}

// ======================
// fs:File
// ======================

/// `fs:open(p, mode)`: a `fs:File`. `mode` is `"read"`, `"write"` (creates
/// and truncates), `"append"` (creates; writes go to the end) or
/// `"read_write"` (does not create).
fn open(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "fs:open";

    let values = match strings_args(ctx, name, 2) {
        Ok(values) => values,
        Err(e) => return Err(e),
    };

    let (path, mode) = (values[0].clone(), values[1].as_str());

    let mut options = OpenOptions::new();

    let (mode, readable, writable): (&'static str, bool, bool) = match mode {
        "read" => {
            options.read(true);
            ("read", true, false)
        }

        "write" => {
            options.write(true).create(true).truncate(true);
            ("write", false, true)
        }

        "append" => {
            options.append(true).create(true);
            ("append", false, true)
        }

        "read_write" => {
            options.read(true).write(true);
            ("read_write", true, true)
        }

        other => {
            return Err(fail(format!(
                "{name}() got an unknown mode {other:?}: use {OPEN_MODES}"
            )));
        }
    };

    let file = match options.open(&path) {
        Ok(file) => file,
        Err(e) => return Err(io_error(name, "open", &path, e)),
    };

    let id = FILES.with(|files| {
        files.insert(OpenFile {
            reader: BufReader::new(file),
            path,
            mode,
            readable,
            writable,
        })
    });

    new_handle_object(ctx, types.file, id, vec![])
}

/// Runs `f` on the open file the method was called on.
fn with_file<R>(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
    name: &str,
    arity: usize,
    f: impl FnOnce(&mut OpenFile) -> Result<R, FireError>,
) -> Result<R, FireError> {
    match expect_method_args(ctx, name, arity) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let id = match receiver_handle_id(ctx, name, "fs:File", types.file) {
        Ok(id) => id,
        Err(e) => return Err(e),
    };

    FILES.with(|files| files.with(id, name, f))
}

fn check_readable(name: &str, file: &OpenFile) -> Result<(), FireError> {
    if file.readable {
        Ok(())
    } else {
        Err(fail(format!(
            "{name}() cannot read from '{}': it was opened in \"{}\" mode",
            file.path, file.mode
        )))
    }
}

/// Before a write: the file must be writable, and data read ahead into the
/// buffer is dropped so the write lands at the position the program sees.
fn prepare_write(name: &str, file: &mut OpenFile) -> Result<(), FireError> {
    if !file.writable {
        return Err(fail(format!(
            "{name}() cannot write to '{}': it was opened in \"{}\" mode",
            file.path, file.mode
        )));
    }

    if !file.reader.buffer().is_empty() {
        // Seeking to an absolute position drops the read-ahead buffer and
        // moves the file to the position the program sees.
        let result = file
            .reader
            .stream_position()
            .and_then(|pos| file.reader.seek(SeekFrom::Start(pos)));

        match result {
            Ok(_) => {}
            Err(e) => return Err(io_error(name, "seek in", &file.path, e)),
        }
    }

    Ok(())
}

/// `f.read_line()`: the next line without `\n` / `\r\n`, or `nil` at the
/// end of the file.
fn file_read_line(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "fs:File.read_line";

    let line = with_file(ctx, types, name, 0, |file| {
        match check_readable(name, file) {
            Ok(()) => {}
            Err(e) => return Err(e),
        }

        let mut bytes = Vec::new();

        match file.reader.read_until(b'\n', &mut bytes) {
            Ok(0) => return Ok(None),
            Ok(_) => {}
            Err(e) => return Err(io_error(name, "read", &file.path, e)),
        }

        if bytes.ends_with(b"\n") {
            bytes.pop();

            if bytes.ends_with(b"\r") {
                bytes.pop();
            }
        }

        match String::from_utf8(bytes) {
            Ok(line) => Ok(Some(line)),
            Err(_) => Err(not_utf8(name, &file.path, "f.read_bytes(n)")),
        }
    });

    match line {
        Ok(line) => Ok(optional_string_cell(ctx, line)),
        Err(e) => Err(e),
    }
}

/// `f.read_all()`: the rest of the file, from the current position.
fn file_read_all(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "fs:File.read_all";

    let text = with_file(ctx, types, name, 0, |file| {
        match check_readable(name, file) {
            Ok(()) => {}
            Err(e) => return Err(e),
        }

        let mut bytes = Vec::new();

        match file.reader.read_to_end(&mut bytes) {
            Ok(_) => {}
            Err(e) => return Err(io_error(name, "read", &file.path, e)),
        }

        match String::from_utf8(bytes) {
            Ok(text) => Ok(text),
            Err(_) => Err(not_utf8(name, &file.path, "f.read_bytes(n)")),
        }
    });

    match text {
        Ok(text) => Ok(string_cell(ctx, text)),
        Err(e) => Err(e),
    }
}

/// `f.read_bytes(n)`: up to `n` bytes, or `nil` at the end of the file.
fn file_read_bytes(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "fs:File.read_bytes";

    match expect_method_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let n = match arg_non_negative_int(ctx, name, 1) {
        Ok(n) => n,
        Err(e) => return Err(e),
    };

    let bytes = with_file(ctx, types, name, 1, |file| {
        match check_readable(name, file) {
            Ok(()) => {}
            Err(e) => return Err(e),
        }

        let mut bytes = Vec::with_capacity(n.min(1 << 20));

        match (&mut file.reader).take(n as u64).read_to_end(&mut bytes) {
            Ok(_) => {}
            Err(e) => return Err(io_error(name, "read", &file.path, e)),
        }

        if bytes.is_empty() && n > 0 {
            Ok(None)
        } else {
            Ok(Some(bytes))
        }
    });

    match bytes {
        Ok(Some(bytes)) => Ok(bytes_cell(ctx, &bytes)),
        Ok(None) => nil(),
        Err(e) => Err(e),
    }
}

fn file_put(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
    name: &str,
    as_bytes: bool,
) -> Result<FireBindedCell, FireError> {
    match expect_method_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let data = if as_bytes {
        match arg_bytes(ctx, name, 1) {
            Ok(bytes) => bytes,
            Err(e) => return Err(e),
        }
    } else {
        match arg_string(ctx, name, 1) {
            Ok(text) => text.into_bytes(),
            Err(e) => return Err(e),
        }
    };

    let result = with_file(ctx, types, name, 1, |file| {
        match prepare_write(name, file) {
            Ok(()) => {}
            Err(e) => return Err(e),
        }

        match file.reader.get_mut().write_all(&data) {
            Ok(()) => Ok(()),
            Err(e) => Err(io_error(name, "write", &file.path, e)),
        }
    });

    match result {
        Ok(()) => nil(),
        Err(e) => Err(e),
    }
}

/// `f.write(s)`.
fn file_write(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    file_put(ctx, types, "fs:File.write", false)
}

/// `f.write_bytes(v)`.
fn file_write_bytes(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    file_put(ctx, types, "fs:File.write_bytes", true)
}

/// `f.flush()`: pushes written data to the system.
fn file_flush(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "fs:File.flush";

    match with_file(ctx, types, name, 0, |file| {
        match file.reader.get_mut().flush() {
            Ok(()) => Ok(()),
            Err(e) => Err(io_error(name, "flush", &file.path, e)),
        }
    }) {
        Ok(()) => nil(),
        Err(e) => Err(e),
    }
}

/// `f.seek(pos)`: moves to byte `pos` from the start.
fn file_seek(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "fs:File.seek";

    match expect_method_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let pos = match arg_non_negative_int(ctx, name, 1) {
        Ok(pos) => pos,
        Err(e) => return Err(e),
    };

    match with_file(ctx, types, name, 1, |file| {
        match file.reader.seek(SeekFrom::Start(pos as u64)) {
            Ok(_) => Ok(()),
            Err(e) => Err(io_error(name, "seek in", &file.path, e)),
        }
    }) {
        Ok(()) => nil(),
        Err(e) => Err(e),
    }
}

/// `f.position()`: the current byte position.
fn file_position(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "fs:File.position";

    match with_file(ctx, types, name, 0, |file| {
        match file.reader.stream_position() {
            Ok(pos) => Ok(pos),
            Err(e) => Err(io_error(name, "read the position in", &file.path, e)),
        }
    }) {
        Ok(pos) => Ok(int_cell(isize::try_from(pos).unwrap_or(isize::MAX))),
        Err(e) => Err(e),
    }
}

/// `f.path()`: the path it was opened with.
fn file_path(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "fs:File.path";

    match with_file(ctx, types, name, 0, |file| Ok(file.path.clone())) {
        Ok(path) => Ok(string_cell(ctx, path)),
        Err(e) => Err(e),
    }
}

/// `f.close()`: closes the file. Closing twice does nothing.
fn file_close(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "fs:File.close";

    match expect_method_args(ctx, name, 0) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let id = match receiver_handle_id(ctx, name, "fs:File", types.file) {
        Ok(id) => id,
        Err(e) => return Err(e),
    };

    let file = FILES.with(|files| files.close(id));

    if let Some(mut file) = file {
        match file.reader.get_mut().flush() {
            Ok(()) => {}
            Err(e) => return Err(io_error(name, "flush", &file.path, e)),
        }
    }

    nil()
}
