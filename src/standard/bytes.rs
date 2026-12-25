//! The `bytes` module: numbers to bytes and back, and hexadecimal.
//!
//! The types and the values they take are the ones of `ffi`, without those that
//! depend on the platform or are not numbers. The byte order is always
//! given: there is no default to guess.

use fire::prelude::*;

use crate::standard::ffi::{CType, cell_to_ffi, ffi_to_cell, number_from_bits, number_to_bits};
use crate::standard::utils::*;

const TYPES: [&str; 10] = [
    "i8", "i16", "i32", "i64", "u8", "u16", "u32", "u64", "f32", "f64",
];

pub fn setup(fire: &mut FireEnv) -> Result<FireUnit, FireError> {
    let mut module = FireUnit::library();

    let functions: [(&str, AxolNativeFunction); 5] = [
        ("encode", encode),
        ("decode", decode),
        ("size", size),
        ("to_hex", to_hex),
        ("from_hex", from_hex),
    ];

    match register_functions(fire, &mut module, &functions) {
        Ok(()) => Ok(module),
        Err(e) => Err(e),
    }
}

/// The type named in argument `index`, and its size in bytes.
fn type_argument(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    index: usize,
) -> Result<(CType, usize), FireError> {
    let type_name = match arg_string(ctx, name, index) {
        Ok(type_name) => type_name,
        Err(e) => return Err(e),
    };

    if TYPES.contains(&type_name.as_str())
        && let Ok(ctype) = CType::parse(&type_name)
        && let Some(size) = ctype.size()
    {
        return Ok((ctype, size));
    }

    Err(fail(format!(
        "{name}() unknown type {type_name:?} (valid: {})",
        TYPES.join(", ")
    )))
}

/// Whether the order in argument `index` is little-endian.
fn order_argument(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    index: usize,
) -> Result<bool, FireError> {
    match arg_string(ctx, name, index) {
        Ok(order) => match order.as_str() {
            "le" => Ok(true),
            "be" => Ok(false),

            _ => Err(fail(format!(
                "{name}() got an unknown byte order {order:?}: use \"le\" or \"be\""
            ))),
        },

        Err(e) => Err(e),
    }
}

/// `bytes:encode(value, type, order)`: the bytes of `value`, which has to fit.
fn encode(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "bytes:encode";

    match expect_args(ctx, name, 3) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let (ctype, size) = match type_argument(ctx, name, 1) {
        Ok(ctype) => ctype,
        Err(e) => return Err(e),
    };

    let little = match order_argument(ctx, name, 2) {
        Ok(little) => little,
        Err(e) => return Err(e),
    };

    let value = arg(ctx, 0);

    let bits = match cell_to_ffi(ctx, &value) {
        Ok(value) => number_to_bits(ctype, &value),

        Err(_) => Err(format!(
            "expected a number as argument 1, got {}",
            kind_name(ctx, &value)
        )),
    };

    match bits {
        Ok(bits) if little => Ok(bytes_cell(ctx, &bits.to_le_bytes()[..size])),
        Ok(bits) => Ok(bytes_cell(ctx, &bits.to_be_bytes()[8 - size..])),
        Err(problem) => Err(fail(format!("{name}() {problem}"))),
    }
}

/// `bytes:decode(v, type, order, offset?)`: the value whose bytes are in `v`,
/// from `offset` on.
fn decode(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "bytes:decode";

    match expect_args_range(ctx, name, 3, 4) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let data = match arg_bytes(ctx, name, 0) {
        Ok(data) => data,
        Err(e) => return Err(e),
    };

    let (ctype, size) = match type_argument(ctx, name, 1) {
        Ok(ctype) => ctype,
        Err(e) => return Err(e),
    };

    let little = match order_argument(ctx, name, 2) {
        Ok(little) => little,
        Err(e) => return Err(e),
    };

    let offset = if ctx.args_len() == 4 {
        match arg_non_negative_int(ctx, name, 3) {
            Ok(offset) => offset,
            Err(e) => return Err(e),
        }
    } else {
        0
    };

    let rest = data.get(offset..).unwrap_or_default();

    let Some(taken) = rest.get(..size) else {
        return Err(fail(format!(
            "{name}() {:?} takes {size} {}, but there are only {} from offset {offset}: {} missing",
            ctype.name(),
            if size == 1 { "byte" } else { "bytes" },
            rest.len(),
            size - rest.len()
        )));
    };

    let mut buffer = [0u8; 8];

    let bits = if little {
        buffer[..size].copy_from_slice(taken);
        u64::from_le_bytes(buffer)
    } else {
        buffer[8 - size..].copy_from_slice(taken);
        u64::from_be_bytes(buffer)
    };

    match number_from_bits(ctype, bits) {
        Ok(value) => Ok(ffi_to_cell(ctx, value)),
        Err(problem) => Err(fail(format!("{name}() {problem}"))),
    }
}

/// `bytes:size(type)`: how many bytes the type takes.
fn size(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "bytes:size";

    match expect_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    match type_argument(ctx, name, 0) {
        Ok((_, size)) => Ok(int_cell(usize_to_int(size))),
        Err(e) => Err(e),
    }
}

/// `bytes:to_hex(v)`: two lower case digits for each byte.
fn to_hex(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "bytes:to_hex";

    match expect_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    match arg_bytes(ctx, name, 0) {
        Ok(data) => {
            let text = data.iter().map(|byte| format!("{byte:02x}")).collect();

            Ok(string_cell(ctx, text))
        }

        Err(e) => Err(e),
    }
}

/// `bytes:from_hex(s)`: the bytes, or `nil` if `s` is not hexadecimal, with two
/// digits for each byte.
fn from_hex(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "bytes:from_hex";

    match expect_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let text = match arg_string(ctx, name, 0) {
        Ok(text) => text,
        Err(e) => return Err(e),
    };

    match parse_hex(&text) {
        Some(data) => Ok(bytes_cell(ctx, &data)),
        None => nil(),
    }
}

fn parse_hex(text: &str) -> Option<Vec<u8>> {
    let digits: Vec<u8> = text
        .chars()
        .map(|digit| digit.to_digit(16).map(|digit| digit as u8))
        .collect::<Option<_>>()?;

    let (pairs, rest) = digits.as_chunks::<2>();

    if !rest.is_empty() {
        return None;
    }

    Some(pairs.iter().map(|[high, low]| high << 4 | low).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::standard::ffi::FfiValue;

    #[test]
    fn hex() {
        assert_eq!(parse_hex(""), Some(vec![]));
        assert_eq!(parse_hex("00fFa0"), Some(vec![0, 255, 160]));

        for text in ["0", "0g", "abc", "a b", "é", "+1", "0x"] {
            assert_eq!(parse_hex(text), None, "{text:?}");
        }
    }

    #[test]
    fn every_type_is_one_of_ffi_with_a_size() {
        for name in TYPES {
            assert!(CType::parse(name).unwrap().size().is_some(), "{name}");
        }
    }

    #[test]
    fn bits_go_there_and_back() {
        for (name, value) in [
            ("i8", FfiValue::Int(-128)),
            ("i64", FfiValue::Int(i64::MIN)),
            ("u64", FfiValue::Uint(u64::MAX)),
            ("f64", FfiValue::F64(-1.5)),
        ] {
            let ctype = CType::parse(name).unwrap();
            let bits = number_to_bits(ctype, &value).unwrap();

            assert_eq!(number_from_bits(ctype, bits), Ok(value), "{name}");
        }
    }
}
