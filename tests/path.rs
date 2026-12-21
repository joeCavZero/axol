#![cfg(unix)]

mod common;

use common::*;

fn path_ok(name: &str, body: &str) -> String {
    run_ok(name, &program(&["io", "path"], body))
}

#[test]
fn join() {
    let out = path_ok(
        "path_join",
        r#"
        io:println(path:join("a", "b", "c.txt"));
        io:println(path:join("a/", "b"));
        io:println(path:join("a", "/b", "c"));
        io:println(path:join("only"));
        io:println(path:sep);
        "#,
    );

    assert_eq!(out, "a/b/c.txt\na/b\n/b/c\nonly\n/\n");
}

#[test]
fn join_needs_an_argument() {
    let err = run_err("path_join_none", &program(&["path"], "path:join();"));

    assert!(
        err.contains("path:join() expected at least 1 argument, got 0"),
        "{err}"
    );
}

#[test]
fn parts() {
    let out = path_ok(
        "path_parts",
        r#"
        for each p in ["/home/fire/a.tar.gz", "notes.txt", ".bashrc", "/", "dir/", "a/..", ""] {
            io:println("[" .. p .. "]", path:parent(p), path:file_name(p), path:stem(p), path:extension(p));
        }
        "#,
    );

    assert_eq!(
        out,
        "[/home/fire/a.tar.gz] /home/fire a.tar.gz a.tar gz\n\
         [notes.txt] nil notes.txt notes txt\n\
         [.bashrc] nil .bashrc .bashrc nil\n\
         [/] nil nil nil nil\n\
         [dir/] nil dir dir nil\n\
         [a/..] a nil nil nil\n\
         [] nil nil nil nil\n"
    );
}

#[test]
fn with_extension_and_is_absolute() {
    let out = path_ok(
        "path_with_ext",
        r#"
        io:println(path:with_extension("a/b.txt", "md"), path:with_extension("a/b", "rs"), path:with_extension("a.tar.gz", ""));
        io:println(path:is_absolute("/a"), path:is_absolute("a"), path:is_absolute("./a"));
        "#,
    );

    assert_eq!(out, "a/b.md a/b.rs a.tar\ntrue false false\n");
}

#[test]
fn normalize() {
    let out = path_ok(
        "path_normalize",
        r#"
        for each p in ["a/./b/../c", "/../a", "../a", "a/../..", "a/..", "./a//b/", "/a/b/../../.."] {
            io:print(path:normalize(p), "");
        }
        io:println();
        "#,
    );

    assert_eq!(out, "a/c /a ../a .. . a/b / \n");
}

#[test]
fn components() {
    let out = path_ok(
        "path_components",
        r#"
        io:println(path:components("/usr//local/./bin"));
        io:println(path:components("../a/b"));
        io:println(path:components("./a"));
        "#,
    );

    assert_eq!(
        out,
        "[\"/\", \"usr\", \"local\", \"bin\"]\n\
         [\"..\", \"a\", \"b\"]\n\
         [\".\", \"a\"]\n"
    );
}

#[test]
fn absolute_uses_the_current_directory() {
    let out = path_ok(
        "path_absolute",
        r#"
        io:println(path:absolute("/x/../y"));
        io:println(path:is_absolute(path:absolute("rel/file")));
        "#,
    );

    assert_eq!(out, "/x/../y\ntrue\n");
}
