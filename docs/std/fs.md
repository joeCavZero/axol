# `fs`

```fire
import("fs") as fs;
```

Files and directories on disk. Paths are strings, relative to the current
directory (`os:current_dir()`); build them with [`path`](path.md).

An error names the call, the path and the system's message:

```text
fs:read() failed to read 'a.txt': No such file or directory (os error 2)
```

Every call blocks every Fire thread until the disk answers.

## Whole files

| Function                | Result                                                                 |
|-------------------------|------------------------------------------------------------------------|
| `read(p)`               | the file as a string; text that is not UTF-8 is an error (use `read_bytes`) |
| `read_bytes(p)`         | the file as a `vec` of `byte`                                          |
| `write(p, s)`           | replaces the content with `s`, creating the file                       |
| `write_bytes(p, v)`     | same, with bytes                                                       |
| `append(p, s)`          | adds `s` at the end, creating the file                                 |
| `append_bytes(p, v)`    | same, with bytes                                                       |

## Tests and metadata

| Function         | Result                                                              |
|------------------|---------------------------------------------------------------------|
| `exists(p)`      | `bool`, never an error                                              |
| `is_file(p)`     | `bool`, follows links                                               |
| `is_dir(p)`      | `bool`, follows links                                               |
| `metadata(p)`    | a `fs:Metadata`                                                     |

`fs:Metadata` has `size` (`int`, bytes), `is_file`, `is_dir`, `readonly`
and `modified_ms` (`int` ms since the epoch, or `nil` if the platform does
not record it), all about what a link points to, and `is_symlink`, about
`p` itself. `mode` has the permission bits, an `int` as in
[`set_mode`](#links-and-permissions), or `nil` on Windows. So the metadata of a broken link, one that points to nothing, is an
error, and `exists` is `false` for it.

## Directories and moving

| Function               | Result                                                       |
|------------------------|--------------------------------------------------------------|
| `list_dir(p)`          | the **names** (not paths) of the entries, sorted             |
| `create_dir(p)`        | creates one directory; an error if it exists                 |
| `create_dir_all(p)`    | creates it and its missing parents; fine if it exists        |
| `remove_file(p)`       | removes a file                                               |
| `remove_dir(p)`        | removes an **empty** directory                               |
| `remove_dir_all(p)`    | removes a directory and everything in it                     |
| `copy(from, to)`       | copies a file; returns the bytes copied, `int`               |
| `rename(from, to)`     | moves a file or directory                                    |
| `canonical(p)`         | the absolute path with links resolved; an error if it does not exist |

## Links and permissions

| Function                 | Result                                                      |
|--------------------------|-------------------------------------------------------------|
| `symlink(target, link)`  | creates `link`, a link to `target`                          |
| `hard_link(from, to)`    | makes `to` another name of the file `from`                  |
| `read_link(p)`           | what the link `p` points to, as it was given to `symlink`; an error if `p` is not a link |
| `set_readonly(p, on)`    | with `true`, nobody can write to it; with `false`, its owner can |
| `set_mode(p, mode)`      | sets the permission bits, only on unix                      |

- A relative `target` starts at the directory of `link`, not at the current one. It
  does not have to exist.
- Windows may only let an administrator, or a system in developer mode, create
  links. There, a link to a directory is of another kind, which `symlink` chooses by
  looking at `target`: create the directory first.
- `mode` is an `int`, and Fire has no numbers in octal, so add the bits: 256, 128 and
  64 let the owner read, write and execute; 32, 16 and 8, the group; and 4, 2 and 1,
  the others. `rw-r--r--`, or 644 in octal, is 420, and `rwxr-xr-x`, or 755, is 493.
- On Windows `set_mode` fails with `fs:set_mode() is only available on unix`.
- `set_readonly` and `set_mode` follow links.

## `fs:File`

`fs:open(p, mode)` returns a `fs:File`. `mode` is one of:

| Mode            | Reads | Writes | If missing | If present       |
|-----------------|-------|--------|------------|------------------|
| `"read"`        | yes   | no     | error      | kept             |
| `"write"`       | no    | yes    | created    | emptied          |
| `"append"`      | no    | at the end | created | kept            |
| `"read_write"`  | yes   | yes    | error      | kept             |

| Method            | Result                                                                |
|-------------------|-----------------------------------------------------------------------|
| `read_line()`     | the next line without `\n` / `\r\n`, or `nil` at the end              |
| `read_all()`      | the rest of the file as a string                                      |
| `read_bytes(n)`   | up to `n` bytes as a `vec` of `byte`, or `nil` at the end. With `n` 0, always an empty vec |
| `write(s)`        | writes `s` at the current position                                    |
| `write_bytes(v)`  | writes bytes                                                          |
| `flush()`         | pushes written data to the system                                     |
| `seek(pos)`       | moves to byte `pos` from the start                                    |
| `position()`      | the current byte position, `int`                                      |
| `path()`          | the path it was opened with                                           |
| `lock()`, `lock_shared()` | locks the file, waiting if needed: see [Locks](#locks)        |
| `try_lock()`, `try_lock_shared()` | locks it only if there is no need to wait: whether it did |
| `unlock()`        | releases the lock                                                     |
| `close()`         | closes it; closing twice does nothing                                 |

`read_line` and `read_all` fail if the text is not UTF-8: use `read_bytes`.

Reading a file opened for writing (or the other way around) is an error that
names the mode. Using a closed file is an error, even to ask for its `path()`:
only `close()` still works. A file that is never closed
stays open until the program ends.

```fire
const f = fs:open("notes.txt", "read");
var line = f.read_line();

while line != nil {
    io:println(line);
    line = f.read_line();
}

f.close();
```

### Locks

A lock keeps programs that use the same file from getting in each other's way:

- With `lock()`, no other `fs:File` can have a lock on the file, of any kind.
- With `lock_shared()`, others can have shared locks, but not the one of `lock()`.
  It is for who only reads.

`lock()` and `lock_shared()` wait for the others to release theirs, and meanwhile
**no** thread of the program runs. If the lock is held by another thread of the
same program, it waits forever. With more than one thread, use this:

```fire
while !f.try_lock() { threads:yield(); }
```

- A lock belongs to the `fs:File`, not to the program or to the thread: two
  `fs:open` of the same file are in each other's way, even in one program.
- `unlock()` and `close()` release it, and so does the end of the program.
- On unix locks are only advice: they stop who asks for a lock, not who reads or
  writes without asking. On Windows they stop those too.
- Calling `lock()` or `lock_shared()` on a `fs:File` that already has a lock depends on
  the system: call `unlock()` first.
