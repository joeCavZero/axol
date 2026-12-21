#![cfg(any(target_os = "linux", target_os = "macos"))]

mod common;

use common::*;

#[cfg(target_os = "linux")]
const LIBM: &str = "libm.so.6";
#[cfg(target_os = "linux")]
const LIBC: &str = "libc.so.6";

#[cfg(target_os = "macos")]
const LIBM: &str = "/usr/lib/libSystem.B.dylib";
#[cfg(target_os = "macos")]
const LIBC: &str = "/usr/lib/libSystem.B.dylib";

/// `body` as `main`, with `libm` and `libc` already open.
fn ffi_source(body: &str) -> String {
    program(
        &["io", "ffi"],
        &format!("const libm = ffi:open({LIBM:?});\nconst libc = ffi:open({LIBC:?});\n{body}"),
    )
}

fn ffi_ok(name: &str, body: &str) -> String {
    run_ok(name, &ffi_source(body))
}

fn ffi_err(name: &str, body: &str) -> String {
    run_err(name, &ffi_source(body))
}

#[test]
fn math_functions() {
    let out = ffi_ok(
        "ffi_math",
        r#"
        io:println(libm.bind("sqrt", ["f64"], "f64")(2.0f64));
        io:println(libm.bind("pow", ["f64", "f64"], "f64")(2.0f64, 10.0f64));
        io:println(libm.bind("ldexp", ["f64", "i32"], "f64")(1.5f64, 3));
        io:println(libm.bind("sqrtf", ["f32"], "f32")(16.0), libm.bind("sqrtf", ["f32"], "f32")(16.0) is f32);
        io:println(libc.bind("abs", ["i32"], "i32")(-5));
        io:println(libm is ffi:Library, libm.path() == "LIBM_PATH");
        "#
        .replace("LIBM_PATH", LIBM)
        .as_str(),
    );

    assert_eq!(out, "1.4142135623730951\n1024\n12\n4 true\n5\ntrue true\n");
}

#[test]
fn strings_cross_the_boundary() {
    let source = ffi_source(
        r#"
        const strlen = libc.bind("strlen", ["cstr"], "usize");
        io:println(strlen("ação"), strlen(""));

        const getenv = libc.bind("getenv", ["cstr"], "cstr");
        io:println(getenv("AXOL_FFI_VAR"), getenv("AXOL_FFI_MISSING"));

        const s = ffi:cstring("hi");
        io:println(libc.bind("strlen", ["ptr"], "usize")(s), ffi:read_cstring(s), ffi:read_cstring(ffi:null));
        ffi:free(s);
        "#,
    );

    let output = run_source_with("ffi_strings", &source, &[], &[("AXOL_FFI_VAR", "fire")]);

    assert_clean_success(&output);
    assert_eq!(stdout(&output), "6 0\nfire nil\n2 hi nil\n");
}

#[test]
fn memory_with_alloc() {
    let out = ffi_ok(
        "ffi_memory",
        r#"
        const memset = libc.bind("memset", ["ptr", "i32", "usize"], "ptr");
        const memcpy = libc.bind("memcpy", ["ptr", "ptr", "usize"], "ptr");

        const a = ffi:alloc(8);
        const b = ffi:alloc(8);
        io:println(ffi:read_bytes(a, 4));
        io:println(memset(a, 65, 4u) == a);
        memcpy(b, a, 3u);
        io:println(ffi:read_bytes(a, 5), ffi:read_bytes(b, 4));

        ffi:write_bytes(b, [1b, 2b]);
        io:println(ffi:read_bytes(b, 3));

        ffi:free(a);
        ffi:free(b);
        "#,
    );

    assert_eq!(
        out,
        "[0, 0, 0, 0]\ntrue\n[65, 65, 65, 65, 0] [65, 65, 65, 0]\n[1, 2, 65]\n"
    );
}

#[test]
fn struct_with_offsets() {
    let out = ffi_ok(
        "ffi_struct",
        r#"
        // struct { int8_t a; int32_t b; double c; uint16_t d; } on 64-bit:
        // a at 0, b at 4, c at 8, d at 16; size 24.
        const s = ffi:alloc(24);
        ffi:write(s, "i8", -3);
        ffi:write(s, "i32", 100000, 4);
        ffi:write(s, "f64", 2.5f64, 8);
        ffi:write(s, "u16", 65535u, 16);
        ffi:write(s, "bool", true, 18);

        io:println(ffi:read(s, "i8"), ffi:read(s, "i32", 4), ffi:read(s, "f64", 8), ffi:read(s, "u16", 16), ffi:read(s, "bool", 18));
        io:println(ffi:read(s, "u8"), ffi:read(s, "ptr", 20) is uint);
        io:println(ffi:sizeof("i32"), ffi:sizeof("f64"), ffi:sizeof("ptr"), ffi:sizeof("c_long"));
        ffi:free(s);
        "#,
    );

    assert_eq!(out, "-3 100000 2.5 65535 true\n253 true\n4 8 8 8\n");
}

#[test]
fn library_name_and_has() {
    let out = ffi_ok(
        "ffi_library_name",
        r#"
        io:println(ffi:library_name("sqlite3"));
        io:println(libm.has("cos"), libm.has("axol_no_such_symbol"));
        "#,
    );

    let expected = if cfg!(target_os = "macos") {
        "libsqlite3.dylib"
    } else {
        "libsqlite3.so"
    };

    assert_eq!(out, format!("{expected}\ntrue false\n"));
}

#[test]
fn bind_errors() {
    let err = ffi_err("ffi_bad_type", r#"libm.bind("sqrt", ["double"], "f64");"#);
    assert!(
        err.contains("ffi:Library.bind() 'sqrt': unknown type \"double\" (valid: void, bool, i8, i16, i32, i64, isize, u8, u16, u32, u64, usize, c_long, c_ulong, f32, f64, ptr, cstr)"),
        "{err}"
    );

    let err = ffi_err(
        "ffi_seven",
        r#"libm.bind("sqrt", ["i32", "i32", "i32", "i32", "i32", "i32", "i32"], "void");"#,
    );
    assert!(
        err.contains("supports at most 6 parameters, got 7"),
        "{err}"
    );

    let err = ffi_err(
        "ffi_f32_five",
        r#"libm.bind("sqrt", ["f32", "i32", "i32", "i32", "i32"], "void");"#,
    );
    assert!(
        err.contains("\"f32\" parameters are supported in functions of up to 4 parameters, not 5"),
        "{err}"
    );

    let err = ffi_err(
        "ffi_missing_symbol",
        r#"libm.bind("axol_nope", [], "void");"#,
    );
    assert!(
        err.contains("ffi:Library.bind() symbol 'axol_nope' not found in"),
        "{err}"
    );
}

#[test]
fn call_errors() {
    let err = ffi_err("ffi_wrong_type", r#"libc.bind("abs", ["u32"], "u32")(5);"#);
    assert!(
        err.contains("abs() argument 1: expected uint for \"u32\", got int"),
        "{err}"
    );

    let err = ffi_err(
        "ffi_out_of_range",
        r#"libc.bind("abs", ["i8"], "i8")(300);"#,
    );
    assert!(
        err.contains("abs() argument 1: 300 is out of range for \"i8\" (-128 to 127)"),
        "{err}"
    );

    let err = ffi_err(
        "ffi_arity",
        r#"libm.bind("sqrt", ["f64"], "f64")(1.0f64, 2.0f64);"#,
    );
    assert!(err.contains("sqrt() expected 1 argument, got 2"), "{err}");
}

#[test]
fn memory_errors() {
    let err = ffi_err("ffi_free_unknown", "ffi:free(12345u);");
    assert!(
        err.contains(
            "ffi:free() 0x3039 was not allocated by ffi:alloc or ffi:cstring, or was already freed"
        ),
        "{err}"
    );

    let err = ffi_err(
        "ffi_double_free",
        "const p = ffi:alloc(4); ffi:free(p); ffi:free(p);",
    );
    assert!(err.contains("or was already freed"), "{err}");

    let err = ffi_err("ffi_read_null", r#"ffi:read(ffi:null, "i32");"#);
    assert!(err.contains("ffi:read() got a null pointer"), "{err}");

    let err = ffi_err(
        "ffi_write_cstr",
        r#"const p = ffi:alloc(8); ffi:write(p, "cstr", "x");"#,
    );
    assert!(
        err.contains(
            "a \"cstr\" cannot be written: make one with ffi:cstring(s) and write it as \"ptr\""
        ),
        "{err}"
    );
}

#[test]
fn closed_library() {
    let err = ffi_err(
        "ffi_closed",
        r#"
        const sqrt = libm.bind("sqrt", ["f64"], "f64");
        libm.close();
        libm.close();
        io:println("closed twice");
        sqrt(4.0f64);
        "#,
    );

    assert!(
        err.contains(&format!("ffi: library '{LIBM}' is closed (calling 'sqrt')")),
        "{err}"
    );

    let err = ffi_err(
        "ffi_closed_bind",
        r#"libm.close(); libm.bind("sqrt", ["f64"], "f64");"#,
    );
    assert!(
        err.contains("ffi:Library.bind() called on a closed library"),
        "{err}"
    );
}

#[test]
fn open_failure() {
    let err = run_err(
        "ffi_open_missing",
        &program(&["ffi"], r#"ffi:open("/no/such/libaxol.so");"#),
    );

    assert!(
        err.contains("ffi:open() failed to open '/no/such/libaxol.so':"),
        "{err}"
    );
}
