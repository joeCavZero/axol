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
`p` itself. So the metadata of a broken link, one that points to nothing, is an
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
