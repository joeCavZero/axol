//! The `strings` module.
//!
//! Indexes and lengths count characters (Unicode scalar values), never
//! bytes, except `byte_len`: `strings:len("ação")` is 4 and
//! `strings:byte_len("ação")` is 6. An index out of range is an error.
//!
//! Absent results are `nil`: `find` without a match, `parse_int` of text
//! that is not a number, `from_bytes` of bytes that are not UTF-8.

use fire::prelude::*;

use crate::standard::format::format_cells;
use crate::standard::utils::*;

pub fn setup(fire: &mut FireEnv) -> Result<FireUnit, FireError> {
    let mut module = FireUnit::library();

    let functions: [(&str, AxolNativeFunction); 30] = [
        ("len", len),
        ("byte_len", byte_len),
        ("is_empty", is_empty),
        ("upper", upper),
        ("lower", lower),
        ("trim", trim),
        ("trim_start", trim_start),
        ("trim_end", trim_end),
        ("reverse", reverse),
        ("starts_with", starts_with),
        ("ends_with", ends_with),
        ("contains", contains),
        ("find", find),
        ("rfind", rfind),
        ("replace", replace),
        ("split", split),
        ("lines", lines),
        ("words", words),
        ("join", join),
        ("repeat", repeat),
        ("slice", slice),
        ("pad_start", pad_start),
        ("pad_end", pad_end),
        ("chars", chars),
        ("bytes", bytes),
        ("from_bytes", from_bytes),
        ("parse_int", parse_int),
        ("parse_uint", parse_uint),
        ("parse_float", parse_float),
        ("from", from),
    ];

    match register_functions(fire, &mut module, &functions) {
        Ok(()) => Ok(module),
        Err(e) => Err(e),
    }
}

/// Checks the arity and reads `count` string arguments.
fn strings_args(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    count: usize,
) -> Result<Vec<String>, FireError> {
    match expect_args(ctx, name, count) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let mut values = Vec::with_capacity(count);

    for index in 0..count {
        match arg_string(ctx, name, index) {
            Ok(value) => values.push(value),
            Err(e) => return Err(e),
        }
    }

    Ok(values)
}

/// A function of one string returning a string.
fn map_string(
    ctx: &mut FireNativeFunctionCallContext,
    name: &str,
    f: impl Fn(&str) -> String,
) -> Result<FireBindedCell, FireError> {
    match strings_args(ctx, name, 1) {
        Ok(values) => {
            let result = f(&values[0]);

            Ok(string_cell(ctx, result))
        }

        Err(e) => Err(e),
    }
}

/// A function of two strings returning a bool.
fn test_strings(
    ctx: &mut FireNativeFunctionCallContext,
    name: &str,
    f: impl Fn(&str, &str) -> bool,
) -> Result<FireBindedCell, FireError> {
    match strings_args(ctx, name, 2) {
        Ok(values) => Ok(bool_cell(f(&values[0], &values[1]))),
        Err(e) => Err(e),
    }
}

/// The character index of the byte index `byte_index` in `s`.
fn char_index(s: &str, byte_index: usize) -> usize {
    s[..byte_index].chars().count()
}

// ======================
// Size
// ======================

fn len(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match strings_args(ctx, "strings:len", 1) {
        Ok(values) => Ok(int_cell(usize_to_int(values[0].chars().count()))),
        Err(e) => Err(e),
    }
}

fn byte_len(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match strings_args(ctx, "strings:byte_len", 1) {
        Ok(values) => Ok(int_cell(usize_to_int(values[0].len()))),
        Err(e) => Err(e),
    }
}

fn is_empty(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match strings_args(ctx, "strings:is_empty", 1) {
        Ok(values) => Ok(bool_cell(values[0].is_empty())),
        Err(e) => Err(e),
    }
}

// ======================
// Transformations
// ======================

fn upper(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    map_string(ctx, "strings:upper", str::to_uppercase)
}

fn lower(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    map_string(ctx, "strings:lower", str::to_lowercase)
}

fn trim(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    map_string(ctx, "strings:trim", |s| s.trim().to_string())
}

fn trim_start(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    map_string(ctx, "strings:trim_start", |s| s.trim_start().to_string())
}

fn trim_end(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    map_string(ctx, "strings:trim_end", |s| s.trim_end().to_string())
}

/// Reverses the characters (not grapheme clusters: a letter followed by a
/// combining accent comes out with the accent first).
fn reverse(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    map_string(ctx, "strings:reverse", |s| s.chars().rev().collect())
}

// ======================
// Search
// ======================

fn starts_with(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    test_strings(ctx, "strings:starts_with", |s, p| s.starts_with(p))
}

fn ends_with(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    test_strings(ctx, "strings:ends_with", |s, p| s.ends_with(p))
}

fn contains(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    test_strings(ctx, "strings:contains", |s, sub| s.contains(sub))
}

/// `strings:find(s, sub)`: the character index of the first `sub`, or `nil`.
fn find(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match strings_args(ctx, "strings:find", 2) {
        Ok(values) => match values[0].find(values[1].as_str()) {
            Some(index) => Ok(int_cell(usize_to_int(char_index(&values[0], index)))),
            None => nil(),
        },

        Err(e) => Err(e),
    }
}

/// `strings:rfind(s, sub)`: the character index of the last `sub`, or `nil`.
fn rfind(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match strings_args(ctx, "strings:rfind", 2) {
        Ok(values) => match values[0].rfind(values[1].as_str()) {
            Some(index) => Ok(int_cell(usize_to_int(char_index(&values[0], index)))),
            None => nil(),
        },

        Err(e) => Err(e),
    }
}

/// `strings:replace(s, from, to)`: replaces every `from`.
fn replace(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let values = match strings_args(ctx, "strings:replace", 3) {
        Ok(values) => values,
        Err(e) => return Err(e),
    };

    if values[1].is_empty() {
        return Err(fail("strings:replace() cannot replace an empty string"));
    }

    let result = values[0].replace(values[1].as_str(), &values[2]);

    Ok(string_cell(ctx, result))
}

// ======================
// Splitting and joining
// ======================

/// `strings:split(s, sep)`: the parts between each `sep`, empty ones
/// included (`split("a,,b", ",")` is `["a", "", "b"]`).
fn split(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let values = match strings_args(ctx, "strings:split", 2) {
        Ok(values) => values,
        Err(e) => return Err(e),
    };

    if values[1].is_empty() {
        return Err(fail(
            "strings:split() cannot split on an empty separator: use strings:chars(s)",
        ));
    }

    let parts = values[0]
        .split(values[1].as_str())
        .map(str::to_string)
        .collect();

    Ok(string_vec_cell(ctx, parts))
}

/// `strings:lines(s)`: split on `\n` and `\r\n`; a final line ending adds
/// no empty line.
fn lines(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match strings_args(ctx, "strings:lines", 1) {
        Ok(values) => {
            let parts = values[0].lines().map(str::to_string).collect();

            Ok(string_vec_cell(ctx, parts))
        }

        Err(e) => Err(e),
    }
}

/// `strings:words(s)`: split on Unicode whitespace, without empty parts.
fn words(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match strings_args(ctx, "strings:words", 1) {
        Ok(values) => {
            let parts = values[0].split_whitespace().map(str::to_string).collect();

            Ok(string_vec_cell(ctx, parts))
        }

        Err(e) => Err(e),
    }
}

/// `strings:join(v, sep)`: every item must be a string.
fn join(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "strings:join";

    match expect_args(ctx, name, 2) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let items = match arg_vec(ctx, name, 0) {
        Ok(items) => items,
        Err(e) => return Err(e),
    };

    let sep = match arg_string(ctx, name, 1) {
        Ok(sep) => sep,
        Err(e) => return Err(e),
    };

    let mut parts = Vec::with_capacity(items.len());

    for (index, item) in items.iter().enumerate() {
        match string_of(ctx, item.value()) {
            Some(part) => parts.push(part),

            None => {
                return Err(fail(format!(
                    "{name}() expected only strings, but item {index} is {}: convert it with strings:from(x)",
                    kind_name(ctx, item.value())
                )));
            }
        }
    }

    let result = parts.join(&sep);

    Ok(string_cell(ctx, result))
}

// ======================
// Building and slicing
// ======================

/// `strings:repeat(s, n)`.
fn repeat(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "strings:repeat";

    match expect_args(ctx, name, 2) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let s = match arg_string(ctx, name, 0) {
        Ok(s) => s,
        Err(e) => return Err(e),
    };

    let n = match arg_non_negative_int(ctx, name, 1) {
        Ok(n) => n,
        Err(e) => return Err(e),
    };

    if s.len().checked_mul(n).is_none() {
        return Err(fail(format!("{name}() result is too large")));
    }

    let result = s.repeat(n);

    Ok(string_cell(ctx, result))
}

/// `strings:slice(s, start, end)`: the characters from `start` up to, not
/// including, `end`.
fn slice(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "strings:slice";

    match expect_args(ctx, name, 3) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let s = match arg_string(ctx, name, 0) {
        Ok(s) => s,
        Err(e) => return Err(e),
    };

    let start = match arg_non_negative_int(ctx, name, 1) {
        Ok(start) => start,
        Err(e) => return Err(e),
    };

    let end = match arg_non_negative_int(ctx, name, 2) {
        Ok(end) => end,
        Err(e) => return Err(e),
    };

    let count = s.chars().count();

    if end > count {
        return Err(fail(format!(
            "{name}() index {end} is out of range for a string of {count} characters"
        )));
    }

    if start > end {
        return Err(fail(format!("{name}() start {start} is after end {end}")));
    }

    let result = s.chars().skip(start).take(end - start).collect();

    Ok(string_cell(ctx, result))
}

fn pad(
    ctx: &mut FireNativeFunctionCallContext,
    name: &str,
    at_start: bool,
) -> Result<FireBindedCell, FireError> {
    match expect_args(ctx, name, 3) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let s = match arg_string(ctx, name, 0) {
        Ok(s) => s,
        Err(e) => return Err(e),
    };

    let width = match arg_non_negative_int(ctx, name, 1) {
        Ok(width) => width,
        Err(e) => return Err(e),
    };

    let fill = match arg_string(ctx, name, 2) {
        Ok(fill) => fill,
        Err(e) => return Err(e),
    };

    let mut fill_chars = fill.chars();

    let fill = match (fill_chars.next(), fill_chars.next()) {
        (Some(fill), None) => fill,

        _ => {
            return Err(fail(format!(
                "{name}() expected a fill of exactly 1 character, got {fill:?}"
            )));
        }
    };

    let count = s.chars().count();

    if count >= width {
        return Ok(string_cell(ctx, s));
    }

    let padding: String = std::iter::repeat_n(fill, width - count).collect();

    let result = if at_start { padding + &s } else { s + &padding };

    Ok(string_cell(ctx, result))
}

/// `strings:pad_start(s, width, fill)`: `fill` before `s` until it has
/// `width` characters.
fn pad_start(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    pad(ctx, "strings:pad_start", true)
}

/// `strings:pad_end(s, width, fill)`: `fill` after `s` until it has `width`
/// characters.
fn pad_end(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    pad(ctx, "strings:pad_end", false)
}

// ======================
// Characters and bytes
// ======================

fn chars(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match strings_args(ctx, "strings:chars", 1) {
        Ok(values) => {
            let parts = values[0].chars().map(String::from).collect();

            Ok(string_vec_cell(ctx, parts))
        }

        Err(e) => Err(e),
    }
}

/// `strings:bytes(s)`: the UTF-8 bytes of `s`.
fn bytes(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match strings_args(ctx, "strings:bytes", 1) {
        Ok(values) => Ok(bytes_cell(ctx, values[0].as_bytes())),
        Err(e) => Err(e),
    }
}

/// `strings:from_bytes(v)`: the string, or `nil` if `v` is not valid UTF-8.
fn from_bytes(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "strings:from_bytes";

    match expect_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let bytes = match arg_bytes(ctx, name, 0) {
        Ok(bytes) => bytes,
        Err(e) => return Err(e),
    };

    match String::from_utf8(bytes) {
        Ok(s) => Ok(string_cell(ctx, s)),
        Err(_) => nil(),
    }
}

// ======================
// Parsing and conversion
// ======================

/// `strings:parse_int(s)`: the `int`, or `nil`. No implicit trim: `" 1"`
/// is `nil`.
fn parse_int(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match strings_args(ctx, "strings:parse_int", 1) {
        Ok(values) => match values[0].parse::<isize>() {
            Ok(value) => Ok(int_cell(value)),
            Err(_) => nil(),
        },

        Err(e) => Err(e),
    }
}

/// `strings:parse_uint(s)`: the `uint`, or `nil`.
fn parse_uint(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match strings_args(ctx, "strings:parse_uint", 1) {
        Ok(values) => match values[0].parse::<usize>() {
            Ok(value) => Ok(uint_cell(value)),
            Err(_) => nil(),
        },

        Err(e) => Err(e),
    }
}

/// `strings:parse_float(s)`: the `f64`, or `nil`. Accepts what Rust's `f64`
/// parser accepts (`"1.5"`, `"-2e3"`, `"inf"`, `"NaN"`).
fn parse_float(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match strings_args(ctx, "strings:parse_float", 1) {
        Ok(values) => match values[0].parse::<f64>() {
            Ok(value) => Ok(f64_cell(value)),
            Err(_) => nil(),
        },

        Err(e) => Err(e),
    }
}

/// `strings:from(value)`: the text `io:print(value)` writes.
fn from(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match expect_args(ctx, "strings:from", 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let cell = match ctx.get_arg_cell(0) {
        Some(cell) => cell.value().clone(),
        None => FireCell::Nil,
    };

    match format_cells(ctx, &[cell]) {
        Ok(text) => Ok(string_cell(ctx, text)),
        Err(e) => Err(e),
    }
}
