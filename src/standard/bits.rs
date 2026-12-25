//! The `bits` module: the bits of `int`, `uint` and `byte` values.
//!
//! The two operands have the same type, and so has the result. A position goes
//! from 0, the lowest bit, to the width of the type minus 1; any other is an
//! error, where Rust would wrap it around.

use fire::prelude::*;

use crate::standard::utils::*;

const TYPES: &str = "int, uint or byte";

pub fn setup(fire: &mut FireEnv) -> Result<FireUnit, FireError> {
    let mut module = FireUnit::library();

    let functions: [(&str, AxolNativeFunction); 15] = [
        ("and", and),
        ("or", or),
        ("xor", xor),
        ("not", not),
        ("shl", shl),
        ("shr", shr),
        ("rotl", rotl),
        ("rotr", rotr),
        ("count_ones", count_ones),
        ("count_zeros", count_zeros),
        ("leading_zeros", leading_zeros),
        ("trailing_zeros", trailing_zeros),
        ("get", get),
        ("set", set),
        ("width", width),
    ];

    match register_functions(fire, &mut module, &functions) {
        Ok(()) => Ok(module),
        Err(e) => Err(e),
    }
}

/// A value to work on, with its type.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Bits {
    Int(isize),
    Uint(usize),
    Byte(u8),
}

/// Does the same to whatever type the value is of.
macro_rules! each {
    ($bits:expr, $value:ident => $result:expr) => {
        match $bits {
            Bits::Int($value) => Bits::Int($result),
            Bits::Uint($value) => Bits::Uint($result),
            Bits::Byte($value) => Bits::Byte($result),
        }
    };
}

/// A number about the bits of a value of any type.
macro_rules! count {
    ($bits:expr, $value:ident => $result:expr) => {
        match $bits {
            Bits::Int($value) => $result,
            Bits::Uint($value) => $result,
            Bits::Byte($value) => $result,
        }
    };
}

impl Bits {
    fn width(self) -> u32 {
        match self {
            Self::Int(_) => isize::BITS,
            Self::Uint(_) => usize::BITS,
            Self::Byte(_) => u8::BITS,
        }
    }

    /// The value with the bit `position` set to `on`.
    fn with(self, position: u32, on: bool) -> Self {
        if on {
            each!(self, a => a | (1 << position))
        } else {
            each!(self, a => a & !(1 << position))
        }
    }

    fn has(self, position: u32) -> bool {
        count!(self, a => (a >> position) & 1 == 1)
    }

    fn cell(self) -> FireBindedCell {
        match self {
            Self::Int(value) => int_cell(value),
            Self::Uint(value) => uint_cell(value),
            Self::Byte(value) => byte_cell(value),
        }
    }
}

// ======================
// Arguments
// ======================

fn bits_argument(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    index: usize,
) -> Result<Bits, FireError> {
    match arg(ctx, index) {
        FireCell::Int(value) => Ok(Bits::Int(value)),
        FireCell::Uint(value) => Ok(Bits::Uint(value)),
        FireCell::Byte(value) => Ok(Bits::Byte(value)),
        _ => Err(arg_error(ctx, name, index, TYPES)),
    }
}

/// The position in argument 1, for a value of `width` bits.
fn position_argument(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    width: u32,
) -> Result<u32, FireError> {
    let position = match arg_int(ctx, name, 1) {
        Ok(position) => position,
        Err(e) => return Err(e),
    };

    match u32::try_from(position) {
        Ok(position) if position < width => Ok(position),

        _ => Err(fail(format!(
            "{name}() expected an int from 0 to {} as argument 2, got {position}",
            width - 1
        ))),
    }
}

/// A function of one value.
fn one(ctx: &FireNativeFunctionCallContext, name: &str) -> Result<Bits, FireError> {
    match expect_args(ctx, name, 1) {
        Ok(()) => bits_argument(ctx, name, 0),
        Err(e) => Err(e),
    }
}

/// A function of a value and a position.
fn shift(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    f: impl Fn(Bits, u32) -> Bits,
) -> Result<FireBindedCell, FireError> {
    match expect_args(ctx, name, 2) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let value = match bits_argument(ctx, name, 0) {
        Ok(value) => value,
        Err(e) => return Err(e),
    };

    match position_argument(ctx, name, value.width()) {
        Ok(position) => Ok(f(value, position).cell()),
        Err(e) => Err(e),
    }
}

/// How `and`, `or` and `xor` combine two values of the same type.
#[derive(Clone, Copy)]
enum Combine {
    And,
    Or,
    Xor,
}

impl Combine {
    fn apply<T>(self, left: T, right: T) -> T
    where
        T: std::ops::BitAnd<Output = T>
            + std::ops::BitOr<Output = T>
            + std::ops::BitXor<Output = T>,
    {
        match self {
            Self::And => left & right,
            Self::Or => left | right,
            Self::Xor => left ^ right,
        }
    }
}

fn combine(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    how: Combine,
) -> Result<FireBindedCell, FireError> {
    match expect_args(ctx, name, 2) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let left = match bits_argument(ctx, name, 0) {
        Ok(left) => left,
        Err(e) => return Err(e),
    };

    let right = match bits_argument(ctx, name, 1) {
        Ok(right) => right,
        Err(e) => return Err(e),
    };

    let result = match (left, right) {
        (Bits::Int(left), Bits::Int(right)) => Bits::Int(how.apply(left, right)),
        (Bits::Uint(left), Bits::Uint(right)) => Bits::Uint(how.apply(left, right)),
        (Bits::Byte(left), Bits::Byte(right)) => Bits::Byte(how.apply(left, right)),

        _ => {
            return Err(fail(format!(
                "{name}() expected two values of the same type, got {} and {}",
                kind_name(ctx, &arg(ctx, 0)),
                kind_name(ctx, &arg(ctx, 1))
            )));
        }
    };

    Ok(result.cell())
}

// ======================
// Functions
// ======================

/// `bits:and(a, b)`.
fn and(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    combine(ctx, "bits:and", Combine::And)
}

/// `bits:or(a, b)`.
fn or(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    combine(ctx, "bits:or", Combine::Or)
}

/// `bits:xor(a, b)`.
fn xor(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    combine(ctx, "bits:xor", Combine::Xor)
}

/// `bits:not(a)`: every bit inverted.
fn not(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match one(ctx, "bits:not") {
        Ok(value) => Ok(each!(value, a => !a).cell()),
        Err(e) => Err(e),
    }
}

/// `bits:shl(a, n)`: what passes the highest bit is lost.
fn shl(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    shift(ctx, "bits:shl", |value, n| each!(value, a => a << n))
}

/// `bits:shr(a, n)`: an `int` keeps its sign.
fn shr(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    shift(ctx, "bits:shr", |value, n| each!(value, a => a >> n))
}

/// `bits:rotl(a, n)`: what passes the highest bit comes back at the lowest.
fn rotl(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    shift(
        ctx,
        "bits:rotl",
        |value, n| each!(value, a => a.rotate_left(n)),
    )
}

/// `bits:rotr(a, n)`: what passes the lowest bit comes back at the highest.
fn rotr(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    shift(
        ctx,
        "bits:rotr",
        |value, n| each!(value, a => a.rotate_right(n)),
    )
}

fn count_cell(count: Result<u32, FireError>) -> Result<FireBindedCell, FireError> {
    match count {
        Ok(count) => Ok(int_cell(usize_to_int(count as usize))),
        Err(e) => Err(e),
    }
}

/// `bits:count_ones(a)`.
fn count_ones(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    count_cell(one(ctx, "bits:count_ones").map(|value| count!(value, a => a.count_ones())))
}

/// `bits:count_zeros(a)`.
fn count_zeros(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    count_cell(one(ctx, "bits:count_zeros").map(|value| count!(value, a => a.count_zeros())))
}

/// `bits:leading_zeros(a)`: from the highest bit down; the width for 0.
fn leading_zeros(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    count_cell(one(ctx, "bits:leading_zeros").map(|value| count!(value, a => a.leading_zeros())))
}

/// `bits:trailing_zeros(a)`: from the lowest bit up; the width for 0.
fn trailing_zeros(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    count_cell(one(ctx, "bits:trailing_zeros").map(|value| count!(value, a => a.trailing_zeros())))
}

/// `bits:width(a)`: how many bits the type of `a` has.
fn width(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    count_cell(one(ctx, "bits:width").map(Bits::width))
}

/// `bits:get(a, i)`: whether the bit `i` is 1.
fn get(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "bits:get";

    match expect_args(ctx, name, 2) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let value = match bits_argument(ctx, name, 0) {
        Ok(value) => value,
        Err(e) => return Err(e),
    };

    match position_argument(ctx, name, value.width()) {
        Ok(position) => Ok(bool_cell(value.has(position))),
        Err(e) => Err(e),
    }
}

/// `bits:set(a, i, on)`: `a` with the bit `i` changed.
fn set(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "bits:set";

    match expect_args(ctx, name, 3) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let value = match bits_argument(ctx, name, 0) {
        Ok(value) => value,
        Err(e) => return Err(e),
    };

    let position = match position_argument(ctx, name, value.width()) {
        Ok(position) => position,
        Err(e) => return Err(e),
    };

    match arg_bool(ctx, name, 2) {
        Ok(on) => Ok(value.with(position, on).cell()),
        Err(e) => Err(e),
    }
}
