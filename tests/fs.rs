mod common;

use common::*;

/// A program whose `main` is `body`, with a helper `p(name)` that joins
/// `name` to a new temporary directory.
fn fs_source(name: &str, body: &str) -> String {
    let dir = temp_dir(&format!("{name}_data"));
    let dir = dir.to_string_lossy().into_owned();

    format!(
        "import(\"io\") as io;\nimport(\"fs\") as fs;\nimport(\"path\") as path;\n\n\
         func p(name) {{ return path:join({dir:?}, name); }}\n\n\
         func main() {{\n{body}\n}}\n"
    )
}

fn fs_ok_p(name: &str, body: &str) -> String {
    run_ok(name, &fs_source(name, body))
}

fn fs_err_p(name: &str, body: &str) -> String {
    run_err(name, &fs_source(name, body))
}

#[test]
fn text_and_bytes_round_trip() {
    let out = fs_ok_p(
        "fs_round_trip",
        r#"
        fs:write(p("a.txt"), "ação\n");
        io:print(fs:read(p("a.txt")));
        fs:append(p("a.txt"), "more\n");
        io:print(fs:read(p("a.txt")));
        fs:write(p("a.txt"), "replaced");
        io:println(fs:read(p("a.txt")));

        fs:write_bytes(p("b.bin"), [0b, 255b, 10b]);
        fs:append_bytes(p("b.bin"), [1b]);
        io:println(fs:read_bytes(p("b.bin")));
        "#,
    );

    assert_eq!(out, "ação\nação\nmore\nreplaced\n[0, 255, 10, 1]\n");
}

#[test]
fn read_rejects_non_utf8() {
    let err = fs_err_p(
        "fs_read_binary",
        r#"
        fs:write_bytes(p("b.bin"), [255b, 254b]);
        fs:read(p("b.bin"));
        "#,
    );

    assert!(
        err.contains("is not valid UTF-8 text: use fs:read_bytes(p) to read bytes"),
        "{err}"
    );
}

#[test]
fn tests_and_metadata() {
    let out = fs_ok_p(
        "fs_metadata",
        r#"
        fs:write(p("f.txt"), "12345");
        fs:create_dir(p("d"));
        io:println(fs:exists(p("f.txt")), fs:exists(p("nope")), fs:is_file(p("f.txt")), fs:is_file(p("d")), fs:is_dir(p("d")), fs:is_dir(p("nope")));

        const m = fs:metadata(p("f.txt"));
        io:println(m is fs:Metadata, m.size, m.is_file, m.is_dir, m.is_symlink, m.readonly, m.modified_ms > 0);
        io:println(fs:metadata(p("d")).is_dir);
        "#,
    );

    assert_eq!(
        out,
        "true false true false true false\n\
         true 5 true false false false true\n\
         true\n"
    );
}

#[cfg(unix)]
#[test]
fn metadata_sees_symlinks() {
    let dir = temp_dir("fs_symlink_data");
    std::fs::write(dir.join("target.txt"), "abc").unwrap();
    std::os::unix::fs::symlink(dir.join("target.txt"), dir.join("link.txt")).unwrap();

    let link = dir.join("link.txt").to_string_lossy().into_owned();
    let target = std::fs::canonicalize(dir.join("target.txt"))
        .unwrap()
        .to_string_lossy()
        .into_owned();

    let out = run_ok(
        "fs_symlink",
        &program(
            &["io", "fs"],
            &format!(
                "const m = fs:metadata({link:?});\nio:println(m.is_symlink, m.is_file, m.size);\nio:println(fs:canonical({link:?}));"
            ),
        ),
    );

    assert_eq!(out, format!("true true 3\n{target}\n"));
}

#[test]
fn directories() {
    let out = fs_ok_p(
        "fs_dirs",
        r#"
        fs:create_dir(p("b"));
        fs:create_dir_all(p("a/x/y"));
        fs:create_dir_all(p("a/x/y"));
        fs:write(p("c.txt"), "");
        fs:write(p("B.txt"), "");
        io:println(fs:list_dir(p("")));
        io:println(fs:list_dir(p("a")));

        fs:remove_dir(p("b"));
        fs:remove_file(p("c.txt"));
        fs:remove_dir_all(p("a"));
        io:println(fs:list_dir(p("")));
        "#,
    );

    assert_eq!(
        out,
        "[\"B.txt\", \"a\", \"b\", \"c.txt\"]\n[\"x\"]\n[\"B.txt\"]\n"
    );
}

#[test]
fn create_dir_twice_is_an_error() {
    let err = fs_err_p(
        "fs_create_twice",
        r#"
        fs:create_dir(p("d"));
        fs:create_dir(p("d"));
        "#,
    );

    assert!(err.contains("fs:create_dir() failed to create '"), "{err}");
    assert!(err.contains("File exists"), "{err}");
}

#[test]
fn remove_dir_needs_empty() {
    let err = fs_err_p(
        "fs_remove_full",
        r#"
        fs:create_dir(p("d"));
        fs:write(p("d/f"), "x");
        fs:remove_dir(p("d"));
        "#,
    );

    assert!(err.contains("fs:remove_dir() failed to remove '"), "{err}");
}

#[test]
fn copy_rename_canonical() {
    let out = fs_ok_p(
        "fs_copy",
        r#"
        fs:write(p("a.txt"), "hello");
        io:println(fs:copy(p("a.txt"), p("b.txt")));
        fs:rename(p("b.txt"), p("c.txt"));
        io:println(fs:exists(p("b.txt")), fs:read(p("c.txt")));
        io:println(fs:canonical(p("./a.txt")) == fs:canonical(p("a.txt")), path:is_absolute(fs:canonical(p("a.txt"))));
        "#,
    );

    assert_eq!(out, "5\nfalse hello\ntrue true\n");
}

#[test]
fn missing_file_error_names_the_path() {
    let err = run_err(
        "fs_missing",
        &program(&["fs"], r#"fs:read("/definitely/missing.txt");"#),
    );

    assert!(
        err.contains(
            "fs:read() failed to read '/definitely/missing.txt': No such file or directory"
        ),
        "{err}"
    );
}

#[test]
fn file_read_lines() {
    let out = fs_ok_p(
        "fs_file_lines",
        r#"
        fs:write(p("l.txt"), "one\r\ntwo\n\nlast");
        const f = fs:open(p("l.txt"), "read");
        io:println(f is fs:File);

        var line = f.read_line();

        while line != nil {
            io:println("[" .. line .. "]");
            line = f.read_line();
        }

        io:println(f.read_line());
        f.close();
        "#,
    );

    assert_eq!(out, "true\n[one]\n[two]\n[]\n[last]\nnil\n");
}

#[test]
fn file_bytes_seek_position() {
    let out = fs_ok_p(
        "fs_file_seek",
        r#"
        fs:write(p("s.txt"), "abcdef");
        const f = fs:open(p("s.txt"), "read");
        io:println(f.read_bytes(2), f.position());
        f.seek(4);
        io:println(f.read_all(), f.position());
        io:println(f.read_bytes(3));
        f.seek(1);
        io:println(f.read_bytes(100));
        io:println(f.path() == p("s.txt"));
        f.close();
        "#,
    );

    assert_eq!(
        out,
        "[97, 98] 2\nef 6\nnil\n[98, 99, 100, 101, 102]\ntrue\n"
    );
}

#[test]
fn file_write_modes() {
    let out = fs_ok_p(
        "fs_file_write",
        r#"
        const w = fs:open(p("w.txt"), "write");
        w.write("hello ");
        w.write_bytes([119b, 111b]);
        w.flush();
        w.close();
        io:println(fs:read(p("w.txt")));

        const a = fs:open(p("w.txt"), "append");
        a.write("rld");
        a.close();
        io:println(fs:read(p("w.txt")));

        const rw = fs:open(p("w.txt"), "read_write");
        io:println(rw.read_bytes(5));
        rw.write("_");
        rw.close();
        io:println(fs:read(p("w.txt")));
        "#,
    );

    assert_eq!(
        out,
        "hello wo\nhello world\n[104, 101, 108, 108, 111]\nhello_world\n"
    );
}

#[test]
fn file_mode_errors() {
    let err = fs_err_p(
        "fs_write_read_mode",
        r#"
        fs:write(p("r.txt"), "x");
        const f = fs:open(p("r.txt"), "read");
        f.write("y");
        "#,
    );
    assert!(
        err.contains("fs:File.write() cannot write to '")
            && err.contains("it was opened in \"read\" mode"),
        "{err}"
    );

    let err = fs_err_p(
        "fs_read_write_mode",
        r#"
        const f = fs:open(p("w.txt"), "write");
        f.read_line();
        "#,
    );
    assert!(
        err.contains("fs:File.read_line() cannot read from '") && err.contains("\"write\" mode"),
        "{err}"
    );

    let err = fs_err_p("fs_bad_mode", r#"fs:open(p("x.txt"), "rw");"#);
    assert!(
        err.contains("fs:open() got an unknown mode \"rw\": use \"read\", \"write\", \"append\" or \"read_write\""),
        "{err}"
    );

    let err = fs_err_p(
        "fs_read_write_missing",
        r#"fs:open(p("missing.txt"), "read_write");"#,
    );
    assert!(err.contains("fs:open() failed to open '"), "{err}");
}

#[test]
fn file_close_rules() {
    let err = fs_err_p(
        "fs_closed",
        r#"
        fs:write(p("c.txt"), "x");
        const f = fs:open(p("c.txt"), "read");
        f.close();
        f.close();
        io:println("closed twice");
        f.read_line();
        "#,
    );

    assert!(
        err.contains("fs:File.read_line() called on a closed file"),
        "{err}"
    );
}
