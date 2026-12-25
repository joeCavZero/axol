//! The methods of strings.
//!
//! Strings never change: every method returns a new value. Indexes and
//! lengths count characters (Unicode scalar values), never bytes, except
//! `byte_len`: `"ação".len()` is 4 and `"ação".byte_len()` is 6. An index out
//! of range is an error.
//!
//! Absent results are `nil`: `find` without a match, `parse_int` of text
//! that is not a number.

use fire::prelude::*;

use super::*;

pub const METHODS: [AxolMethod; 37] = [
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
    ("repeat", repeat),
    ("slice", slice),
    ("pad_start", pad_start),
    ("pad_end", pad_end),
    ("chars", chars),
    ("bytes", bytes),
    ("code", code),
    ("is_alphabetic", is_alphabetic),
    ("is_numeric", is_numeric),
    ("is_alphanumeric", is_alphanumeric),
    ("is_whitespace", is_whitespace),
    ("is_upper", is_upper),
    ("is_lower", is_lower),
    ("is_digit", is_digit),
    ("parse_int", parse_int),
    ("parse_uint", parse_uint),
    ("parse_float", parse_float),
    ("freeze", freeze),
    ("is_frozen", is_frozen),
];

/// Checks the arity and reads the receiver.
fn text_with_args(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    args: usize,
) -> Result<String, FireError> {
    match expect_method_args(ctx, name, args) {
        Ok(()) => string_argument(ctx, name, 0),
        Err(e) => Err(e),
    }
}

/// The receiver followed by the `args` arguments, all of them strings.
fn texts(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    args: usize,
) -> Result<Vec<String>, FireError> {
    match expect_method_args(ctx, name, args) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let mut values = Vec::with_capacity(args + 1);

    for index in 0..=args {
        match string_argument(ctx, name, index) {
            Ok(value) => values.push(value),
            Err(e) => return Err(e),
        }
    }

    Ok(values)
}

/// A method without arguments returning a string.
fn map_string(
    ctx: &mut FireNativeFunctionCallContext,
    name: &str,
    f: impl Fn(&str) -> String,
) -> Result<FireBindedCell, FireError> {
    match texts(ctx, name, 0) {
        Ok(values) => {
            let result = f(&values[0]);

            Ok(string_cell(ctx, result))
        }

        Err(e) => Err(e),
    }
}

/// A method with one string argument returning a bool.
fn test_strings(
    ctx: &mut FireNativeFunctionCallContext,
    name: &str,
    f: impl Fn(&str, &str) -> bool,
) -> Result<FireBindedCell, FireError> {
    match texts(ctx, name, 1) {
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
    match texts(ctx, "len", 0) {
        Ok(values) => Ok(int_cell(usize_to_int(values[0].chars().count()))),
        Err(e) => Err(e),
    }
}

fn byte_len(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match texts(ctx, "byte_len", 0) {
        Ok(values) => Ok(int_cell(usize_to_int(values[0].len()))),
        Err(e) => Err(e),
    }
}

fn is_empty(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match texts(ctx, "is_empty", 0) {
        Ok(values) => Ok(bool_cell(values[0].is_empty())),
        Err(e) => Err(e),
    }
}

// ======================
// Kinds of characters
// ======================

/// A method without arguments: whether there is some character and `is` is true
/// for every one.
fn every_char(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    is: fn(char) -> bool,
) -> Result<FireBindedCell, FireError> {
    match text_with_args(ctx, name, 0) {
        Ok(s) => Ok(bool_cell(!s.is_empty() && s.chars().all(is))),
        Err(e) => Err(e),
    }
}

fn is_alphabetic(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    every_char(ctx, "is_alphabetic", char::is_alphabetic)
}

/// Numbers of any script, and fractions: `"½"` and `"٣"` too.
fn is_numeric(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    every_char(ctx, "is_numeric", char::is_numeric)
}

fn is_alphanumeric(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    every_char(ctx, "is_alphanumeric", char::is_alphanumeric)
}

fn is_whitespace(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    every_char(ctx, "is_whitespace", char::is_whitespace)
}

fn is_upper(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    every_char(ctx, "is_upper", char::is_uppercase)
}

fn is_lower(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    every_char(ctx, "is_lower", char::is_lowercase)
}

/// Only `0` to `9`: what `parse_int` can read.
fn is_digit(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    every_char(ctx, "is_digit", |c| c.is_ascii_digit())
}

/// `s.code(i)`: the code point of the character at `i`.
fn code(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let s = match text_with_args(ctx, "code", 1) {
        Ok(s) => s,
        Err(e) => return Err(e),
    };

    let index = match index_argument(ctx, "code", 1) {
        Ok(index) => index,
        Err(e) => return Err(e),
    };

    match s.chars().nth(index) {
        Some(character) => Ok(int_cell(usize_to_int(character as usize))),

        None => Err(fail(format!(
            "code() index {index} is out of range for a string of {} characters",
            s.chars().count()
        ))),
    }
}

// ======================
// Transformations
// ======================

fn upper(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    map_string(ctx, "upper", str::to_uppercase)
}

fn lower(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    map_string(ctx, "lower", str::to_lowercase)
}

fn trim(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    map_string(ctx, "trim", |s| s.trim().to_string())
}

fn trim_start(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    map_string(ctx, "trim_start", |s| s.trim_start().to_string())
}

fn trim_end(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    map_string(ctx, "trim_end", |s| s.trim_end().to_string())
}

/// Reverses the characters (not grapheme clusters: a letter followed by a
/// combining accent comes out with the accent first).
fn reverse(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    map_string(ctx, "reverse", |s| s.chars().rev().collect())
}

// ======================
// Search
// ======================

fn starts_with(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    test_strings(ctx, "starts_with", |s, p| s.starts_with(p))
}

fn ends_with(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    test_strings(ctx, "ends_with", |s, p| s.ends_with(p))
}

fn contains(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    test_strings(ctx, "contains", |s, sub| s.contains(sub))
}

/// `s.find(sub)`: the character index of the first `sub`, or `nil`.
fn find(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match texts(ctx, "find", 1) {
        Ok(values) => match values[0].find(values[1].as_str()) {
            Some(index) => Ok(int_cell(usize_to_int(char_index(&values[0], index)))),
            None => nil(),
        },

        Err(e) => Err(e),
    }
}

/// `s.rfind(sub)`: the character index of the last `sub`, or `nil`.
fn rfind(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match texts(ctx, "rfind", 1) {
        Ok(values) => match values[0].rfind(values[1].as_str()) {
            Some(index) => Ok(int_cell(usize_to_int(char_index(&values[0], index)))),
            None => nil(),
        },

        Err(e) => Err(e),
    }
}

/// `s.replace(from, to)`: replaces every `from`.
fn replace(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let values = match texts(ctx, "replace", 2) {
        Ok(values) => values,
        Err(e) => return Err(e),
    };

    if values[1].is_empty() {
        return Err(fail("replace() cannot replace an empty string"));
    }

    let result = values[0].replace(values[1].as_str(), &values[2]);

    Ok(string_cell(ctx, result))
}

// ======================
// Splitting
// ======================

/// `s.split(sep)`: the parts between each `sep`, empty ones
/// included (`"a,,b".split(",")` is `["a", "", "b"]`).
fn split(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let values = match texts(ctx, "split", 1) {
        Ok(values) => values,
        Err(e) => return Err(e),
    };

    if values[1].is_empty() {
        return Err(fail(
            "split() cannot split on an empty separator: use chars()",
        ));
    }

    let parts = values[0]
        .split(values[1].as_str())
        .map(str::to_string)
        .collect();

    Ok(string_vec_cell(ctx, parts))
}

/// `s.lines()`: split on `\n` and `\r\n`; a final line ending adds
/// no empty line.
fn lines(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match texts(ctx, "lines", 0) {
        Ok(values) => {
            let parts = values[0].lines().map(str::to_string).collect();

            Ok(string_vec_cell(ctx, parts))
        }

        Err(e) => Err(e),
    }
}

/// `s.words()`: split on Unicode whitespace, without empty parts.
fn words(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match texts(ctx, "words", 0) {
        Ok(values) => {
            let parts = values[0].split_whitespace().map(str::to_string).collect();

            Ok(string_vec_cell(ctx, parts))
        }

        Err(e) => Err(e),
    }
}

// ======================
// Building and slicing
// ======================

/// `s.repeat(n)`.
fn repeat(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let s = match text_with_args(ctx, "repeat", 1) {
        Ok(s) => s,
        Err(e) => return Err(e),
    };

    let n = match index_argument(ctx, "repeat", 1) {
        Ok(n) => n,
        Err(e) => return Err(e),
    };

    match repeated(&s, n) {
        Some(result) => Ok(string_cell(ctx, result)),
        None => Err(fail("repeat() result is too large")),
    }
}

/// `s` repeated `n` times, or `None` if there is no memory for it.
fn repeated(s: &str, n: usize) -> Option<String> {
    let size = match s.len().checked_mul(n) {
        Some(size) => size,
        None => return None,
    };

    // `str::repeat` panics or aborts when it can't allocate.
    match String::new().try_reserve_exact(size) {
        Ok(()) => Some(s.repeat(n)),
        Err(_) => None,
    }
}

/// `s.slice(start, end)`: the characters from `start` up to, not including,
/// `end`.
fn slice(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let s = match text_with_args(ctx, "slice", 2) {
        Ok(s) => s,
        Err(e) => return Err(e),
    };

    let count = s.chars().count();

    match slice_arguments(ctx, count, &format!("string of {count} characters")) {
        Ok((start, end)) => {
            let result = s.chars().skip(start).take(end - start).collect();

            Ok(string_cell(ctx, result))
        }

        Err(e) => Err(e),
    }
}

fn pad(
    ctx: &mut FireNativeFunctionCallContext,
    name: &str,
    at_start: bool,
) -> Result<FireBindedCell, FireError> {
    let s = match text_with_args(ctx, name, 2) {
        Ok(s) => s,
        Err(e) => return Err(e),
    };

    let width = match index_argument(ctx, name, 1) {
        Ok(width) => width,
        Err(e) => return Err(e),
    };

    let fill = match string_argument(ctx, name, 2) {
        Ok(fill) => fill,
        Err(e) => return Err(e),
    };

    if fill.chars().count() != 1 {
        return Err(fail(format!(
            "{name}() expected a fill of exactly 1 character, got {fill:?}"
        )));
    }

    let count = s.chars().count();

    if count >= width {
        return Ok(string_cell(ctx, s));
    }

    let padding = match repeated(&fill, width - count) {
        Some(padding) => padding,
        None => return Err(fail(format!("{name}() result is too large"))),
    };

    let result = if at_start { padding + &s } else { s + &padding };

    Ok(string_cell(ctx, result))
}

/// `s.pad_start(width, fill)`: `fill` before `s` until it has `width`
/// characters.
fn pad_start(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    pad(ctx, "pad_start", true)
}

/// `s.pad_end(width, fill)`: `fill` after `s` until it has `width`
/// characters.
fn pad_end(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    pad(ctx, "pad_end", false)
}

// ======================
// Characters and bytes
// ======================

fn chars(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match texts(ctx, "chars", 0) {
        Ok(values) => {
            let parts = values[0].chars().map(String::from).collect();

            Ok(string_vec_cell(ctx, parts))
        }

        Err(e) => Err(e),
    }
}

/// `s.bytes()`: the UTF-8 bytes of `s`.
fn bytes(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match texts(ctx, "bytes", 0) {
        Ok(values) => Ok(bytes_cell(ctx, values[0].as_bytes())),
        Err(e) => Err(e),
    }
}

// ======================
// Parsing
// ======================

/// `s.parse_int()`: the `int`, or `nil`. No implicit trim: `" 1"`
/// is `nil`.
fn parse_int(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match texts(ctx, "parse_int", 0) {
        Ok(values) => match values[0].parse::<isize>() {
            Ok(value) => Ok(int_cell(value)),
            Err(_) => nil(),
        },

        Err(e) => Err(e),
    }
}

/// `s.parse_uint()`: the `uint`, or `nil`.
fn parse_uint(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match texts(ctx, "parse_uint", 0) {
        Ok(values) => match values[0].parse::<usize>() {
            Ok(value) => Ok(uint_cell(value)),
            Err(_) => nil(),
        },

        Err(e) => Err(e),
    }
}

/// `s.parse_float()`: the `f64`, or `nil`. Accepts what Rust's `f64`
/// parser accepts (`"1.5"`, `"-2e3"`, `"inf"`, `"NaN"`).
fn parse_float(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match texts(ctx, "parse_float", 0) {
        Ok(values) => match values[0].parse::<f64>() {
            Ok(value) => Ok(f64_cell(value)),
            Err(_) => nil(),
        },

        Err(e) => Err(e),
    }
}
