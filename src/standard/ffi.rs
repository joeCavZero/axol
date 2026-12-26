//! The `ffi` module: calling C functions in dynamic libraries, with the
//! Rust std only (no `libloading`, no `libffi`).
//!
//! # Limits
//!
//! - 64-bit x86_64 and aarch64, on Linux, macOS and Windows. Elsewhere
//!   `ffi:open` fails with `ffi is not supported on this platform` (the
//!   module still compiles).
//! - Non-variadic C functions with up to 32 parameters: scalars, pointers and
//!   structs by value. No callbacks and no variadic functions (`printf`):
//!   binding a variadic function is undefined behaviour that Axol cannot
//!   detect.
//! - A wrong signature is undefined behaviour and can crash the process.
//!   Axol checks what it can: the Fire types of the arguments, integer
//!   ranges, the number of arguments, null pointers in `read`/`write`,
//!   closed libraries, and that `free` only gets pointers from `alloc`.
//!
//! # Loading
//!
//! `sys` declares the few system functions needed: `dlopen`/`dlsym`/
//! `dlclose`/`dlerror` on Unix, `LoadLibraryW`/`GetProcAddress`/
//! `FreeLibrary` on Windows.
//!
//! # Calling
//!
//! `bind` classifies the signature once: `abi` says in which register or in
//! which bytes of the stack each argument goes, as the C convention of the
//! target does. A call writes its arguments in a block of memory, and `call`
//! moves them there with a small function in assembly.
//!
//! `structs` has the layouts of `ffi:struct`, and turns objects into the bytes
//! of a struct and back.

mod abi;
mod call;
mod structs;

use std::alloc::{self, Layout};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_void};
use std::rc::Rc;

use fire::prelude::*;

use crate::standard::utils::*;

use abi::{AbiType, Class, Convention};
use call::Call;
use structs::{StructLayout, ValueType};

/// Whether `ffi:open` works on this target.
const SUPPORTED: bool = cfg!(all(
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64"),
    any(
        target_os = "linux",
        target_os = "macos",
        target_os = "windows"
    )
));

const MAX_PARAMS: usize = 32;

/// Alignment of every `ffi:alloc` block.
const ALLOC_ALIGN: usize = 16;

// ======================
// C types
// ======================

/// A C type in a signature, named by a string in Fire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CType {
    Void,
    Bool,
    I8,
    I16,
    I32,
    I64,
    Isize,
    U8,
    U16,
    U32,
    U64,
    Usize,
    CLong,
    CULong,
    F32,
    F64,
    Ptr,
    CStr,
}

const TYPES: [(&str, CType); 18] = [
    ("void", CType::Void),
    ("bool", CType::Bool),
    ("i8", CType::I8),
    ("i16", CType::I16),
    ("i32", CType::I32),
    ("i64", CType::I64),
    ("isize", CType::Isize),
    ("u8", CType::U8),
    ("u16", CType::U16),
    ("u32", CType::U32),
    ("u64", CType::U64),
    ("usize", CType::Usize),
    ("c_long", CType::CLong),
    ("c_ulong", CType::CULong),
    ("f32", CType::F32),
    ("f64", CType::F64),
    ("ptr", CType::Ptr),
    ("cstr", CType::CStr),
];

/// `c_long` is 32 bits on Windows and 64 bits on the other targets.
const C_LONG_BITS: u32 = if cfg!(windows) { 32 } else { 64 };

impl CType {
    pub(crate) fn parse(name: &str) -> Result<Self, String> {
        match TYPES.iter().find(|(type_name, _)| *type_name == name) {
            Some((_, ctype)) => Ok(*ctype),

            None => Err(format!(
                "unknown type {name:?} (valid: {})",
                TYPES
                    .iter()
                    .map(|(type_name, _)| *type_name)
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match TYPES.iter().find(|(_, ctype)| *ctype == self) {
            Some((name, _)) => name,
            None => "?",
        }
    }

    /// How the value travels. `void` does not.
    fn class(self) -> Class {
        match self {
            Self::F32 => Class::F32,
            Self::F64 => Class::F64,
            _ => Class::Int,
        }
    }

    /// The size in memory (`void` has none).
    pub(crate) fn size(self) -> Option<usize> {
        match self {
            Self::Void => None,
            Self::Bool | Self::I8 | Self::U8 => Some(1),
            Self::I16 | Self::U16 => Some(2),
            Self::I32 | Self::U32 | Self::F32 => Some(4),
            Self::CLong | Self::CULong => Some(C_LONG_BITS as usize / 8),
            Self::I64 | Self::U64 | Self::F64 => Some(8),
            Self::Isize | Self::Usize | Self::Ptr | Self::CStr => Some(size_of::<usize>()),
        }
    }

    /// The range of a signed integer type, `int` in Fire.
    fn signed_range(self) -> Option<(i64, i64)> {
        match self {
            Self::I8 => Some((i8::MIN.into(), i8::MAX.into())),
            Self::I16 => Some((i16::MIN.into(), i16::MAX.into())),
            Self::I32 => Some((i32::MIN.into(), i32::MAX.into())),
            Self::I64 | Self::Isize => Some((i64::MIN, i64::MAX)),
            Self::CLong if C_LONG_BITS == 32 => Some((i32::MIN.into(), i32::MAX.into())),
            Self::CLong => Some((i64::MIN, i64::MAX)),
            _ => None,
        }
    }

    /// The largest value of an unsigned integer type, `uint` in Fire.
    fn unsigned_max(self) -> Option<u64> {
        match self {
            Self::U16 => Some(u16::MAX.into()),
            Self::U32 => Some(u32::MAX.into()),
            Self::U64 | Self::Usize => Some(u64::MAX),
            Self::CULong if C_LONG_BITS == 32 => Some(u32::MAX.into()),
            Self::CULong => Some(u64::MAX),
            _ => None,
        }
    }
}

/// A value crossing the boundary, independent of Fire.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum FfiValue {
    Nil,
    Bool(bool),
    Int(i64),
    Uint(u64),
    Byte(u8),
    F32(f32),
    F64(f64),
    Str(String),
}

impl FfiValue {
    fn kind(&self) -> &'static str {
        match self {
            Self::Nil => "nil",
            Self::Bool(_) => "bool",
            Self::Int(_) => "int",
            Self::Uint(_) => "uint",
            Self::Byte(_) => "byte",
            Self::F32(_) => "f32",
            Self::F64(_) => "f64",
            Self::Str(_) => "string",
        }
    }
}

/// The Fire type a C type takes, for errors.
fn expected_fire_type(ctype: CType) -> &'static str {
    match ctype {
        CType::Void => "nothing",
        CType::Bool => "bool",
        CType::I8 | CType::I16 | CType::I32 | CType::I64 | CType::Isize | CType::CLong => "int",
        CType::U8 => "byte",
        CType::U16 | CType::U32 | CType::U64 | CType::Usize | CType::CULong | CType::Ptr => "uint",
        CType::F32 => "f32",
        CType::F64 => "f64",
        CType::CStr => "string or nil",
    }
}

/// The bits of `value` as `ctype`: an integer is sign- or zero-extended to
/// all of them, and an `f32` is in the low half. A `cstr` string is copied
/// into a `CString` kept in `keep`, which must live until the result of the
/// call is converted: a `cstr` result may point inside of it.
fn to_bits(ctype: CType, value: &FfiValue, keep: &mut Vec<CString>) -> Result<u64, String> {
    let wrong = || {
        format!(
            "expected {} for {:?}, got {}",
            expected_fire_type(ctype),
            ctype.name(),
            value.kind()
        )
    };

    if let Some((min, max)) = ctype.signed_range() {
        return match value {
            FfiValue::Int(v) if *v >= min && *v <= max => Ok(*v as u64),
            FfiValue::Int(v) => Err(format!(
                "{v} is out of range for {:?} ({min} to {max})",
                ctype.name()
            )),
            _ => Err(wrong()),
        };
    }

    if let Some(max) = ctype.unsigned_max() {
        return match value {
            FfiValue::Uint(v) if *v <= max => Ok(*v),
            FfiValue::Uint(v) => Err(format!(
                "{v} is out of range for {:?} (0 to {max})",
                ctype.name()
            )),
            _ => Err(wrong()),
        };
    }

    match (ctype, value) {
        (CType::Bool, FfiValue::Bool(v)) => Ok(u64::from(*v)),
        (CType::U8, FfiValue::Byte(v)) => Ok(u64::from(*v)),
        (CType::Ptr, FfiValue::Uint(v)) => Ok(*v),
        (CType::F32, FfiValue::F32(v)) => Ok(u64::from(v.to_bits())),
        (CType::F64, FfiValue::F64(v)) => Ok(v.to_bits()),
        (CType::CStr, FfiValue::Nil) => Ok(0),

        (CType::CStr, FfiValue::Str(text)) => match CString::new(text.as_str()) {
            Ok(c_string) => {
                let ptr = c_string.as_ptr() as u64;
                keep.push(c_string);
                Ok(ptr)
            }

            Err(_) => Err("a \"cstr\" string must not contain NUL".to_string()),
        },

        _ => Err(wrong()),
    }
}

/// Copies the C string at `ptr` (`nil` for a null pointer).
///
/// Safety: a non-null `ptr` must point to a NUL-terminated string.
unsafe fn copy_c_string(ptr: usize) -> Result<FfiValue, String> {
    if ptr == 0 {
        return Ok(FfiValue::Nil);
    }

    // SAFETY: the caller guarantees `ptr` is a NUL-terminated string.
    let c_str = unsafe { CStr::from_ptr(ptr as *const std::ffi::c_char) };

    match c_str.to_str() {
        Ok(text) => Ok(FfiValue::Str(text.to_string())),
        Err(_) => Err("the C string is not valid UTF-8".to_string()),
    }
}

/// The value of `ctype` with these bits. The ones over its width are cut: a
/// function may leave anything there.
fn from_bits(ctype: CType, bits: u64) -> Result<FfiValue, String> {
    Ok(match ctype {
        CType::Void => FfiValue::Nil,
        CType::F32 => FfiValue::F32(f32::from_bits(bits as u32)),
        CType::F64 => FfiValue::F64(f64::from_bits(bits)),
        CType::Bool => FfiValue::Bool(bits as u8 != 0),
        CType::I8 => FfiValue::Int(i64::from(bits as u8 as i8)),
        CType::I16 => FfiValue::Int(i64::from(bits as u16 as i16)),
        CType::I32 => FfiValue::Int(i64::from(bits as u32 as i32)),
        CType::CLong if C_LONG_BITS == 32 => FfiValue::Int(i64::from(bits as u32 as i32)),
        CType::I64 | CType::Isize | CType::CLong => FfiValue::Int(bits as i64),
        CType::U8 => FfiValue::Byte(bits as u8),
        CType::U16 => FfiValue::Uint(u64::from(bits as u16)),
        CType::U32 => FfiValue::Uint(u64::from(bits as u32)),
        CType::CULong if C_LONG_BITS == 32 => FfiValue::Uint(u64::from(bits as u32)),
        CType::U64 | CType::Usize | CType::CULong | CType::Ptr => FfiValue::Uint(bits),

        CType::CStr => {
            // SAFETY: the signature declares a `cstr` result, so a non-null
            // result is a NUL-terminated string.
            return unsafe { copy_c_string(bits as usize) };
        }
    })
}

/// The bits of `value` as the number type `ctype`, in the low bytes. Out of
/// range is an error, as in a call. For `bytes`.
pub(crate) fn number_to_bits(ctype: CType, value: &FfiValue) -> Result<u64, String> {
    to_bits(ctype, value, &mut Vec::new())
}

/// The value of the number type `ctype` with these bits: the reverse of
/// `number_to_bits`.
pub(crate) fn number_from_bits(ctype: CType, bits: u64) -> Result<FfiValue, String> {
    from_bits(ctype, bits)
}

/// The type of a parameter.
#[derive(Debug, Clone)]
enum ParamType {
    Value(ValueType),

    /// A pointer to a struct that is copied from an object and back: what
    /// `by_ref()` gives.
    Reference(Rc<StructLayout>),
}

/// A checked signature, ready to be called.
#[derive(Debug)]
struct Signature {
    params: Vec<ParamType>,
    result: ValueType,
    call: Call,
}

impl Signature {
    fn new(params: Vec<ParamType>, result: ValueType) -> Result<Self, String> {
        if params.len() > MAX_PARAMS {
            return Err(format!(
                "supports at most {MAX_PARAMS} parameters, got {}",
                params.len()
            ));
        }

        let mut abi = Vec::with_capacity(params.len());
        let mut references = 0;

        for param in &params {
            abi.push(match param {
                ParamType::Value(value) => match value.abi() {
                    Some(abi) => abi,
                    None => return Err("\"void\" is only valid as the result type".to_string()),
                },

                ParamType::Reference(layout) => {
                    references += reference_size(layout);

                    AbiType::Scalar {
                        class: Class::Int,
                        size: size_of::<usize>(),
                    }
                }
            });
        }

        match Call::new(Convention::HOST, &abi, result.abi().as_ref(), references) {
            Ok(call) => Ok(Self {
                params,
                result,
                call,
            }),

            Err(problem) => Err(problem),
        }
    }

    fn check_count(&self, got: usize) -> Result<(), String> {
        let expected = self.params.len();

        if got == expected {
            return Ok(());
        }

        Err(format!(
            "expected {expected} {}, got {got}",
            if expected == 1 {
                "argument"
            } else {
                "arguments"
            }
        ))
    }

    /// Calls the function at `address` with the arguments of `ctx`.
    ///
    /// Safety: `address` must be a C function with exactly this signature.
    unsafe fn call(
        &self,
        ctx: &mut FireNativeFunctionCallContext,
        symbol: &str,
        address: *const c_void,
    ) -> Result<FireBindedCell, FireError> {
        match self.check_count(ctx.args_len()) {
            Ok(()) => {}
            Err(problem) => return Err(fail(format!("{symbol}() {problem}"))),
        }

        let frame = self.call.frame();
        let mut keep = Vec::new();
        let mut reference = self.call.extra(&frame);

        for (index, param) in self.params.iter().enumerate() {
            let cell = arg(ctx, index);
            let to = self.call.arg(&frame, index);

            // SAFETY: the frame has room for each argument, 8 bytes for a
            // scalar, and for each struct passed by reference.
            let written = unsafe {
                match param {
                    ParamType::Value(ValueType::Scalar(ctype)) => cell_to_ffi(ctx, &cell)
                        .and_then(|value| to_bits(*ctype, &value, &mut keep))
                        .map(|bits| to.cast::<u64>().write(bits)),

                    ParamType::Value(ValueType::Struct(layout)) => {
                        structs::write_object(ctx, layout, &cell, to, false)
                    }

                    // Its 8 bytes are zero already.
                    ParamType::Reference(_) if matches!(cell, FireCell::Nil) => Ok(()),

                    ParamType::Reference(layout) => {
                        to.cast::<u64>().write(reference as u64);
                        structs::write_object(ctx, layout, &cell, reference, true)
                    }
                }
            };

            match written {
                Ok(()) => {}
                Err(problem) => {
                    return Err(fail(format!(
                        "{symbol}() argument {}: {problem}",
                        index + 1
                    )));
                }
            }

            if let ParamType::Reference(layout) = param {
                reference = reference.wrapping_add(reference_size(layout));
            }
        }

        // SAFETY: the caller guarantees that the function has this signature,
        // and every argument was written. The strings in `keep` outlive the
        // call and the conversion of its result.
        unsafe { self.call.run(address, &frame) };

        let mut reference = self.call.extra(&frame);

        for (index, param) in self.params.iter().enumerate() {
            let ParamType::Reference(layout) = param else {
                continue;
            };

            let cell = arg(ctx, index);

            if !matches!(cell, FireCell::Nil) {
                // SAFETY: the struct written there before the call.
                match unsafe { structs::update_object(ctx, layout, &cell, reference) } {
                    Ok(()) => {}
                    Err(e) => return Err(e),
                }
            }

            reference = reference.wrapping_add(reference_size(layout));
        }

        let from = self.call.result(&frame);

        // SAFETY: the call left its result there: the struct, or the 8 bytes
        // of a register. A `cstr` may point inside an argument, and both `keep`
        // and `frame` are still alive.
        let result = unsafe {
            match &self.result {
                ValueType::Struct(layout) => structs::read_object(ctx, layout, from),

                ValueType::Scalar(CType::Void) => nil(),

                ValueType::Scalar(ctype) => match from_bits(*ctype, from.cast::<u64>().read()) {
                    Ok(value) => Ok(ffi_to_cell(ctx, value)),
                    Err(problem) => Err(fail(format!("{symbol}() {problem}"))),
                },
            }
        };

        // Only now: see `to_bits`.
        drop(keep);

        result
    }
}

/// The room of a struct passed by reference: the next one stays aligned.
fn reference_size(layout: &StructLayout) -> usize {
    layout.size.next_multiple_of(ALLOC_ALIGN)
}

// ======================
// Loading libraries
// ======================

#[cfg(unix)]
mod sys {
    use std::ffi::{CStr, CString, c_char, c_int, c_void};

    /// `RTLD_NOW` is 2 on Linux and on macOS.
    const RTLD_NOW: c_int = 2;

    unsafe extern "C" {
        fn dlopen(filename: *const c_char, flag: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
        fn dlclose(handle: *mut c_void) -> c_int;
        fn dlerror() -> *const c_char;
    }

    fn last_error() -> String {
        // SAFETY: `dlerror` returns null or a NUL-terminated message that
        // stays valid until the next `dl*` call on this thread; it is copied
        // right away.
        unsafe {
            let message = dlerror();

            if message.is_null() {
                "unknown error".to_string()
            } else {
                CStr::from_ptr(message).to_string_lossy().into_owned()
            }
        }
    }

    pub fn open(path: &str) -> Result<*mut c_void, String> {
        let c_path = match CString::new(path) {
            Ok(c_path) => c_path,
            Err(_) => return Err("the path contains NUL".to_string()),
        };

        // SAFETY: `c_path` is a valid C string. Loading a library runs its
        // initializers: the program chose to trust it.
        let handle = unsafe { dlopen(c_path.as_ptr(), RTLD_NOW) };

        if handle.is_null() {
            Err(last_error())
        } else {
            Ok(handle)
        }
    }

    pub fn symbol(handle: *mut c_void, name: &str) -> Result<*const c_void, String> {
        let c_name = match CString::new(name) {
            Ok(c_name) => c_name,
            Err(_) => return Err("the name contains NUL".to_string()),
        };

        // SAFETY: `handle` came from `dlopen` and is still open (the
        // registry removes it on close); `c_name` is a valid C string.
        let address = unsafe {
            dlerror();
            dlsym(handle, c_name.as_ptr())
        };

        if address.is_null() {
            Err(last_error())
        } else {
            Ok(address as *const c_void)
        }
    }

    pub fn close(handle: *mut c_void) {
        // SAFETY: `handle` came from `dlopen` and is closed only once (the
        // registry hands it out once).
        unsafe {
            dlclose(handle);
        }
    }
}

#[cfg(windows)]
mod sys {
    use std::ffi::{CString, OsStr, c_char, c_void};
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryW(name: *const u16) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
        fn FreeLibrary(module: *mut c_void) -> i32;
    }

    pub fn open(path: &str) -> Result<*mut c_void, String> {
        let wide: Vec<u16> = OsStr::new(path)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();

        if wide[..wide.len() - 1].contains(&0) {
            return Err("the path contains NUL".to_string());
        }

        // SAFETY: `wide` is a NUL-terminated UTF-16 string. Loading a
        // library runs its initializers: the program chose to trust it.
        let handle = unsafe { LoadLibraryW(wide.as_ptr()) };

        if handle.is_null() {
            Err(std::io::Error::last_os_error().to_string())
        } else {
            Ok(handle)
        }
    }

    pub fn symbol(handle: *mut c_void, name: &str) -> Result<*const c_void, String> {
        let c_name = match CString::new(name) {
            Ok(c_name) => c_name,
            Err(_) => return Err("the name contains NUL".to_string()),
        };

        // SAFETY: `handle` came from `LoadLibraryW` and is still open;
        // `c_name` is a valid C string.
        let address = unsafe { GetProcAddress(handle, c_name.as_ptr()) };

        if address.is_null() {
            Err(std::io::Error::last_os_error().to_string())
        } else {
            Ok(address as *const c_void)
        }
    }

    pub fn close(handle: *mut c_void) {
        // SAFETY: `handle` came from `LoadLibraryW` and is freed only once.
        unsafe {
            FreeLibrary(handle);
        }
    }
}

#[cfg(not(any(unix, windows)))]
mod sys {
    use std::ffi::c_void;

    pub fn open(_path: &str) -> Result<*mut c_void, String> {
        Err("ffi is not supported on this platform".to_string())
    }

    pub fn symbol(_handle: *mut c_void, _name: &str) -> Result<*const c_void, String> {
        Err("ffi is not supported on this platform".to_string())
    }

    pub fn close(_handle: *mut c_void) {}
}

/// An open library.
struct Library {
    handle: *mut c_void,
    path: String,
}

impl Drop for Library {
    fn drop(&mut self) {
        sys::close(self.handle);
    }
}

thread_local! {
    static LIBRARIES: AxolHandles<Library> = AxolHandles::new("library");

    /// Blocks from `alloc` and `cstring`, by address, with their layout.
    static ALLOCATIONS: RefCell<HashMap<usize, Layout>> = RefCell::new(HashMap::new());
}

// ======================
// Module
// ======================

#[derive(Clone, Copy)]
struct Types {
    library: FireHeapPtr,
    structure: FireHeapPtr,
    reference: FireHeapPtr,
}

/// A function that needs the types of the module.
type TypedFunction =
    fn(&mut FireNativeFunctionCallContext, Types) -> Result<FireBindedCell, FireError>;

pub fn setup(fire: &mut FireEnv) -> Result<FireUnit, FireError> {
    let mut module = FireUnit::library();

    let types = Types {
        library: new_type(fire, &mut module, "Library", &[ID_FIELD]),
        structure: new_type(fire, &mut module, "Struct", &[ID_FIELD]),
        reference: new_type(fire, &mut module, "StructRef", &[ID_FIELD]),
    };

    match register_constant(
        fire,
        &mut module,
        "null",
        FireValue::Cell(FireCell::Uint(0)),
    ) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let functions: [(&str, AxolNativeFunction); 7] = [
        ("library_name", library_name),
        ("alloc", alloc_block),
        ("free", free),
        ("cstring", cstring),
        ("read_cstring", read_cstring),
        ("read_bytes", read_bytes),
        ("write_bytes", write_bytes),
    ];

    match register_functions(fire, &mut module, &functions) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let functions: [(&str, TypedFunction); 5] = [
        ("open", open),
        ("struct", structs::new_struct),
        ("sizeof", sizeof),
        ("read", read),
        ("write", write),
    ];

    for (name, function) in functions {
        match module.register_immutable_native_function(fire, name, move |ctx| function(ctx, types))
        {
            Ok(()) => {}
            Err(e) => return Err(e),
        }
    }

    let methods: [(FireHeapPtr, &str, TypedFunction); 7] = [
        (types.library, "bind", library_bind),
        (types.library, "has", library_has),
        (types.library, "path", library_path),
        (types.library, "close", library_close),
        (types.structure, "size", structs::struct_size),
        (types.structure, "offset", structs::struct_offset),
        (types.structure, "by_ref", structs::struct_by_ref),
    ];

    for (type_ptr, name, method) in methods {
        add_method(fire, type_ptr, name, move |ctx| method(ctx, types));
    }

    Ok(module)
}

/// Leaves the libraries a program did not close to the system, which unloads
/// them with the process. One may still have a thread running, and unloading it
/// here, or in the destructor of `LIBRARIES`, would take the code from under it.
pub fn forget_libraries() {
    LIBRARIES.with(AxolHandles::forget_all);
}

/// `ffi:open(path)`: a `ffi:Library`.
fn open(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "ffi:open";

    match expect_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let path = match arg_string(ctx, name, 0) {
        Ok(path) => path,
        Err(e) => return Err(e),
    };

    if !SUPPORTED {
        return Err(fail(format!(
            "{name}() ffi is not supported on this platform"
        )));
    }

    let handle = match sys::open(&path) {
        Ok(handle) => handle,
        Err(problem) => return Err(fail(format!("{name}() failed to open '{path}': {problem}"))),
    };

    let id = LIBRARIES.with(|libraries| libraries.insert(Library { handle, path }));

    new_handle_object(ctx, types.library, id, vec![])
}

/// `ffi:library_name(name)`: `"libname.so"`, `"libname.dylib"` or
/// `"name.dll"`, depending on the system.
fn library_name(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "ffi:library_name";

    match expect_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let base = match arg_string(ctx, name, 0) {
        Ok(base) => base,
        Err(e) => return Err(e),
    };

    let file = if cfg!(target_os = "windows") {
        format!("{base}.dll")
    } else if cfg!(target_os = "macos") {
        format!("lib{base}.dylib")
    } else {
        format!("lib{base}.so")
    };

    Ok(string_cell(ctx, file))
}

/// The type that `cell` names: a string, a `ffi:Struct` or what its `by_ref()`
/// gives.
fn param_type(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
    cell: &FireCell,
) -> Result<ParamType, String> {
    if let Some(name) = string_of(ctx, cell) {
        return CType::parse(&name).map(|ctype| ParamType::Value(ValueType::Scalar(ctype)));
    }

    let of = object_field(ctx, cell, TYPE_FIELD);

    let layout = match object_field(ctx, cell, ID_FIELD) {
        Some(FireCell::Int(id)) if id >= 0 => structs::layout_of(id as u64),
        _ => None,
    };

    match (of, layout) {
        (Some(FireCell::Reference(ptr)), Some(layout)) if ptr == types.structure => {
            Ok(ParamType::Value(ValueType::Struct(layout)))
        }

        (Some(FireCell::Reference(ptr)), Some(layout)) if ptr == types.reference => {
            Ok(ParamType::Reference(layout))
        }

        _ => Err(format!(
            "expected a type (a string or a ffi:Struct), got {}",
            kind_name(ctx, cell)
        )),
    }
}

/// The type of a value in argument `index`.
fn arg_value_type(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
    name: &str,
    index: usize,
) -> Result<ValueType, FireError> {
    let cell = arg(ctx, index);

    match param_type(ctx, types, &cell) {
        Ok(ParamType::Value(value)) => Ok(value),

        Ok(ParamType::Reference(_)) => Err(fail(format!(
            "{name}() a by_ref() type is only for the parameters of bind"
        ))),

        Err(problem) => Err(fail(format!("{name}() {problem}"))),
    }
}

/// `ffi:sizeof(type)`: the size of a C type in bytes.
fn sizeof(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "ffi:sizeof";

    match expect_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let size = match arg_value_type(ctx, types, name, 0) {
        Ok(ValueType::Scalar(ctype)) => ctype.size(),
        Ok(ValueType::Struct(layout)) => Some(layout.size),
        Err(e) => return Err(e),
    };

    match size {
        Some(size) => Ok(int_cell(usize_to_int(size))),
        None => Err(fail(format!("{name}() \"void\" has no size"))),
    }
}

// ======================
// Memory
// ======================

/// A pointer argument (`uint`).
fn arg_ptr(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    index: usize,
) -> Result<usize, FireError> {
    match arg(ctx, index) {
        FireCell::Uint(ptr) => Ok(ptr),
        _ => Err(arg_error(ctx, name, index, "a pointer (uint)")),
    }
}

/// A non-null pointer argument plus the optional offset argument after it.
fn arg_address(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    offset_index: usize,
) -> Result<usize, FireError> {
    let ptr = match arg_ptr(ctx, name, 0) {
        Ok(ptr) => ptr,
        Err(e) => return Err(e),
    };

    if ptr == 0 {
        return Err(fail(format!("{name}() got a null pointer")));
    }

    let offset = if ctx.args_len() > offset_index {
        match arg_non_negative_int(ctx, name, offset_index) {
            Ok(offset) => offset,
            Err(e) => return Err(e),
        }
    } else {
        0
    };

    match ptr.checked_add(offset) {
        Some(address) => Ok(address),
        None => Err(fail(format!("{name}() pointer + offset overflows"))),
    }
}

fn allocate(size: usize) -> Result<usize, String> {
    let layout = match Layout::from_size_align(size, ALLOC_ALIGN) {
        Ok(layout) => layout,
        Err(_) => return Err(format!("cannot allocate {size} bytes")),
    };

    // SAFETY: `layout` has a non-zero size (checked by the callers).
    let ptr = unsafe { alloc::alloc_zeroed(layout) };

    if ptr.is_null() {
        return Err(format!("out of memory allocating {size} bytes"));
    }

    ALLOCATIONS.with(|allocations| allocations.borrow_mut().insert(ptr as usize, layout));

    Ok(ptr as usize)
}

/// `ffi:alloc(size)`: a pointer to `size` zeroed bytes, aligned to 16.
/// Release it with `ffi:free`.
fn alloc_block(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "ffi:alloc";

    match expect_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let size = match arg_non_negative_int(ctx, name, 0) {
        Ok(0) => return Err(fail(format!("{name}() size must be greater than 0"))),
        Ok(size) => size,
        Err(e) => return Err(e),
    };

    match allocate(size) {
        Ok(ptr) => Ok(uint_cell(ptr)),
        Err(problem) => Err(fail(format!("{name}() {problem}"))),
    }
}

/// `ffi:free(ptr)`: releases a block from `alloc` or `cstring`. Any other
/// pointer, or a block already freed, is an error (never undefined
/// behaviour).
fn free(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "ffi:free";

    match expect_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let ptr = match arg_ptr(ctx, name, 0) {
        Ok(ptr) => ptr,
        Err(e) => return Err(e),
    };

    let layout = ALLOCATIONS.with(|allocations| allocations.borrow_mut().remove(&ptr));

    match layout {
        Some(layout) => {
            // SAFETY: `ptr` was allocated by `allocate` with `layout` and is
            // removed from the registry, so it is freed once.
            unsafe { alloc::dealloc(ptr as *mut u8, layout) };

            nil()
        }

        None => Err(fail(format!(
            "{name}() 0x{ptr:x} was not allocated by ffi:alloc or ffi:cstring, or was already freed"
        ))),
    }
}

/// `ffi:cstring(s)`: a NUL-terminated copy of `s`; release it with
/// `ffi:free`.
fn cstring(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "ffi:cstring";

    match expect_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let text = match arg_string(ctx, name, 0) {
        Ok(text) => text,
        Err(e) => return Err(e),
    };

    if text.contains('\0') {
        return Err(fail(format!("{name}() the string must not contain NUL")));
    }

    let ptr = match allocate(text.len() + 1) {
        Ok(ptr) => ptr,
        Err(problem) => return Err(fail(format!("{name}() {problem}"))),
    };

    // SAFETY: the block has `len + 1` zeroed bytes, so the copy fits and
    // the last byte stays NUL.
    unsafe {
        std::ptr::copy_nonoverlapping(text.as_ptr(), ptr as *mut u8, text.len());
    }

    Ok(uint_cell(ptr))
}

/// `ffi:read_cstring(ptr)`: the string at `ptr`, or `nil` for a null
/// pointer. Text that is not UTF-8 is an error.
fn read_cstring(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "ffi:read_cstring";

    match expect_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let ptr = match arg_ptr(ctx, name, 0) {
        Ok(ptr) => ptr,
        Err(e) => return Err(e),
    };

    // SAFETY: the program guarantees that a non-null `ptr` points to a
    // NUL-terminated string.
    match unsafe { copy_c_string(ptr) } {
        Ok(value) => Ok(ffi_to_cell(ctx, value)),
        Err(problem) => Err(fail(format!("{name}() {problem}"))),
    }
}

/// Reads a `ctype` at `address`.
///
/// Safety: `address` must point to readable memory holding a `ctype`.
unsafe fn read_value(address: usize, ctype: CType) -> Result<FfiValue, String> {
    // SAFETY: the caller guarantees `address` holds a readable `ctype`;
    // `read_unaligned` accepts any alignment.
    unsafe {
        let ptr = address as *const u8;

        let bits: u64 = match ctype.size() {
            Some(1) => u64::from(std::ptr::read_unaligned(ptr)),
            Some(2) => u64::from(std::ptr::read_unaligned(ptr as *const u16)),
            Some(4) => u64::from(std::ptr::read_unaligned(ptr as *const u32)),
            Some(8) => std::ptr::read_unaligned(ptr as *const u64),
            _ => return Err("\"void\" cannot be read".to_string()),
        };

        from_bits(ctype, bits)
    }
}

/// Writes `value` as a `ctype` at `address`.
///
/// Safety: `address` must point to writable memory with room for a `ctype`.
unsafe fn write_value(address: usize, ctype: CType, value: &FfiValue) -> Result<(), String> {
    if ctype == CType::CStr {
        return Err(
            "a \"cstr\" cannot be written: make one with ffi:cstring(s) and write it as \"ptr\""
                .to_string(),
        );
    }

    let bits = match to_bits(ctype, value, &mut Vec::new()) {
        Ok(bits) => bits,
        Err(problem) => return Err(problem),
    };

    // SAFETY: the caller guarantees room for a `ctype` at `address`;
    // `write_unaligned` accepts any alignment.
    unsafe {
        let ptr = address as *mut u8;

        match ctype.size() {
            Some(1) => std::ptr::write_unaligned(ptr, bits as u8),
            Some(2) => std::ptr::write_unaligned(ptr as *mut u16, bits as u16),
            Some(4) => std::ptr::write_unaligned(ptr as *mut u32, bits as u32),
            Some(8) => std::ptr::write_unaligned(ptr as *mut u64, bits),
            _ => return Err("\"void\" cannot be written".to_string()),
        }
    }

    Ok(())
}

/// `ffi:read(ptr, type, offset?)`: the `type` value at `ptr + offset`.
fn read(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "ffi:read";

    match expect_args_range(ctx, name, 2, 3) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let address = match arg_address(ctx, name, 2) {
        Ok(address) => address,
        Err(e) => return Err(e),
    };

    let value_type = match arg_value_type(ctx, types, name, 1) {
        Ok(value_type) => value_type,
        Err(e) => return Err(e),
    };

    // SAFETY: the program guarantees that `address` holds a readable value
    // of the type; Axol only checked that it is not null.
    unsafe {
        match &value_type {
            ValueType::Struct(layout) => structs::read_object(ctx, layout, address as *const u8),

            ValueType::Scalar(ctype) => match read_value(address, *ctype) {
                Ok(value) => Ok(ffi_to_cell(ctx, value)),
                Err(problem) => Err(fail(format!("{name}() {problem}"))),
            },
        }
    }
}

/// `ffi:write(ptr, type, value, offset?)`: writes `value` as `type` at
/// `ptr + offset`.
fn write(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "ffi:write";

    match expect_args_range(ctx, name, 3, 4) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let address = match arg_address(ctx, name, 3) {
        Ok(address) => address,
        Err(e) => return Err(e),
    };

    let value_type = match arg_value_type(ctx, types, name, 1) {
        Ok(value_type) => value_type,
        Err(e) => return Err(e),
    };

    let cell = arg(ctx, 2);

    let written = match &value_type {
        ValueType::Struct(layout) => write_struct(ctx, layout, &cell, address),

        // SAFETY: the program guarantees room for a `ctype` at `address`;
        // Axol only checked that it is not null.
        ValueType::Scalar(ctype) => cell_to_ffi(ctx, &cell)
            .and_then(|value| unsafe { write_value(address, *ctype, &value) }),
    };

    match written {
        Ok(()) => nil(),
        Err(problem) => Err(fail(format!("{name}() {problem}"))),
    }
}

/// Writes the object `cell` as a struct at `address`, where the program
/// guarantees room for it. An error writes nothing.
fn write_struct(
    ctx: &FireNativeFunctionCallContext,
    layout: &StructLayout,
    cell: &FireCell,
    address: usize,
) -> Result<(), String> {
    let mut bytes = vec![0u8; layout.size];

    // SAFETY: `bytes` has the size of the struct, and so does the memory at
    // `address`, as the program guarantees.
    unsafe {
        match structs::write_object(ctx, layout, cell, bytes.as_mut_ptr(), false) {
            Ok(()) => {
                (address as *mut u8).copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
                Ok(())
            }

            Err(problem) => Err(problem),
        }
    }
}

/// `ffi:read_bytes(ptr, n)`: `n` bytes at `ptr`.
fn read_bytes(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "ffi:read_bytes";

    match expect_args(ctx, name, 2) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let ptr = match arg_ptr(ctx, name, 0) {
        Ok(0) => return Err(fail(format!("{name}() got a null pointer"))),
        Ok(ptr) => ptr,
        Err(e) => return Err(e),
    };

    let n = match arg_non_negative_int(ctx, name, 1) {
        Ok(n) => n,
        Err(e) => return Err(e),
    };

    // SAFETY: the program guarantees `n` readable bytes at `ptr`; Axol only
    // checked that it is not null.
    let bytes = unsafe { std::slice::from_raw_parts(ptr as *const u8, n) }.to_vec();

    Ok(bytes_cell(ctx, &bytes))
}

/// `ffi:write_bytes(ptr, v)`: copies the bytes of `v` to `ptr`.
fn write_bytes(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "ffi:write_bytes";

    match expect_args(ctx, name, 2) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let ptr = match arg_ptr(ctx, name, 0) {
        Ok(0) => return Err(fail(format!("{name}() got a null pointer"))),
        Ok(ptr) => ptr,
        Err(e) => return Err(e),
    };

    let bytes = match arg_bytes(ctx, name, 1) {
        Ok(bytes) => bytes,
        Err(e) => return Err(e),
    };

    // SAFETY: the program guarantees room for the bytes at `ptr`; Axol only
    // checked that it is not null.
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr as *mut u8, bytes.len());
    }

    nil()
}

// ======================
// Fire values
// ======================

pub(crate) fn cell_to_ffi(
    ctx: &FireNativeFunctionCallContext,
    cell: &FireCell,
) -> Result<FfiValue, String> {
    match deref_cell(ctx, cell) {
        FireCell::Nil => Ok(FfiValue::Nil),
        FireCell::Bool(v) => Ok(FfiValue::Bool(v)),
        FireCell::Int(v) => Ok(FfiValue::Int(v as i64)),
        FireCell::Uint(v) => Ok(FfiValue::Uint(v as u64)),
        FireCell::Byte(v) => Ok(FfiValue::Byte(v)),
        FireCell::Float32(v) => Ok(FfiValue::F32(v)),
        FireCell::Float64(v) => Ok(FfiValue::F64(v)),

        other => match string_of(ctx, &other) {
            Some(text) => Ok(FfiValue::Str(text)),
            None => Err(format!("cannot pass a {} to C", kind_name(ctx, &other))),
        },
    }
}

pub(crate) fn ffi_to_cell(
    ctx: &mut FireNativeFunctionCallContext,
    value: FfiValue,
) -> FireBindedCell {
    match value {
        FfiValue::Nil => nil_cell(),
        FfiValue::Bool(v) => bool_cell(v),
        FfiValue::Int(v) => int_cell(v as isize),
        FfiValue::Uint(v) => uint_cell(v as usize),
        FfiValue::Byte(v) => byte_cell(v),
        FfiValue::F32(v) => f32_cell(v),
        FfiValue::F64(v) => f64_cell(v),
        FfiValue::Str(text) => string_cell(ctx, text),
    }
}

// ======================
// ffi:Library methods
// ======================

fn library_id(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
    name: &str,
    arity: usize,
) -> Result<u64, FireError> {
    match expect_method_args(ctx, name, arity) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    receiver_handle_id(ctx, name, "ffi:Library", types.library)
}

/// `lib.bind(name, params, result)`: a Fire function that calls the C
/// function `name`. `params` is a vec of types and `result` a type.
fn library_bind(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "ffi:Library.bind";

    let id = match library_id(ctx, types, name, 3) {
        Ok(id) => id,
        Err(e) => return Err(e),
    };

    let symbol = match arg_string(ctx, name, 1) {
        Ok(symbol) => symbol,
        Err(e) => return Err(e),
    };

    let items = match arg_vec(ctx, name, 2) {
        Ok(items) => items,
        Err(_) => return Err(arg_error(ctx, name, 2, "a vec of types")),
    };

    let mut params = Vec::with_capacity(items.len());

    for item in &items {
        match param_type(ctx, types, item.value()) {
            Ok(param) => params.push(param),
            Err(problem) => return Err(fail(format!("{name}() '{symbol}': {problem}"))),
        }
    }

    let result = match arg_value_type(ctx, types, name, 3) {
        Ok(result) => result,
        Err(e) => return Err(e),
    };

    let signature = match Signature::new(params, result) {
        Ok(signature) => signature,
        Err(problem) => return Err(fail(format!("{name}() '{symbol}': {problem}"))),
    };

    let found = LIBRARIES.with(|libraries| {
        libraries.with(id, name, |library| {
            match sys::symbol(library.handle, &symbol) {
                Ok(address) => Ok((address as usize, library.path.clone())),

                Err(problem) => Err(fail(format!(
                    "{name}() symbol '{symbol}' not found in '{}': {problem}",
                    library.path
                ))),
            }
        })
    });

    let (address, path) = match found {
        Ok(found) => found,
        Err(e) => return Err(e),
    };

    let function = FireFunction::new_native(move |ctx| {
        call_bound(ctx, id, &path, &symbol, address, &signature)
    });

    let ptr = ctx.create_box(FireBox::Function(function));

    Ok(FireBinded::Mutable(FireCell::Reference(ptr)))
}

/// A call to a bound C function.
fn call_bound(
    ctx: &mut FireNativeFunctionCallContext,
    library_id: u64,
    path: &str,
    symbol: &str,
    address: usize,
    signature: &Signature,
) -> Result<FireBindedCell, FireError> {
    if !LIBRARIES.with(|libraries| libraries.is_open(library_id)) {
        return Err(fail(format!(
            "ffi: library '{path}' is closed (calling '{symbol}')"
        )));
    }

    // SAFETY: `address` is the symbol `bind` found in a library that is
    // still open, and the program declared its signature. A wrong
    // declaration is the program's undefined behaviour (see the module
    // documentation).
    unsafe { signature.call(ctx, symbol, address as *const c_void) }
}

/// `lib.has(name)`: whether the library exports `name`.
fn library_has(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "ffi:Library.has";

    let id = match library_id(ctx, types, name, 1) {
        Ok(id) => id,
        Err(e) => return Err(e),
    };

    let symbol = match arg_string(ctx, name, 1) {
        Ok(symbol) => symbol,
        Err(e) => return Err(e),
    };

    match LIBRARIES.with(|libraries| {
        libraries.with(id, name, |library| {
            Ok(sys::symbol(library.handle, &symbol).is_ok())
        })
    }) {
        Ok(found) => Ok(bool_cell(found)),
        Err(e) => Err(e),
    }
}

/// `lib.path()`: the path it was opened with.
fn library_path(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "ffi:Library.path";

    let id = match library_id(ctx, types, name, 0) {
        Ok(id) => id,
        Err(e) => return Err(e),
    };

    match LIBRARIES.with(|libraries| libraries.with(id, name, |library| Ok(library.path.clone()))) {
        Ok(path) => Ok(string_cell(ctx, path)),
        Err(e) => Err(e),
    }
}

/// `lib.close()`: unloads the library; its bound functions fail
/// afterwards. Closing twice does nothing.
fn library_close(
    ctx: &mut FireNativeFunctionCallContext,
    types: Types,
) -> Result<FireBindedCell, FireError> {
    let name = "ffi:Library.close";

    match library_id(ctx, types, name, 0) {
        Ok(id) => {
            // Dropping the `Library` unloads it.
            LIBRARIES.with(|libraries| drop(libraries.close(id)));
            nil()
        }

        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests;
