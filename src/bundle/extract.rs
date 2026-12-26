//! The files of a running `.axol`, on disk: `ffi` and `fs` need real ones.
//!
//! They go to a new folder of the system's temporary one, only for this run:
//!
//! ```text
//! axol-run-<pid>-<nanos>/
//!     lock        locked while the program runs
//!     0/          the files of the program
//!     1/          the files of a library
//! ```
//!
//! It is deleted when the program ends. `process:exit`, Ctrl+C, a crash or, on
//! Windows, a DLL that the program did not close leave it there, without the
//! lock: the next extraction deletes it.

use std::collections::HashMap;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use super::bytes::AxolCrc32;
use super::index::{AxolBundledFile, damaged};

const PREFIX: &str = "axol-run-";
const LOCK: &str = "lock";

/// How many folders to try to create. One is enough, unless another program
/// takes it for an abandoned one before it is locked.
const ATTEMPTS: usize = 20;

#[derive(Debug)]
pub struct AxolExtraction {
    dir: PathBuf,

    /// Locked. `None` only while the folder is being deleted.
    lock: Option<File>,

    /// The packages already extracted, by number.
    folders: HashMap<usize, PathBuf>,
}

impl AxolExtraction {
    /// Creates the folder, and deletes the abandoned ones.
    pub fn new() -> Result<Self, String> {
        let temp = std::env::temp_dir();

        // `package:path` is absolute, and the program may leave this folder.
        let temp = match crate::project::canonicalize(&temp) {
            Ok(temp) => temp,
            Err(e) => return Err(format!("failed to open '{}': {e}", temp.to_string_lossy())),
        };

        let mut problem = io::Error::from(ErrorKind::AlreadyExists);

        for _ in 0..ATTEMPTS {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_nanos());

            let dir = temp.join(format!("{PREFIX}{}-{nanos}", std::process::id()));

            match create_locked(&dir) {
                Ok(Some(lock)) => {
                    clean_abandoned(&temp, &dir);

                    return Ok(Self {
                        dir,
                        lock: Some(lock),
                        folders: HashMap::new(),
                    });
                }

                Ok(None) => {}
                Err(e) if e.kind() == ErrorKind::AlreadyExists => problem = e,

                Err(e) => {
                    problem = e;
                    break;
                }
            }
        }

        Err(format!(
            "failed to create a folder in '{}': {problem}",
            temp.to_string_lossy()
        ))
    }

    /// The folder of the package `number`, whose `files` are in `bundle` at
    /// the given places. `shown` is the name of the `.axol`.
    pub fn folder(
        &mut self,
        number: usize,
        files: &[(AxolBundledFile, u64)],
        bundle: &mut File,
        shown: &str,
    ) -> Result<PathBuf, String> {
        if let Some(folder) = self.folders.get(&number) {
            return Ok(folder.clone());
        }

        let folder = self.dir.join(number.to_string());

        match extract_all(&folder, files, bundle, shown) {
            Ok(()) => {
                self.folders.insert(number, folder.clone());
                Ok(folder)
            }

            Err(problem) => {
                // A `try` may call it again.
                let _ = fs::remove_dir_all(&folder);
                Err(problem)
            }
        }
    }
}

impl Drop for AxolExtraction {
    fn drop(&mut self) {
        if let Some(lock) = self.lock.take() {
            remove(&self.dir, lock);
        }
    }
}

/// Creates `dir`, which must not exist, and its lock. `None` if someone
/// deleted it before it was locked.
fn create_locked(dir: &Path) -> io::Result<Option<File>> {
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = DirBuilder::new();

    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);

    // Fails if it exists: someone else could have put files there.
    builder.create(dir)?;

    let path = dir.join(LOCK);

    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path);

    let lock = match lock {
        Ok(lock) => lock,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),

        Err(e) => {
            let _ = fs::remove_dir(dir);
            return Err(e);
        }
    };

    if let Err(e) = lock.lock() {
        remove(dir, lock);
        return Err(e);
    }

    // Before the lock, it looked abandoned. The lock is the last file to go.
    if path.is_file() {
        Ok(Some(lock))
    } else {
        Ok(None)
    }
}

/// Deletes a folder whose lock is ours. The lock goes last: without it, no
/// one would ever delete what is left.
fn remove(dir: &Path, lock: File) {
    let mut is_empty = true;

    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        if entry.file_name() == LOCK {
            continue;
        }

        // Neither follows links.
        let removed = match entry.file_type() {
            Ok(kind) if kind.is_dir() => fs::remove_dir_all(entry.path()),
            _ => fs::remove_file(entry.path()),
        };

        is_empty &= removed.is_ok();
    }

    if !is_empty {
        return;
    }

    // Windows does not delete an open file.
    drop(lock);

    let _ = fs::remove_file(dir.join(LOCK));
    let _ = fs::remove_dir(dir);
}

/// Deletes the folders in `temp` of programs that no longer run. `own` is the
/// one of this run. A folder that can't be deleted is not a problem.
fn clean_abandoned(temp: &Path, own: &Path) {
    let Ok(own_metadata) = fs::symlink_metadata(own) else {
        return;
    };

    for entry in fs::read_dir(temp).into_iter().flatten().flatten() {
        let dir = entry.path();

        if dir == own || !entry.file_name().to_string_lossy().starts_with(PREFIX) {
            continue;
        }

        // Not through a link, whose metadata is its own here.
        let is_ours = fs::symlink_metadata(&dir)
            .is_ok_and(|metadata| metadata.is_dir() && same_user(&metadata, &own_metadata));

        if !is_ours {
            continue;
        }

        let path = dir.join(LOCK);

        if !fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.is_file()) {
            continue;
        }

        if let Ok(lock) = OpenOptions::new().read(true).write(true).open(&path)
            && lock.try_lock().is_ok()
        {
            remove(&dir, lock);
        }
    }
}

/// Another user could change their folder for a link while it is deleted.
#[cfg(unix)]
fn same_user(one: &fs::Metadata, other: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;

    one.uid() == other.uid()
}

/// Each user has a temporary folder of their own.
#[cfg(not(unix))]
fn same_user(_: &fs::Metadata, _: &fs::Metadata) -> bool {
    true
}

fn extract_all(
    folder: &Path,
    files: &[(AxolBundledFile, u64)],
    bundle: &mut File,
    shown: &str,
) -> Result<(), String> {
    let failed =
        |path: &Path, e: io::Error| format!("failed to create '{}': {e}", path.to_string_lossy());

    fs::create_dir(folder).map_err(|e| failed(folder, e))?;

    for (file, offset) in files {
        // The index was checked: no part leaves the folder.
        let path = file
            .path
            .split('/')
            .fold(folder.to_path_buf(), |dir, part| dir.join(part));

        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| failed(parent, e))?;
        }

        let mut options = OpenOptions::new();
        options.write(true).create_new(true);

        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(
            &mut options,
            if file.executable { 0o755 } else { 0o644 },
        );

        let mut out = options.open(&path).map_err(|e| failed(&path, e))?;

        bundle
            .seek(SeekFrom::Start(*offset))
            .map_err(|e| format!("failed to read '{shown}': {e}"))?;

        let copied = copy_with_crc(&mut bundle.take(file.size), &mut out)
            .map_err(|e| format!("failed to extract '{}': {e}", file.path))?;

        if copied != (file.size, file.crc) {
            return Err(damaged(shown, &format!("'{}' changed", file.path)));
        }
    }

    Ok(())
}

/// Copies everything; gives how many bytes and their CRC32.
pub(super) fn copy_with_crc(from: &mut impl Read, to: &mut impl Write) -> io::Result<(u64, u32)> {
    let mut buffer = vec![0; 64 * 1024];
    let mut crc = AxolCrc32::default();
    let mut size = 0;

    loop {
        let count = match from.read(&mut buffer) {
            Ok(0) => return Ok((size, crc.value())),
            Ok(count) => count,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };

        crc.add(&buffer[..count]);
        to.write_all(&buffer[..count])?;
        size += count as u64;
    }
}
