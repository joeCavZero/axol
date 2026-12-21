//! The `math` module.
//!
//! - Constants: `pi`, `tau`, `e`, `inf`, `nan` (`f64`); `int_min`,
//!   `int_max` (`int`); `uint_max` (`uint`).
//! - Float functions (`sqrt`, `sin`, `floor`, ...) take an `f32` or an `f64`
//!   and return the same type. An integer is an error: convert it with
//!   `x as f64`. Functions of two floats need both of the same type.
//! - Numeric functions (`abs`, `sign`, `min`, `max`, `clamp`) take `int`,
//!   `uint`, `byte`, `f32` or `f64`, all arguments of the same type, and
//!   return that type. `gcd` and `lcm` take `int` or `uint`.
//!
//! There is no `pow`: Fire's `**` operator already raises `int`, `uint`,
//! `byte`, `f32` and `f64` values (`2 ** 10`, `2.0f64 ** 0.5f64`).

use fire::prelude::*;

use crate::standard::utils::*;

type FloatUnary = (&'static str, fn(f64) -> f64, fn(f32) -> f32);
type FloatPredicate = (&'static str, fn(f64) -> bool, fn(f32) -> bool);
type FloatBinary = (&'static str, fn(f64, f64) -> f64, fn(f32, f32) -> f32);

const FLOAT_UNARY: [FloatUnary; 22] = [
    ("sin", f64::sin, f32::sin),
    ("cos", f64::cos, f32::cos),
    ("tan", f64::tan, f32::tan),
    ("asin", f64::asin, f32::asin),
    ("acos", f64::acos, f32::acos),
    ("atan", f64::atan, f32::atan),
    ("sinh", f64::sinh, f32::sinh),
    ("cosh", f64::cosh, f32::cosh),
    ("tanh", f64::tanh, f32::tanh),
    ("sqrt", f64::sqrt, f32::sqrt),
    ("cbrt", f64::cbrt, f32::cbrt),
    ("exp", f64::exp, f32::exp),
    ("ln", f64::ln, f32::ln),
    ("log2", f64::log2, f32::log2),
    ("log10", f64::log10, f32::log10),
    ("floor", f64::floor, f32::floor),
    ("ceil", f64::ceil, f32::ceil),
    // Halfway cases round away from zero: round(2.5) is 3, round(-2.5) is -3.
    ("round", f64::round, f32::round),
    ("trunc", f64::trunc, f32::trunc),
    ("fract", f64::fract, f32::fract),
    ("to_radians", f64::to_radians, f32::to_radians),
    ("to_degrees", f64::to_degrees, f32::to_degrees),
];

const FLOAT_PREDICATES: [FloatPredicate; 3] = [
    ("is_nan", f64::is_nan, f32::is_nan),
    ("is_finite", f64::is_finite, f32::is_finite),
    ("is_infinite", f64::is_infinite, f32::is_infinite),
];

const FLOAT_BINARY: [FloatBinary; 3] = [
    ("atan2", f64::atan2, f32::atan2),
    ("log", f64::log, f32::log),
    ("hypot", f64::hypot, f32::hypot),
];

pub fn setup(fire: &mut FireEnv) -> Result<FireUnit, FireError> {
    let mut module = FireUnit::library();

    let constants = [
        ("pi", FireCell::Float64(std::f64::consts::PI)),
        ("tau", FireCell::Float64(std::f64::consts::TAU)),
        ("e", FireCell::Float64(std::f64::consts::E)),
        ("inf", FireCell::Float64(f64::INFINITY)),
        ("nan", FireCell::Float64(f64::NAN)),
        ("int_min", FireCell::Int(isize::MIN)),
        ("int_max", FireCell::Int(isize::MAX)),
        ("uint_max", FireCell::Uint(usize::MAX)),
    ];

    for (name, cell) in constants {
        match register_constant(fire, &mut module, name, FireValue::Cell(cell)) {
            Ok(()) => {}
            Err(e) => return Err(e),
        }
    }

    for (name, for_f64, for_f32) in FLOAT_UNARY {
        let full_name = format!("math:{name}");

        let result = module.register_immutable_native_function(fire, name, move |ctx| {
            float_unary(ctx, &full_name, for_f64, for_f32)
        });

        match result {
            Ok(()) => {}
            Err(e) => return Err(e),
        }
    }

    for (name, for_f64, for_f32) in FLOAT_PREDICATES {
        let full_name = format!("math:{name}");

        let result = module.register_immutable_native_function(fire, name, move |ctx| {
            float_predicate(ctx, &full_name, for_f64, for_f32)
        });

        match result {
            Ok(()) => {}
            Err(e) => return Err(e),
        }
    }

    for (name, for_f64, for_f32) in FLOAT_BINARY {
        let full_name = format!("math:{name}");

        let result = module.register_immutable_native_function(fire, name, move |ctx| {
            float_binary(ctx, &full_name, for_f64, for_f32)
        });

        match result {
            Ok(()) => {}
            Err(e) => return Err(e),
        }
    }

    let functions: [(&str, AxolNativeFunction); 7] = [
        ("abs", abs),
        ("sign", sign),
        ("min", min),
        ("max", max),
        ("clamp", clamp),
        ("gcd", gcd),
        ("lcm", lcm),
    ];

    match register_functions(fire, &mut module, &functions) {
        Ok(()) => Ok(module),
        Err(e) => Err(e),
    }
}

// ======================
// Float functions
// ======================

fn float_unary(
    ctx: &mut FireNativeFunctionCallContext,
    name: &str,
    for_f64: fn(f64) -> f64,
    for_f32: fn(f32) -> f32,
) -> Result<FireBindedCell, FireError> {
    match expect_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    match arg_float(ctx, name, 0) {
        Ok(AxolFloat::F64(x)) => Ok(f64_cell(for_f64(x))),
        Ok(AxolFloat::F32(x)) => Ok(f32_cell(for_f32(x))),
        Err(e) => Err(e),
    }
}

fn float_predicate(
    ctx: &mut FireNativeFunctionCallContext,
    name: &str,
    for_f64: fn(f64) -> bool,
    for_f32: fn(f32) -> bool,
) -> Result<FireBindedCell, FireError> {
    match expect_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    match arg_float(ctx, name, 0) {
        Ok(AxolFloat::F64(x)) => Ok(bool_cell(for_f64(x))),
        Ok(AxolFloat::F32(x)) => Ok(bool_cell(for_f32(x))),
        Err(e) => Err(e),
    }
}

fn float_binary(
    ctx: &mut FireNativeFunctionCallContext,
    name: &str,
    for_f64: fn(f64, f64) -> f64,
    for_f32: fn(f32, f32) -> f32,
) -> Result<FireBindedCell, FireError> {
    match expect_args(ctx, name, 2) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let left = match arg_float(ctx, name, 0) {
        Ok(value) => value,
        Err(e) => return Err(e),
    };

    let right = match arg_float(ctx, name, 1) {
        Ok(value) => value,
        Err(e) => return Err(e),
    };

    match (left, right) {
        (AxolFloat::F64(a), AxolFloat::F64(b)) => Ok(f64_cell(for_f64(a, b))),
        (AxolFloat::F32(a), AxolFloat::F32(b)) => Ok(f32_cell(for_f32(a, b))),

        (a, b) => Err(fail(format!(
            "{name}() expected arguments of the same type, got {} and {}: convert one with 'as'",
            a.kind(),
            b.kind()
        ))),
    }
}

// ======================
// Numeric functions
// ======================

#[derive(Debug, Clone, Copy)]
enum Number {
    Int(isize),
    Uint(usize),
    Byte(u8),
    F32(f32),
    F64(f64),
}

impl Number {
    fn kind(self) -> &'static str {
        match self {
            Self::Int(_) => "int",
            Self::Uint(_) => "uint",
            Self::Byte(_) => "byte",
            Self::F32(_) => "f32",
            Self::F64(_) => "f64",
        }
    }

    fn cell(self) -> FireBindedCell {
        match self {
            Self::Int(v) => int_cell(v),
            Self::Uint(v) => uint_cell(v),
            Self::Byte(v) => byte_cell(v),
            Self::F32(v) => f32_cell(v),
            Self::F64(v) => f64_cell(v),
        }
    }

    /// `self < other` for numbers of the same type.
    fn less_than(self, other: Self) -> bool {
        match (self, other) {
            (Self::Int(a), Self::Int(b)) => a < b,
            (Self::Uint(a), Self::Uint(b)) => a < b,
            (Self::Byte(a), Self::Byte(b)) => a < b,
            (Self::F32(a), Self::F32(b)) => a < b,
            (Self::F64(a), Self::F64(b)) => a < b,
            _ => false,
        }
    }
}

fn arg_number(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    index: usize,
) -> Result<Number, FireError> {
    match arg(ctx, index) {
        FireCell::Int(v) => Ok(Number::Int(v)),
        FireCell::Uint(v) => Ok(Number::Uint(v)),
        FireCell::Byte(v) => Ok(Number::Byte(v)),
        FireCell::Float32(v) => Ok(Number::F32(v)),
        FireCell::Float64(v) => Ok(Number::F64(v)),
        _ => Err(arg_error(ctx, name, index, "a number")),
    }
}

/// `count` numbers, all of the same type.
fn same_type_numbers(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    count: usize,
) -> Result<Vec<Number>, FireError> {
    match expect_args(ctx, name, count) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let mut numbers = Vec::with_capacity(count);

    for index in 0..count {
        match arg_number(ctx, name, index) {
            Ok(number) => numbers.push(number),
            Err(e) => return Err(e),
        }
    }

    let first = numbers[0].kind();

    for number in numbers.iter().skip(1) {
        if number.kind() != first {
            let kinds: Vec<&str> = numbers.iter().map(|number| number.kind()).collect();

            return Err(fail(format!(
                "{name}() expected arguments of the same type, got {}: convert with 'as'",
                kinds.join(" and ")
            )));
        }
    }

    Ok(numbers)
}

/// `math:abs(x)`. `abs(math:int_min)` does not fit in an `int`.
fn abs(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let numbers = match same_type_numbers(ctx, "math:abs", 1) {
        Ok(numbers) => numbers,
        Err(e) => return Err(e),
    };

    let result = match numbers[0] {
        Number::Int(v) => match v.checked_abs() {
            Some(v) => Number::Int(v),

            None => {
                return Err(FireError::NumericOverflow(format!(
                    "math:abs() overflow: the absolute value of {v} does not fit in int"
                )));
            }
        },

        Number::F32(v) => Number::F32(v.abs()),
        Number::F64(v) => Number::F64(v.abs()),
        unsigned => unsigned,
    };

    Ok(result.cell())
}

/// `math:sign(x)`: -1, 0 or 1 in the type of `x`. `uint` and `byte` give 0
/// or 1; a float NaN gives NaN, and -0.0 gives -0.0.
fn sign(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let numbers = match same_type_numbers(ctx, "math:sign", 1) {
        Ok(numbers) => numbers,
        Err(e) => return Err(e),
    };

    let result = match numbers[0] {
        Number::Int(v) => Number::Int(v.signum()),
        Number::Uint(v) => Number::Uint(usize::from(v > 0)),
        Number::Byte(v) => Number::Byte(u8::from(v > 0)),
        Number::F32(v) => Number::F32(if v == 0.0 || v.is_nan() {
            v
        } else {
            v.signum()
        }),
        Number::F64(v) => Number::F64(if v == 0.0 || v.is_nan() {
            v
        } else {
            v.signum()
        }),
    };

    Ok(result.cell())
}

fn min(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match same_type_numbers(ctx, "math:min", 2) {
        Ok(numbers) => {
            let (a, b) = (numbers[0], numbers[1]);

            Ok(if b.less_than(a) { b } else { a }.cell())
        }

        Err(e) => Err(e),
    }
}

fn max(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match same_type_numbers(ctx, "math:max", 2) {
        Ok(numbers) => {
            let (a, b) = (numbers[0], numbers[1]);

            Ok(if a.less_than(b) { b } else { a }.cell())
        }

        Err(e) => Err(e),
    }
}

/// `math:clamp(x, lo, hi)`: `lo` when `x < lo`, `hi` when `x > hi`.
fn clamp(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let numbers = match same_type_numbers(ctx, "math:clamp", 3) {
        Ok(numbers) => numbers,
        Err(e) => return Err(e),
    };

    let (x, lo, hi) = (numbers[0], numbers[1], numbers[2]);

    if hi.less_than(lo) {
        return Err(fail(
            "math:clamp() expected lo <= hi (arguments 2 and 3)".to_string(),
        ));
    }

    let result = if x.less_than(lo) {
        lo
    } else if hi.less_than(x) {
        hi
    } else {
        x
    };

    Ok(result.cell())
}

fn gcd_u(mut a: usize, mut b: usize) -> usize {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }

    a
}

/// Two `int` or two `uint` arguments.
fn integer_pair(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
) -> Result<(Number, Number), FireError> {
    let numbers = match same_type_numbers(ctx, name, 2) {
        Ok(numbers) => numbers,
        Err(e) => return Err(e),
    };

    match numbers[0] {
        Number::Int(_) | Number::Uint(_) => Ok((numbers[0], numbers[1])),

        other => Err(fail(format!(
            "{name}() expected int or uint arguments, got {}",
            other.kind()
        ))),
    }
}

fn overflow(name: &str, what: &str) -> FireError {
    FireError::NumericOverflow(format!("{name}() overflow: {what}"))
}

/// `math:gcd(a, b)`: the greatest common divisor, never negative;
/// `gcd(0, 0)` is 0.
fn gcd(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "math:gcd";

    match integer_pair(ctx, name) {
        Ok((Number::Int(a), Number::Int(b))) => {
            let result = gcd_u(a.unsigned_abs(), b.unsigned_abs());

            match isize::try_from(result) {
                Ok(result) => Ok(int_cell(result)),
                Err(_) => Err(overflow(name, "the result does not fit in int")),
            }
        }

        Ok((Number::Uint(a), Number::Uint(b))) => Ok(uint_cell(gcd_u(a, b))),

        Ok(_) => Err(fail(format!("{name}() expected int or uint arguments"))),

        Err(e) => Err(e),
    }
}

/// `math:lcm(a, b)`: the least common multiple, never negative; 0 if
/// either is 0.
fn lcm(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "math:lcm";

    let lcm_u = |a: usize, b: usize| -> Option<usize> {
        if a == 0 || b == 0 {
            Some(0)
        } else {
            (a / gcd_u(a, b)).checked_mul(b)
        }
    };

    match integer_pair(ctx, name) {
        Ok((Number::Int(a), Number::Int(b))) => {
            match lcm_u(a.unsigned_abs(), b.unsigned_abs()).and_then(|v| isize::try_from(v).ok()) {
                Some(result) => Ok(int_cell(result)),
                None => Err(overflow(name, "the result does not fit in int")),
            }
        }

        Ok((Number::Uint(a), Number::Uint(b))) => match lcm_u(a, b) {
            Some(result) => Ok(uint_cell(result)),
            None => Err(overflow(name, "the result does not fit in uint")),
        },

        Ok(_) => Err(fail(format!("{name}() expected int or uint arguments"))),

        Err(e) => Err(e),
    }
}
