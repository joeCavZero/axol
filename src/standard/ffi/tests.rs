//! The Rust compiler is the reference of the conventions: each signature is a
//! real `extern` function, called through `Call`. `extern "C"` is the one of
//! the target, and x86_64 has the ones of the other systems too.

use super::abi::Leaf;
use super::*;

use std::cell::Cell;
use std::mem::offset_of;

/// A type of the tests, with a value for each `seed`.
trait Sample: Sized + Copy + PartialEq + std::fmt::Debug {
    fn sample(seed: u8) -> Self;
    fn abi() -> AbiType;

    /// Safety: `to` must have room for it: 8 bytes for a scalar.
    unsafe fn put(self, to: *mut u8);
}

macro_rules! scalar {
    ($($type:ty, $class:ident, |$seed:ident| $value:expr, |$from:ident| $bits:expr;)*) => {
        $(impl Sample for $type {
            fn sample($seed: u8) -> Self {
                $value
            }

            fn abi() -> AbiType {
                AbiType::Scalar {
                    class: Class::$class,
                    size: size_of::<Self>(),
                }
            }

            unsafe fn put(self, to: *mut u8) {
                let $from = self;

                // SAFETY: the caller guarantees the 8 bytes.
                unsafe { to.cast::<u64>().write($bits) }
            }
        })*
    };
}

// Negative integers, which need their extension.
scalar! {
    u8, Int, |seed| 200 + seed, |v| v.into();
    i8, Int, |seed| -100 + seed as i8, |v| v as u64;
    i16, Int, |seed| -30000 + i16::from(seed), |v| v as u64;
    i32, Int, |seed| -2_000_000_000 + i32::from(seed), |v| v as u64;
    u32, Int, |seed| 4_000_000_000 + u32::from(seed), |v| v.into();
    i64, Int, |seed| i64::MIN + i64::from(seed), |v| v as u64;
    usize, Int, |seed| usize::MAX - usize::from(seed), |v| v as u64;
    f32, F32, |seed| f32::from(seed) + 0.25, |v| v.to_bits().into();
    f64, F64, |seed| f64::from(seed) + 0.1, |v| v.to_bits();
}

/// The scalars of a field, which may be an array or a struct.
trait Leaves {
    fn leaves() -> Vec<Leaf>;
    fn value(seed: u8) -> Self;
}

macro_rules! leaf {
    ($($type:ty)*) => {
        $(impl Leaves for $type {
            fn leaves() -> Vec<Leaf> {
                match Self::abi() {
                    AbiType::Scalar { class, .. } => vec![Leaf { offset: 0, class }],
                    AbiType::Struct { leaves, .. } => leaves,
                }
            }

            fn value(seed: u8) -> Self {
                Self::sample(seed)
            }
        })*
    };
}

leaf! { u8 i8 i16 i32 u32 i64 usize f32 f64 }

impl<T: Leaves, const N: usize> Leaves for [T; N] {
    fn leaves() -> Vec<Leaf> {
        (0..N)
            .flat_map(|at| {
                T::leaves().into_iter().map(move |leaf| Leaf {
                    offset: at * size_of::<T>() + leaf.offset,
                    class: leaf.class,
                })
            })
            .collect()
    }

    fn value(seed: u8) -> Self {
        std::array::from_fn(|at| T::value(seed.wrapping_add(at as u8) % 50))
    }
}

macro_rules! structs {
    ($($name:ident { $($field:ident: $type:ty),* })*) => {
        $(
            #[derive(Debug, Clone, Copy, PartialEq)]
            #[repr(C)]
            struct $name {
                $($field: $type),*
            }

            impl Sample for $name {
                fn sample(seed: u8) -> Self {
                    let mut next = seed;

                    $(
                        next = (next + 7) % 50;
                        let $field = <$type>::value(next);
                    )*

                    Self { $($field),* }
                }

                fn abi() -> AbiType {
                    let mut leaves = Vec::new();

                    $(leaves.extend(<$type>::leaves().into_iter().map(|leaf| Leaf {
                        offset: offset_of!(Self, $field) + leaf.offset,
                        class: leaf.class,
                    }));)*

                    AbiType::Struct { size: size_of::<Self>(), leaves }
                }

                unsafe fn put(self, to: *mut u8) {
                    // SAFETY: the caller guarantees the room.
                    unsafe { to.cast::<Self>().write_unaligned(self) }
                }
            }

            leaf! { $name }
        )*
    };
}

structs! {
    Color { r: u8, g: u8, b: u8, a: u8 }
    Vector2 { x: f32, y: f32 }
    Vector3 { x: f32, y: f32, z: f32 }
    Rectangle { x: f32, y: f32, width: f32, height: f32 }
    Double { x: f64 }
    Doubles { x: f64, y: f64 }
    FourDoubles { x: [f64; 4] }
    FiveFloats { x: [f32; 5] }
    FloatInt { x: f32, n: i32 }
    LongFloat { n: i64, x: f32 }
    FloatLong { x: f32, y: f32, n: i64 }
    Texture2D { id: u32, width: i32, height: i32, mipmaps: i32, format: i32 }
    Camera2D { offset: Vector2, target: Vector2, rotation: f32, zoom: f32 }
    Font { base: i32, count: i32, padding: i32, texture: Texture2D, recs: usize, glyphs: usize }
    Matrix { m: [f32; 16] }
    Params { params: [f32; 4] }
    OneFloat { x: f32 }
    Nested { a: OneFloat, b: Vector2 }
    Bytes1 { b: [u8; 1] }
    Bytes3 { b: [u8; 3] }
    Bytes5 { b: [u8; 5] }
    Ints12 { n: [i32; 3] }
    Longs16 { n: [i64; 2] }
    Bytes17 { b: [u8; 17] }
    Longs24 { n: [i64; 3] }
    Mixed { a: i8, b: i16, c: u8, d: f64 }
}

const RESULT: u8 = 41;

thread_local! {
    /// How many arguments were right in the last call.
    static RIGHT: Cell<usize> = const { Cell::new(0) };
}

fn receive<T: Sample>(index: u8, value: T) {
    assert_eq!(value, T::sample(index), "argument {index}");
    RIGHT.set(RIGHT.get() + 1);
}

/// The stack must be aligned to 16 at the call: the compiler trusts it to
/// align what it puts there.
fn check_alignment(value: &u128) {
    assert_eq!(
        std::hint::black_box(value as *const u128) as usize % 16,
        0,
        "the stack is not aligned"
    );
}

/// Calls the function through `Call`, with a sample in each argument.
fn call_with<R: Sample>(
    convention: Convention,
    function: *const c_void,
    params: &[(AbiType, &dyn Fn(*mut u8))],
) -> R {
    let abi: Vec<AbiType> = params.iter().map(|(abi, _)| abi.clone()).collect();
    let call = Call::new(convention, &abi, Some(&R::abi()), 0).unwrap();
    let frame = call.frame();

    for (index, (_, put)) in params.iter().enumerate() {
        put(call.arg(&frame, index));
    }

    RIGHT.set(0);

    // SAFETY: the callers declare the function with these types.
    unsafe {
        call.run(function, &frame);
        call.result(&frame).cast::<R>().read_unaligned()
    }
}

/// Declares `extern $abi` functions with these signatures and calls them.
macro_rules! check_in {
    ($abi:literal, $convention:expr, $( ($($arg:ident: $type:ty),*) -> $result:ty; )*) => {
        $({
            // Without parameters, nothing is counted.
            #[allow(clippy::too_many_arguments, unused_mut, unused_assignments)]
            extern $abi fn function($($arg: $type),*) -> $result {
                let local = 0u128;
                check_alignment(&local);

                let mut index = 0u8;
                $(
                    receive(index, $arg);
                    index += 1;
                )*

                assert_eq!(usize::from(index), RIGHT.get());
                <$result>::sample(RESULT)
            }

            #[allow(unused_mut)]
            let mut params: Vec<(AbiType, &dyn Fn(*mut u8))> = Vec::new();
            #[allow(unused_mut)]
            let mut index = 0u8;

            $(
                let at = index;
                // SAFETY: `call_with` gives room for the type.
                let $arg = move |to: *mut u8| unsafe { <$type>::sample(at).put(to) };
                params.push((<$type>::abi(), &$arg));
                index += 1;
            )*

            let result: $result = call_with($convention, function as *const c_void, &params);

            let shown = concat!($abi, " (", $(stringify!($type), ", ",)* ") -> ", stringify!($result));

            assert_eq!(result, <$result>::sample(RESULT), "{shown}");
            assert_eq!(RIGHT.get(), usize::from(index), "{shown}");
        })*
    };
}

macro_rules! check {
    ($($signature:tt)*) => {
        check_in!("C", Convention::HOST, $($signature)*);

        #[cfg(target_arch = "x86_64")]
        {
            check_in!("sysv64", Convention::SystemV, $($signature)*);
            check_in!("win64", Convention::Windows, $($signature)*);
        }
    };
}

/// Each struct alone, between integers and between floats, and as the result
/// of a function with integers, which moves them if its address is hidden.
macro_rules! check_struct {
    ($($type:ty)*) => {
        $(check! {
            (a: $type) -> $type;
            (a: i32, b: $type, c: i32) -> $type;
            (a: f32, b: $type, c: f64) -> i32;
            (a: $type, b: $type, c: $type, d: $type, e: $type) -> $type;
            (a: i64, b: f32, c: usize) -> $type;
        })*
    };
}

#[test]
fn scalars() {
    check! {
        () -> i32;
        (a: i8, b: i16, c: i32, d: i64, e: u8, f: u32) -> i8;
        (a: f32, b: f64) -> f32;
        (a: i32, b: f64, c: f32, d: u8) -> f64;
        (a: f64, b: i64, c: f64, d: i64, e: f64, f: i64) -> u8;
        (a: f32, b: i32, c: f32, d: i32, e: f32, f: i32, g: f32, h: i32, i: f32) -> usize;
    }
}

#[test]
fn small_structs() {
    check_struct! {
        Color Vector2 Vector3 Rectangle Double Doubles FloatInt LongFloat FloatLong
        Params OneFloat Nested Bytes1 Bytes3 Bytes5 Ints12 Longs16 Mixed
    }
}

#[test]
fn large_structs() {
    check_struct! {
        FourDoubles FiveFloats Texture2D Camera2D Font Matrix Bytes17 Longs24
    }
}

#[test]
fn registers_run_out() {
    check! {
        (a: i32, b: i32, c: i32, d: i32, e: i32, f: i32, g: i32, h: Color, i: i32, j: Color) -> Color;
        (a: f32, b: f32, c: f32, d: f32, e: f32, f: f32, g: f32, h: Vector2, i: f32, j: f64) -> Vector2;
        (a: f64, b: f64, c: f64, d: f64, e: f64, f: f64, g: f64, h: Rectangle, i: f64, j: f32) -> Rectangle;
        (a: f64, b: f64, c: f64, d: f64, e: f64, f: f64, g: f64, h: Vector3, i: f32, j: f32, k: Vector3, l: i32) -> f32;
        (a: i64, b: i64, c: i64, d: i64, e: i64, f: Longs16, g: i64, h: Longs16, i: i64) -> Longs16;
        (a: i64, b: i64, c: i64, d: i64, e: i64, f: i64, g: i64, h: Longs16, i: i64, j: f32) -> Longs24;
        (a: i64, b: i64, c: i64, d: i64, e: i64, f: i64, g: LongFloat, h: f64, i: i64) -> LongFloat;
        (a: i64, b: i64, c: i64, d: i64, e: i64, f: i64, g: i64, h: i64, i: Texture2D, j: i8, k: Matrix) -> Matrix;
    }
}

/// Where Apple does not round to 8 bytes.
#[test]
fn small_scalars_on_the_stack() {
    check! {
        (a: i64, b: i64, c: i64, d: i64, e: i64, f: i64, g: i64, h: i64,
         i: i8, j: i16, k: u8, l: i32, m: i8, n: i64, o: i8) -> i16;
        (a: f64, b: f64, c: f64, d: f64, e: f64, f: f64, g: f64, h: f64,
         i: f32, j: f64, k: f32, l: Vector3, m: f32, n: i8) -> f64;
        (a: i64, b: i64, c: i64, d: i64, e: i64, f: i64, g: i64, h: i64,
         i: i8, j: Bytes3, k: i8, l: Bytes5, m: i16, n: Texture2D, o: u8) -> Bytes3;
    }
}

#[test]
fn many_parameters() {
    check! {
        (a: Texture2D, b: Rectangle, c: Rectangle, d: Vector2, e: f32, f: Color, g: i32, h: f32, i: u8) -> i32;
        (a0: i32, a1: f32, a2: i8, a3: f64, a4: i64, a5: f32, a6: u8, a7: f32,
         a8: i32, a9: f32, b0: i8, b1: f64, b2: i64, b3: f32, b4: u8, b5: f32,
         b6: i32, b7: f32, b8: i8, b9: f64, c0: i64, c1: f32, c2: u8, c3: f32,
         c4: Color, c5: Vector2, c6: i8, c7: Matrix, c8: i64, c9: f32, d0: u8, d1: Vector3) -> Matrix;
    }
}

/// The caller gives back the registers and the stack as they were.
#[test]
fn many_calls() {
    extern "C" fn nothing(_: Longs24) {}

    let call = Call::new(Convention::HOST, &[Longs24::abi()], None, 0).unwrap();

    let mut total = 0u64;

    for at in 0..1000 {
        let frame = call.frame();

        // SAFETY: the function has this signature.
        unsafe {
            Longs24::sample(3).put(call.arg(&frame, 0));
            call.run(nothing as *const c_void, &frame);
        }

        total += at;
    }

    assert_eq!(total, 499_500);
}

#[test]
fn the_stack_has_a_limit() {
    let huge = AbiType::Struct {
        size: 100_000,
        leaves: Vec::new(),
    };

    let error = Call::new(Convention::SystemV, std::slice::from_ref(&huge), None, 0).unwrap_err();
    assert!(error.contains("take 100000 bytes of the stack"), "{error}");

    // The others pass its address.
    assert!(Call::new(Convention::Aapcs64, &[huge], None, 0).is_ok());
}

// ======================
// Signatures
// ======================

fn scalar(name: &str) -> ValueType {
    ValueType::Scalar(CType::parse(name).unwrap())
}

fn signature(params: &[&str], result: &str) -> Result<Signature, String> {
    let params = params
        .iter()
        .map(|name| ParamType::Value(scalar(name)))
        .collect();

    Signature::new(params, scalar(result))
}

#[test]
fn signature_limits() {
    assert!(signature(&["f32"; 32], "void").is_ok());

    assert_eq!(
        signature(&["i32"; 33], "void").unwrap_err(),
        "supports at most 32 parameters, got 33"
    );

    assert!(signature(&["void"], "void").is_err());
    assert!(CType::parse("int").is_err());
}

#[test]
fn argument_counts() {
    let signature = signature(&["i8"], "i8").unwrap();

    assert_eq!(signature.check_count(1), Ok(()));
    assert_eq!(
        signature.check_count(0),
        Err("expected 1 argument, got 0".to_string())
    );
}

// ======================
// Values
// ======================

#[test]
fn argument_checks() {
    assert_eq!(
        number_to_bits(CType::I8, &FfiValue::Int(300)),
        Err("300 is out of range for \"i8\" (-128 to 127)".to_string())
    );
    assert_eq!(
        number_to_bits(CType::I8, &FfiValue::Uint(1)),
        Err("expected int for \"i8\", got uint".to_string())
    );
    assert_eq!(
        number_to_bits(CType::I8, &FfiValue::Int(-1)),
        Ok(u64::MAX),
        "extended to 64 bits"
    );
}

/// A function may leave anything over the width of its result.
#[test]
fn results_are_cut_to_their_width() {
    extern "C" fn dirty() -> u64 {
        0xdead_beef_ffff_fffe
    }

    let call = signature(&[], "i32").unwrap().call;
    let frame = call.frame();

    // SAFETY: the function has this signature, but for its result, which is
    // in the same register.
    let bits = unsafe {
        call.run(dirty as *const c_void, &frame);
        call.result(&frame).cast::<u64>().read()
    };

    assert_eq!(bits, 0xdead_beef_ffff_fffe);
    assert_eq!(from_bits(CType::I32, bits), Ok(FfiValue::Int(-2)));
    assert_eq!(from_bits(CType::U8, bits), Ok(FfiValue::Byte(254)));
    assert_eq!(from_bits(CType::Bool, 0xff00), Ok(FfiValue::Bool(false)));
}

#[test]
fn memory_round_trip() {
    let ptr = allocate(16).unwrap();

    // SAFETY: the block has 16 bytes.
    unsafe {
        write_value(ptr, CType::I32, &FfiValue::Int(-7)).unwrap();
        write_value(ptr + 4, CType::F32, &FfiValue::F32(1.5)).unwrap();
        write_value(ptr + 8, CType::U16, &FfiValue::Uint(65_535)).unwrap();

        assert_eq!(read_value(ptr, CType::I32), Ok(FfiValue::Int(-7)));
        assert_eq!(read_value(ptr + 4, CType::F32), Ok(FfiValue::F32(1.5)));
        assert_eq!(read_value(ptr + 8, CType::U16), Ok(FfiValue::Uint(65_535)));
        assert_eq!(read_value(ptr + 12, CType::U32), Ok(FfiValue::Uint(0)));
    }

    let layout = ALLOCATIONS.with(|a| a.borrow_mut().remove(&ptr)).unwrap();

    // SAFETY: `ptr` came from `allocate` with `layout`.
    unsafe { alloc::dealloc(ptr as *mut u8, layout) };
}
