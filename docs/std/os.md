# `os`

```fire
import("os") as os;
```

The platform, the environment, the current directory and the program's
arguments. The process id and running programs are in
[`process`](process.md); paths in `path`.

## Platform

| Function       | Result                                              |
|----------------|-----------------------------------------------------|
| `name()`       | `"linux"`, `"macos"`, `"windows"`, ...              |
| `family()`     | `"unix"` or `"windows"`                             |
| `arch()`       | `"x86_64"`, `"aarch64"`, ...                        |
| `cpu_count()`  | how many threads can run in parallel, at least 1    |

## Arguments

`os:args()` is a `vec` of the program's arguments: the strings after the
file in `axol run <file.fire>`, or after `--` in a project's `axol run`:

```text
axol run tool.fire input.txt -v
axol run -- input.txt -v
```

```fire
io:println(os:args());   // ["input.txt", "-v"]
```

Everything after the file (or the `--`) goes to the program, even arguments
that look like Axol flags.

## Environment

| Function               | Result                                                         |
|------------------------|----------------------------------------------------------------|
| `env(name)`            | the value, or `nil` if it is not set; a non-UTF-8 value is an error |
| `set_env(name, value)` | sets the variable for this process and the programs it starts  |
| `remove_env(name)`     | unsets it (no error if it was not set)                         |
| `envs()`               | a `map` from name to value, sorted by name (variables that are not UTF-8 are left out) |

`set_env` and `remove_env` fail if the name is empty or contains `=` or NUL, and
`set_env` also if the value contains NUL. No variable can have such a name, so
`env("")` is `nil`, not an error.

## Directories

| Function                | Result                                                    |
|-------------------------|-----------------------------------------------------------|
| `current_dir()`         | the current directory                                     |
| `set_current_dir(path)` | changes it; relative paths everywhere use it afterwards   |
| `home_dir()`            | `HOME` (`USERPROFILE` on Windows), or `nil` if unset      |
| `temp_dir()`            | the directory for temporary files                         |
