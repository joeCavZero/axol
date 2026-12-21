# `path`

```fire
import("path") as path;
```

Lexical path manipulation: every function works on the text of the path and
**never touches the disk**, except `absolute`, which reads the current
directory. Reading and writing files is [`fs`](fs.md).

| Name                       | Result                                                                 |
|----------------------------|------------------------------------------------------------------------|
| `sep`                      | the separator, `"/"` (or `"\\"` on Windows)                            |
| `join(a, b, ...)`          | the paths joined with the separator (1 or more strings)                |
| `parent(p)`                | `p` without its last component, or `nil` (`"a.txt"`, `"/"`)            |
| `file_name(p)`             | the last component, or `nil` (`"/"`, `"a/.."`)                         |
| `stem(p)`                  | the file name without its extension, or `nil`                          |
| `extension(p)`             | the extension without the dot, or `nil`                                |
| `with_extension(p, ext)`   | `p` with its extension replaced or added; `""` removes it              |
| `is_absolute(p)`           | `bool`                                                                 |
| `components(p)`            | `vec` of the parts; the root is the separator                          |
| `normalize(p)`             | `.` removed and `..` resolved on the text (links are not followed)     |
| `absolute(p)`              | `p` made absolute against the current directory (not normalized, links not resolved) |

## `join`

Like Rust's `PathBuf::push`, an absolute path in the middle **replaces**
everything before it:

```fire
path:join("a", "b", "c.txt");   // "a/b/c.txt"
path:join("a", "/b", "c");      // "/b/c"
```

## File names

```fire
path:file_name("/home/fire/a.tar.gz");  // "a.tar.gz"
path:stem("a.tar.gz");                  // "a.tar"
path:extension("a.tar.gz");             // "gz"
path:extension(".bashrc");              // nil: a leading dot is not an extension
path:parent("notes.txt");               // nil
```

## `normalize`

```fire
path:normalize("a/./b/../c");   // "a/c"
path:normalize("/../a");        // "/a": `..` past the root is dropped
path:normalize("../a");         // "../a": kept at the start of a relative path
path:normalize("a/..");         // "."
```

Being lexical, `normalize("link/..")` is `"."` even when `link` points
elsewhere. Use `fs:canonical(p)` to resolve links against the disk.
