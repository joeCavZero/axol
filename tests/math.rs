mod common;

use common::*;

fn math_ok(name: &str, body: &str) -> String {
    run_ok(name, &program(&["io", "math"], body))
}

fn math_err(name: &str, body: &str) -> String {
    run_err(name, &program(&["io", "math"], body))
}

#[test]
fn constants() {
    let out = math_ok(
        "math_constants",
        r#"
        io:println(math:pi, math:tau, math:e);
        io:println(math:inf, math:is_nan(math:nan));
        io:println(math:int_min, math:int_max, math:uint_max);
        io:println(math:pi is f64, math:int_max is int, math:uint_max is uint);
        "#,
    );

    assert_eq!(
        out,
        "3.141592653589793 6.283185307179586 2.718281828459045\n\
         inf true\n\
         -9223372036854775808 9223372036854775807 18446744073709551615\n\
         true true true\n"
    );
}

#[test]
fn float_functions_keep_the_type() {
    let out = math_ok(
        "math_float_types",
        r#"
        io:println(math:sqrt(4.0f64), math:sqrt(4.0f64) is f64);
        io:println(math:sqrt(4.0), math:sqrt(4.0) is f32);
        io:println(math:sqrt(2.0f64), math:sqrt(2.0));
        io:println(math:floor(-1.5f64), math:ceil(-1.5f64), math:trunc(-1.5f64), math:fract(1.25f64));
        io:println(math:round(2.5f64), math:round(-2.5f64), math:round(2.4f64));
        io:println(math:atan2(1.0f64, 1.0f64) == math:pi / 4.0f64, math:log(8.0f64, 2.0f64), math:hypot(3.0, 4.0));
        io:println(math:is_finite(1.0), math:is_infinite(math:inf), math:to_degrees(math:pi));
        "#,
    );

    assert_eq!(
        out,
        "2 true\n\
         2 true\n\
         1.4142135623730951 1.4142135\n\
         -2 -1 -1 0.25\n\
         3 -3 2\n\
         true 3 5\n\
         true true 180\n"
    );
}

#[test]
fn float_function_rejects_int_with_hint() {
    let err = math_err("math_sqrt_int", "math:sqrt(4);");

    assert!(
        err.contains("math:sqrt() expected f32 or f64 as argument 1, got int: use 'x as f64'"),
        "{err}"
    );
}

#[test]
fn float_function_of_two_needs_same_type() {
    let err = math_err("math_atan2_mixed", "math:atan2(1.0, 1.0f64);");

    assert!(
        err.contains("math:atan2() expected arguments of the same type, got f32 and f64"),
        "{err}"
    );
}

#[test]
fn numeric_functions_by_type() {
    let out = math_ok(
        "math_numeric",
        r#"
        io:println(math:abs(-3), math:abs(3u), math:abs(-2.5), math:abs(-2.5f64));
        io:println(math:sign(-9), math:sign(0), math:sign(9), math:sign(0u), math:sign(5b), math:sign(-0.5f64));
        io:println(math:min(1, 2), math:max(1, 2), math:min(5u, 3u), math:max(1b, 7b), math:min(1.5, 0.5));
        io:println(math:clamp(-5, 0, 10), math:clamp(5, 0, 10), math:clamp(50, 0, 10), math:clamp(0.5f64, 1.0f64, 2.0f64));
        io:println(math:sign(-3) is int, math:min(5u, 3u) is uint, math:max(1b, 7b) is byte);
        "#,
    );

    assert_eq!(
        out,
        "3 3 2.5 2.5\n\
         -1 0 1 0 1 -1\n\
         1 2 3 7 0.5\n\
         0 5 10 1\n\
         true true true\n"
    );
}

#[test]
fn abs_of_int_min_overflows() {
    let err = math_err("math_abs_overflow", "math:abs(math:int_min);");

    assert!(err.contains("math:abs() overflow"), "{err}");
}

#[test]
fn mixed_types_are_an_error() {
    let err = math_err("math_min_mixed", "math:min(1, 2.0);");

    assert!(
        err.contains("math:min() expected arguments of the same type, got int and f32"),
        "{err}"
    );
}

#[test]
fn clamp_with_lo_above_hi_is_an_error() {
    let err = math_err("math_clamp_bounds", "math:clamp(1, 10, 0);");

    assert!(err.contains("math:clamp() expected lo <= hi"), "{err}");
}

#[test]
fn gcd_and_lcm() {
    let out = math_ok(
        "math_gcd_lcm",
        r#"
        io:println(math:gcd(12, 18), math:gcd(-12, 18), math:gcd(0, 0), math:gcd(7u, 21u));
        io:println(math:lcm(4, 6), math:lcm(-4, 6), math:lcm(0, 5), math:lcm(3u, 5u));
        "#,
    );

    assert_eq!(out, "6 6 0 7\n12 12 0 15\n");

    let err = math_err(
        "math_lcm_overflow",
        "math:lcm(math:int_max, math:int_max - 1);",
    );
    assert!(err.contains("math:lcm() overflow"), "{err}");
}

#[test]
fn arity_is_checked() {
    let err = math_err("math_arity", "math:sqrt(1.0, 2.0);");

    assert!(
        err.contains("math:sqrt() expected 1 argument, got 2"),
        "{err}"
    );
}

#[test]
fn powers_use_the_operator() {
    let out = math_ok(
        "math_powers",
        r#"
        io:println(2 ** 10, 2.0f64 ** 0.5f64, 3u ** 2u);
        "#,
    );

    assert_eq!(out, "1024 1.4142135623730951 9\n");
}
