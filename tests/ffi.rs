#![cfg(any(target_os = "linux", target_os = "macos", windows))]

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

#[cfg(windows)]
const LIBM: &str = "ucrtbase.dll";
#[cfg(windows)]
const LIBC: &str = "ucrtbase.dll";

/// The types of the tests of structs, at the top of the file. `Vector` does not
/// say its `__type`.
const TYPES: &str = r#"
type Vector { var x: f32; var y: f32; }
type Camera {
    var __type = Camera;
    var offset: Vector;
    var target: Vector;
    var rotation: f32;
    var zoom: f32 = 1.0;
    func name(self) { return "camera"; }
}
type Quotient { var __type = Quotient; var quot: int; var rem: int; }
type T { var __type = T; var x; var y; const c = 1; func f(self) {} }
type Shader { var __type = Shader; var id: uint; var params: vec; var at: vec; }

const vector = ffi:struct(Vector, [["x", "f32"], ["y", "f32"]]);
const camera = ffi:struct(Camera, [
    ["offset", vector], ["target", vector], ["rotation", "f32"], ["zoom", "f32"]
]);
const quotient = ffi:struct(Quotient, [["quot", "i32"], ["rem", "i32"]]);
const shader = ffi:struct(Shader, [["id", "u8"], ["params", "f32", 3], ["at", vector, 2]]);

func new_camera() {
    return Camera:{
        offset = Vector:{x = 1.0, y = 2.0},
        target = Vector:{x = 3.0, y = 4.0},
        rotation = 5.0,
    };
}

func new_shader() {
    return Shader:{
        id = 7b,
        params = [1.0, 2.0, 3.0],
        at = [Vector:{x = 4.0, y = 5.0}, Vector:{x = 6.0, y = 7.0}],
    };
}
"#;

/// `body` as `main`, with `TYPES` and with `memcpy(ptr, ptr, n)` in `copy`.
fn struct_source(body: &str) -> String {
    let source = ffi_source(&format!(
        "const copy = libc.bind(\"memcpy\", [\"ptr\", \"ptr\", \"usize\"], \"ptr\");\n{body}"
    ));

    source.replacen("func main()", &format!("{TYPES}\nfunc main()"), 1)
}

fn struct_ok(name: &str, body: &str) -> String {
    run_ok(name, &struct_source(body))
}

fn struct_err(name: &str, body: &str) -> String {
    run_err(name, &struct_source(body))
}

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

/// The result is inside the copy of an argument, which has to live until the
/// result is copied too. Many times, since freed memory may still look right.
#[test]
fn a_string_result_inside_an_argument() {
    let out = ffi_ok(
        "ffi_string_inside",
        r#"
        const strstr = libc.bind("strstr", ["cstr", "cstr"], "cstr");
        const strchr = libc.bind("strchr", ["cstr", "i32"], "cstr");
        const text = "one two three four five";
        var right = 0;

        for (var i = 0; i < 1000; i++) {
            if strstr(text, "three") == "three four five" { right++; }
            if strstr(text, "six") == nil { right++; }
            if strchr(text, 116) == "two three four five" { right++; }
            if strchr(text, 122) == nil { right++; }
        }

        io:println(right, strstr(text, "three"), strchr(text, 116));
        "#,
    );

    assert_eq!(out, "4000 three four five two three four five\n");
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

    let c_long = if cfg!(windows) { 4 } else { 8 };

    assert_eq!(
        out,
        format!("-3 100000 2.5 65535 true\n253 true\n4 8 8 {c_long}\n")
    );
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
    } else if cfg!(windows) {
        "sqlite3.dll"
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

    let too_many = vec!["\"i32\""; 33].join(", ");
    let err = ffi_err(
        "ffi_too_many",
        &format!(r#"libm.bind("sqrt", [{too_many}], "void");"#),
    );
    assert!(
        err.contains("ffi:Library.bind() 'sqrt': supports at most 32 parameters, got 33"),
        "{err}"
    );

    let err = ffi_err("ffi_void", r#"libm.bind("sqrt", ["void"], "f64");"#);
    assert!(
        err.contains("\"void\" is only valid as the result type"),
        "{err}"
    );

    let err = ffi_err("ffi_not_a_type", r#"libm.bind("sqrt", [1], "f64");"#);
    assert!(
        err.contains("'sqrt': expected a type (a string or a ffi:Struct), got int"),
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

#[test]
fn struct_layouts() {
    let out = struct_ok(
        "ffi_struct_layout",
        r#"
        io:println(vector is ffi:Struct, vector.size(), vector.offset("y"));
        io:println(camera.size(), camera.offset("target"), camera.offset("zoom"));
        io:println(ffi:sizeof(shader), shader.offset("params"), shader.offset("at"));

        // The size is a multiple of the largest field, also inside another.
        type Small { var a: byte; var b: f64; var c: byte; }
        type Large { var small: Small; var last: byte; }
        const small = ffi:struct(Small, [["a", "u8"], ["b", "f64"], ["c", "u8"]]);
        const large = ffi:struct(Large, [["small", small], ["last", "u8"]]);
        io:println(small.size(), small.offset("c"), large.size(), large.offset("last"));
        "#,
    );

    assert_eq!(out, "true 8 4\n24 8 20\n32 4 16\n24 16 32 24\n");
}

#[test]
fn structs_in_memory() {
    let out = struct_ok(
        "ffi_struct_memory",
        r#"
        const p = ffi:alloc(64);
        ffi:write_bytes(p, [255b, 255b, 255b, 255b]);

        ffi:write(p, shader, new_shader());
        // The padding after `id` is zero.
        io:println(ffi:read_bytes(p, 4), ffi:read(p, "f32", 12), ffi:read(p, "f32", 28));

        const s = ffi:read(p, shader);
        io:println(s is Shader, s.id, s.params, s.at[1].x, s.at.len());

        ffi:write(p, camera, new_camera(), 32);
        const c = ffi:read(p, camera, 32);
        io:println(c is Camera, c.offset.y, c.target.x, c.rotation, c.zoom, c.name());

        // Fields that the layout does not have get the default of the type.
        type More { var x: f32; var y: f32; var label = "none"; }
        const more = ffi:struct(More, [["y", "f32"], ["x", "f32"]]);
        ffi:write(p, more, More:{x = 1.5, y = 2.5, label = "mine"});
        const m = ffi:read(p, more);
        io:println(ffi:read(p, "f32"), m.x, m.y, m.label);
        ffi:free(p);
        "#,
    );

    assert_eq!(
        out,
        "[7, 0, 0, 0] 3 7\ntrue 7 [1, 2, 3] 6 2\ntrue 2 3 5 1 camera\n2.5 1.5 2.5 none\n"
    );
}

#[test]
fn structs_by_value() {
    let out = struct_ok(
        "ffi_struct_value",
        r#"
        const div = libc.bind("div", ["i32", "i32"], quotient);
        const q = div(-17, 5);
        io:println(q is Quotient, q.quot, q.rem);

        // Two results are two objects.
        const other = div(9, 4);
        io:println(q.quot, other.quot, other.rem);
        "#,
    );

    assert_eq!(out, "true -3 -2\n-3 2 1\n");
}

/// `struct in_addr` is the only struct that libc takes by value.
#[test]
#[cfg(unix)]
fn a_struct_as_an_argument() {
    let out = struct_ok(
        "ffi_struct_argument",
        r#"
        type Address { var bytes: vec; }
        type Long { var quot: int; var rem: int; }
        const address = ffi:struct(Address, [["bytes", "u8", 4]]);
        const long = ffi:struct(Long, [["quot", "c_long"], ["rem", "c_long"]]);

        const inet_ntoa = libc.bind("inet_ntoa", [address], "cstr");
        io:println(inet_ntoa(Address:{bytes = [127b, 0b, 2b, 1b]}));

        const q = libc.bind("ldiv", ["c_long", "c_long"], long)(-100000000007, 10);
        io:println(q.quot, q.rem);
        "#,
    );

    assert_eq!(out, "127.0.2.1\n-10000000000 -7\n");
}

#[test]
fn structs_by_ref() {
    let out = struct_ok(
        "ffi_by_ref",
        r#"
        const fill = libc.bind("memcpy", [camera.by_ref(), "ptr", "usize"], "ptr");
        const p = ffi:alloc(64);

        ffi:write(p, camera, Camera:{
            offset = Vector:{x = 10.0, y = 20.0},
            target = Vector:{x = 30.0, y = 40.0},
            rotation = 50.0,
            zoom = 60.0,
        });

        const c = new_camera();
        const target = c.target;

        // The objects inside are the same ones after the call.
        fill(c, p, 24u);
        io:println(c.offset.x, c.target.y, c.rotation, c.zoom, target.x, target.y);
        target.x = 99.0;
        io:println(c.target.x);

        // What C reads is what the object has.
        const dump = libc.bind("memcpy", ["ptr", camera.by_ref(), "usize"], "ptr");
        dump(p, c, 24u);
        io:println(ffi:read(p, camera).target.x, c.target.x);

        // The vecs inside are the same too, and so are the objects in them.
        const s = new_shader();
        const params = s.params;
        const last = s.at[1];
        const zero = libc.bind("memset", [shader.by_ref(), "i32", "usize"], "ptr");
        zero(s, 0, 24u);
        io:println(s.id, params, s.at[0].x, last.x, last.y);

        // Two at once, and one of them twice.
        const both = libc.bind("memcpy", [vector.by_ref(), vector.by_ref(), "usize"], "ptr");
        const a = Vector:{x = 1.0, y = 2.0};
        const b = Vector:{x = 3.0, y = 4.0};
        both(a, b, 8u);
        both(b, b, 0u);
        io:println(a.x, a.y, b.x, b.y);
        ffi:free(p);
        "#,
    );

    assert_eq!(
        out,
        "10 40 50 60 30 40\n99\n99 99\n0 [0, 0, 0] 0 6 7\n3 4 3 4\n"
    );
}

#[test]
fn nil_by_ref_is_null() {
    let out = struct_ok(
        "ffi_by_ref_nil",
        r#"
        // Nothing is copied, and `memcpy` gives back its first argument.
        const f = libc.bind("memcpy", [vector.by_ref(), "ptr", "usize"], "ptr");
        io:println(f(nil, ffi:null, 0u) == ffi:null);
        "#,
    );

    assert_eq!(out, "true\n");
}

#[test]
fn by_ref_does_not_change_what_is_frozen() {
    let cases = [
        ("c.freeze();", "argument 1: the object is frozen"),
        (
            "c.target.freeze();",
            "argument 1: field 'target': the object is frozen, and C may change it",
        ),
    ];

    for (index, (freeze, expected)) in cases.iter().enumerate() {
        let err = struct_err(
            &format!("ffi_frozen_{index}"),
            &format!(
                r#"const c = new_camera(); {freeze}
                libc.bind("memset", [camera.by_ref(), "i32", "usize"], "ptr")(c, 0, 24u);"#
            ),
        );

        assert!(err.contains(&format!("memset() {expected}")), "{err}");
    }

    let err = struct_err(
        "ffi_frozen_vec",
        r#"const s = new_shader(); s.params.freeze();
        libc.bind("memset", [shader.by_ref(), "i32", "usize"], "ptr")(s, 0, 32u);"#,
    );
    assert!(err.contains("field 'params': the vec is frozen"), "{err}");

    // C cannot change what it gets by value.
    let out = struct_ok(
        "ffi_frozen_value",
        r#"
        const c = new_camera();
        c.freeze();
        const p = ffi:alloc(24);
        ffi:write(p, camera, c);
        io:println(ffi:read(p, "f32", 16));
        "#,
    );
    assert_eq!(out, "5\n");
}

/// The message of `ffi:struct` for each list of fields.
#[test]
fn struct_errors() {
    let cases = [
        (
            "1, [[\"x\", \"i32\"]]",
            "expected a type declared with 'type' as argument 1, got int",
        ),
        (
            "int, [[\"x\", \"i32\"]]",
            "expected a type declared with 'type' as argument 1, got type",
        ),
        ("T, 1", "expected a vec as argument 2, got int"),
        ("T, []", "a struct needs at least one field"),
        (
            "T, [[\"x\", \"i32\"], \"y\"]",
            "field 1 must be [name, type] or [name, type, n]",
        ),
        (
            "T, [[\"x\"]]",
            "field 0 must be [name, type] or [name, type, n]",
        ),
        (
            "T, [[1, \"i32\"]]",
            "field 0 must be [name, type] or [name, type, n]",
        ),
        (
            "T, [[\"x\", \"i32\"], [\"x\", \"i32\"]]",
            "field 'x' is repeated",
        ),
        (
            "T, [[\"z\", \"i32\"]]",
            "the type does not declare a field 'z'",
        ),
        (
            "T, [[\"f\", \"i32\"]]",
            "the type does not declare a field 'f'",
        ),
        (
            "T, [[\"__type\", \"i32\"]]",
            "the type does not declare a field '__type'",
        ),
        (
            "T, [[\"c\", \"i32\"]]",
            "field 'c' is const in the type: declare it with 'var'",
        ),
        (
            "T, [[\"x\", \"int\"]]",
            "field 'x': unknown type \"int\" (valid: void,",
        ),
        (
            "T, [[\"x\", 5]]",
            "field 'x': expected a type (a string or a ffi:Struct), got int",
        ),
        (
            "T, [[\"x\", \"void\"]]",
            "field 'x': a struct cannot have a \"void\"",
        ),
        (
            "T, [[\"x\", \"cstr\"]]",
            "field 'x': a struct cannot have a \"cstr\": use \"ptr\"",
        ),
        (
            "T, [[\"x\", vector.by_ref()]]",
            "field 'x': a by_ref() type is only for the parameters of bind",
        ),
        (
            "T, [[\"x\", \"i32\", 0]]",
            "field 'x': an array needs at least 1 item, got 0",
        ),
        (
            "T, [[\"x\", \"i32\", 2u]]",
            "field 'x': the size of an array must be an int, got uint",
        ),
        (
            "T, [[\"x\", \"i32\", 9000000000000000000]]",
            "field 'x': the struct has more than 1073741824 bytes",
        ),
    ];

    for (index, (args, expected)) in cases.iter().enumerate() {
        let err = struct_err(
            &format!("ffi_struct_error_{index}"),
            &format!("ffi:struct({args});"),
        );

        assert!(
            err.contains(&format!("ffi:struct() {expected}")),
            "{args}: {err}"
        );
    }
}

#[test]
fn struct_value_errors() {
    let cases = [
        (
            "ffi:write(p, vector, Vector:{x = 1, y = 2.0});",
            "ffi:write() field 'x': expected f32 for \"f32\", got int",
        ),
        (
            "ffi:write(p, vector, Vector:{x = 1.0});",
            "ffi:write() field 'y': expected f32 for \"f32\", got nil",
        ),
        (
            "ffi:write(p, vector, 5);",
            "ffi:write() expected an object of the type of the struct, got int",
        ),
        (
            "ffi:write(p, vector, new_camera());",
            "ffi:write() expected an object of the type of the struct, got one of another type",
        ),
        (
            "ffi:write(p, quotient, Vector:{x = 1.0, y = 1.0});",
            "ffi:write() expected an object of the type of the struct, got one of another type",
        ),
        (
            "const c = new_camera(); c.target.y = \"a\"; ffi:write(p, camera, c);",
            "ffi:write() field 'target.y': expected f32 for \"f32\", got string",
        ),
        (
            "const c = new_camera(); c.target = nil; ffi:write(p, camera, c);",
            "ffi:write() field 'target': expected an object of the type of the struct, got nil",
        ),
        (
            "const s = new_shader(); s.params = [1.0]; ffi:write(p, shader, s);",
            "ffi:write() field 'params': expected a vec of 3 items, got 1",
        ),
        (
            "const s = new_shader(); s.params = 1.0; ffi:write(p, shader, s);",
            "ffi:write() field 'params': expected a vec of 3 items, got f32",
        ),
        (
            "const s = new_shader(); s.at[1].x = 2; ffi:write(p, shader, s);",
            "ffi:write() field 'at[1].x': expected f32 for \"f32\", got int",
        ),
        (
            "ffi:write(p, quotient, Quotient:{quot = 3000000000, rem = 1});",
            "ffi:write() field 'quot': 3000000000 is out of range for \"i32\"",
        ),
        (
            "libc.bind(\"memset\", [vector.by_ref(), \"i32\", \"usize\"], \"ptr\")(Vector:{x = 1, y = 2.0}, 0, 0u);",
            "memset() argument 1: field 'x': expected f32 for \"f32\", got int",
        ),
        (
            "libc.bind(\"abs\", [vector], \"i32\")(5);",
            "abs() argument 1: expected an object of the type of the struct, got int",
        ),
        (
            "libc.bind(\"abs\", [\"i32\"], vector.by_ref());",
            "ffi:Library.bind() a by_ref() type is only for the parameters of bind",
        ),
        (
            "ffi:sizeof(vector.by_ref());",
            "ffi:sizeof() a by_ref() type is only for the parameters of bind",
        ),
        (
            "vector.offset(\"z\");",
            "ffi:Struct.offset() the struct has no field 'z'",
        ),
    ];

    for (index, (body, expected)) in cases.iter().enumerate() {
        let err = struct_err(
            &format!("ffi_value_error_{index}"),
            &format!("const p = ffi:alloc(64);\n{body}"),
        );

        assert!(err.contains(expected), "{body}: {err}");
    }

    // An error writes nothing.
    let out = struct_ok(
        "ffi_write_nothing",
        r#"
        const p = ffi:alloc(8);
        try ffi:write(p, vector, Vector:{x = 1.0, y = 2});
        io:println(ffi:read(p, "f32"));
        "#,
    );
    assert_eq!(out, "0\n");
}

/// The types of the layouts are only reachable from them, and most results are
/// garbage at once.
#[test]
fn structs_and_the_collector() {
    let out = struct_ok(
        "ffi_struct_collector",
        r#"
        func local_struct() {
            type Local { var quot: int; var rem: int; }
            return ffi:struct(Local, [["quot", "i32"], ["rem", "i32"]]);
        }

        const div = libc.bind("div", ["i32", "i32"], local_struct());
        const fill = libc.bind("memset", [shader.by_ref(), "i32", "usize"], "ptr");
        const s = new_shader();
        const block = ffi:alloc(100000);
        const kept = [];
        var sum = 0;

        for (var i = 0; i < 10000; i++) {
            const q = div(i, 7);
            sum = sum + q.quot * 7 + q.rem - i;
            fill(s, 0, 32u);

            // Garbage enough for the collector to run many times.
            if i % 100 == 0 { ffi:read_bytes(block, 100000); }
            if i % 500 == 0 { kept.push(q); }
        }

        var right = 0;

        for (var i = 0; i < kept.len(); i++) {
            if kept[i].quot * 7 + kept[i].rem == i * 500 { right = right + 1; }
        }

        io:println(sum, right, s.params, s.at[1].y);
        "#,
    );

    assert_eq!(out, "0 20 [0, 0, 0] 0\n");
}
