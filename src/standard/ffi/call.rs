//! Calling a C function whose signature is only known at run time.
//!
//! `Call` lays out the memory of a call, once per signature. For each call, a
//! `Frame` gets the bytes of the arguments, and `Call::run` moves them to the
//! places of the `Plan`: a `Registers` block and the words of the stack. A
//! small function in assembly, one per convention, loads all of it, calls the
//! function and stores the registers of the result.

use std::ffi::c_void;

use super::abi::*;

/// What the assembly loads before the call and stores after it.
#[repr(C)]
struct Registers {
    function: *const c_void,

    /// The words of the stack, from the lowest address.
    stack: *const u64,

    /// How many. Always even, which keeps the stack aligned to 16.
    stack_words: usize,

    /// How many float registers have arguments, for `al` in System V.
    floats_used: usize,

    /// The integer registers. After the call, the first two are the result.
    ints: [u64; INDIRECT_RESULT + 1],

    /// The float registers. After the call, the first four are the result.
    floats: [u64; 8],
}

/// A directive of assembly only for Windows, about unwinding the stack.
/// Graphics drivers use exceptions inside, and those walk every caller.
#[cfg(windows)]
macro_rules! seh {
    ($directive:literal) => {
        $directive
    };
}

#[cfg(not(windows))]
macro_rules! seh {
    ($directive:literal) => {
        ""
    };
}

/// The same for the other systems, where debuggers read it.
#[cfg(not(windows))]
macro_rules! cfi {
    ($directive:literal) => {
        $directive
    };
}

#[cfg(windows)]
macro_rules! cfi {
    ($directive:literal) => {
        ""
    };
}

/// The start of the function `this`.
#[cfg(windows)]
macro_rules! start {
    () => {
        ".seh_proc {this}"
    };
}

// Every operand has to be used.
#[cfg(not(windows))]
macro_rules! start {
    () => {
        ".cfi_startproc /* {this} */"
    };
}

/// Calls `registers.function` as the System V convention of x86_64 says.
///
/// Safety: the block must hold what the function expects.
#[cfg(all(target_arch = "x86_64", any(not(windows), test)))]
#[unsafe(naked)]
unsafe extern "sysv64" fn call_system_v(registers: *mut Registers) {
    std::arch::naked_asm!(
        start!(),
        "push rbp",
        seh!(".seh_pushreg rbp"),
        cfi!(".cfi_def_cfa_offset 16"),
        cfi!(".cfi_offset rbp, -16"),
        "push rbx",
        seh!(".seh_pushreg rbx"),
        "sub rsp, 8",
        seh!(".seh_stackalloc 8"),
        "mov rbp, rsp",
        seh!(".seh_setframe rbp, 0"),
        seh!(".seh_endprologue"),
        cfi!(".cfi_def_cfa rbp, 32"),
        cfi!(".cfi_offset rbx, -24"),
        "mov rbx, rdi",
        // From the last word to the first, so the pages of the stack are
        // touched in order.
        "mov rcx, [rbx + {stack_words}]",
        "mov rsi, [rbx + {stack}]",
        "2:",
        "test rcx, rcx",
        "jz 3f",
        "push qword ptr [rsi + rcx * 8 - 8]",
        "dec rcx",
        "jmp 2b",
        "3:",
        "movsd xmm0, qword ptr [rbx + {floats}]",
        "movsd xmm1, qword ptr [rbx + {floats} + 8]",
        "movsd xmm2, qword ptr [rbx + {floats} + 16]",
        "movsd xmm3, qword ptr [rbx + {floats} + 24]",
        "movsd xmm4, qword ptr [rbx + {floats} + 32]",
        "movsd xmm5, qword ptr [rbx + {floats} + 40]",
        "movsd xmm6, qword ptr [rbx + {floats} + 48]",
        "movsd xmm7, qword ptr [rbx + {floats} + 56]",
        "mov rdi, [rbx + {ints}]",
        "mov rsi, [rbx + {ints} + 8]",
        "mov rdx, [rbx + {ints} + 16]",
        "mov rcx, [rbx + {ints} + 24]",
        "mov r8, [rbx + {ints} + 32]",
        "mov r9, [rbx + {ints} + 40]",
        "mov rax, [rbx + {floats_used}]",
        "call qword ptr [rbx + {function}]",
        "mov [rbx + {ints}], rax",
        "mov [rbx + {ints} + 8], rdx",
        "movsd qword ptr [rbx + {floats}], xmm0",
        "movsd qword ptr [rbx + {floats} + 8], xmm1",
        "lea rsp, [rbp + 8]",
        "pop rbx",
        "pop rbp",
        cfi!(".cfi_def_cfa rsp, 8"),
        "ret",
        cfi!(".cfi_endproc"),
        seh!(".seh_endproc"),
        this = sym call_system_v,
        function = const std::mem::offset_of!(Registers, function),
        stack = const std::mem::offset_of!(Registers, stack),
        stack_words = const std::mem::offset_of!(Registers, stack_words),
        floats_used = const std::mem::offset_of!(Registers, floats_used),
        ints = const std::mem::offset_of!(Registers, ints),
        floats = const std::mem::offset_of!(Registers, floats),
    )
}

/// The same for the convention of x86_64 Windows, whose first 4 words of the
/// stack are the shadow space.
///
/// Safety: the block must hold what the function expects.
#[cfg(all(target_arch = "x86_64", any(windows, test)))]
#[unsafe(naked)]
unsafe extern "win64" fn call_windows(registers: *mut Registers) {
    std::arch::naked_asm!(
        start!(),
        "push rbp",
        seh!(".seh_pushreg rbp"),
        cfi!(".cfi_def_cfa_offset 16"),
        cfi!(".cfi_offset rbp, -16"),
        "push rbx",
        seh!(".seh_pushreg rbx"),
        "sub rsp, 8",
        seh!(".seh_stackalloc 8"),
        "mov rbp, rsp",
        seh!(".seh_setframe rbp, 0"),
        seh!(".seh_endprologue"),
        cfi!(".cfi_def_cfa rbp, 32"),
        cfi!(".cfi_offset rbx, -24"),
        "mov rbx, rcx",
        "mov rcx, [rbx + {stack_words}]",
        "mov rdx, [rbx + {stack}]",
        "2:",
        "test rcx, rcx",
        "jz 3f",
        "push qword ptr [rdx + rcx * 8 - 8]",
        "dec rcx",
        "jmp 2b",
        "3:",
        "movsd xmm0, qword ptr [rbx + {floats}]",
        "movsd xmm1, qword ptr [rbx + {floats} + 8]",
        "movsd xmm2, qword ptr [rbx + {floats} + 16]",
        "movsd xmm3, qword ptr [rbx + {floats} + 24]",
        "mov rcx, [rbx + {ints}]",
        "mov rdx, [rbx + {ints} + 8]",
        "mov r8, [rbx + {ints} + 16]",
        "mov r9, [rbx + {ints} + 24]",
        "call qword ptr [rbx + {function}]",
        "mov [rbx + {ints}], rax",
        "movsd qword ptr [rbx + {floats}], xmm0",
        "lea rsp, [rbp + 8]",
        "pop rbx",
        "pop rbp",
        cfi!(".cfi_def_cfa rsp, 8"),
        "ret",
        cfi!(".cfi_endproc"),
        seh!(".seh_endproc"),
        this = sym call_windows,
        function = const std::mem::offset_of!(Registers, function),
        stack = const std::mem::offset_of!(Registers, stack),
        stack_words = const std::mem::offset_of!(Registers, stack_words),
        ints = const std::mem::offset_of!(Registers, ints),
        floats = const std::mem::offset_of!(Registers, floats),
    )
}

/// The same for the conventions of aarch64, which only differ in the plan.
/// x18 belongs to the system and is not touched.
///
/// Safety: the block must hold what the function expects.
#[cfg(target_arch = "aarch64")]
#[unsafe(naked)]
unsafe extern "C" fn call_aarch64(registers: *mut Registers) {
    std::arch::naked_asm!(
        start!(),
        "stp x29, x30, [sp, #-32]!",
        seh!(".seh_save_fplr_x 32"),
        cfi!(".cfi_def_cfa_offset 32"),
        cfi!(".cfi_offset w30, -24"),
        cfi!(".cfi_offset w29, -32"),
        "str x19, [sp, #16]",
        seh!(".seh_save_reg x19, 16"),
        cfi!(".cfi_offset w19, -16"),
        "mov x29, sp",
        seh!(".seh_set_fp"),
        seh!(".seh_endprologue"),
        cfi!(".cfi_def_cfa w29, 32"),
        "mov x19, x0",
        "ldr x9, [x19, #{stack}]",
        "ldr x10, [x19, #{stack_words}]",
        // From the last word to the first, so the pages of the stack are
        // touched in order.
        "2:",
        "cbz x10, 3f",
        "sub x10, x10, #2",
        "add x11, x9, x10, lsl #3",
        "ldp x12, x13, [x11]",
        "stp x12, x13, [sp, #-16]!",
        "b 2b",
        "3:",
        "ldp d0, d1, [x19, #{floats}]",
        "ldp d2, d3, [x19, #{floats} + 16]",
        "ldp d4, d5, [x19, #{floats} + 32]",
        "ldp d6, d7, [x19, #{floats} + 48]",
        "ldp x0, x1, [x19, #{ints}]",
        "ldp x2, x3, [x19, #{ints} + 16]",
        "ldp x4, x5, [x19, #{ints} + 32]",
        "ldp x6, x7, [x19, #{ints} + 48]",
        "ldr x8, [x19, #{ints} + 64]",
        "ldr x16, [x19, #{function}]",
        "blr x16",
        "stp x0, x1, [x19, #{ints}]",
        "stp d0, d1, [x19, #{floats}]",
        "stp d2, d3, [x19, #{floats} + 16]",
        seh!(".seh_startepilogue"),
        "mov sp, x29",
        seh!(".seh_set_fp"),
        "ldr x19, [sp, #16]",
        seh!(".seh_save_reg x19, 16"),
        "ldp x29, x30, [sp], #32",
        seh!(".seh_save_fplr_x 32"),
        cfi!(".cfi_def_cfa sp, 0"),
        seh!(".seh_endepilogue"),
        "ret",
        cfi!(".cfi_endproc"),
        seh!(".seh_endproc"),
        this = sym call_aarch64,
        function = const std::mem::offset_of!(Registers, function),
        stack = const std::mem::offset_of!(Registers, stack),
        stack_words = const std::mem::offset_of!(Registers, stack_words),
        ints = const std::mem::offset_of!(Registers, ints),
        floats = const std::mem::offset_of!(Registers, floats),
    )
}

/// Safety: the block must hold what the function expects in `convention`,
/// which must be one of this target.
unsafe fn enter(convention: Convention, registers: &mut Registers) {
    // SAFETY: the caller guarantees it.
    unsafe {
        match convention {
            #[cfg(all(target_arch = "x86_64", any(not(windows), test)))]
            Convention::SystemV => call_system_v(registers),

            #[cfg(all(target_arch = "x86_64", any(windows, test)))]
            Convention::Windows => call_windows(registers),

            #[cfg(target_arch = "aarch64")]
            Convention::Aapcs64 | Convention::Apple => call_aarch64(registers),

            // `ffi:open` does not work on the other targets, so there is
            // nothing to call.
            _ => unreachable!("{convention:?} on another target ({registers:p})"),
        }
    }
}

/// 16 bytes, aligned like the copies of Windows need.
#[derive(Clone, Copy)]
#[repr(C, align(16))]
struct Block([u8; 16]);

const BLOCK: usize = size_of::<Block>();

/// The most a call takes from the stack. Structs are passed there by value,
/// and one with a large array could go over its end.
const MAX_STACK: usize = 64 * 1024;

/// The calls of one signature: the plan and where things are in a `Frame`.
#[derive(Debug, Clone)]
pub struct Call {
    convention: Convention,
    plan: Plan,

    /// Where the bytes of each argument start.
    args: Vec<usize>,

    /// Memory for the caller of `run`.
    extra: usize,
    result: usize,
    stack: usize,

    /// The size of a frame, in blocks.
    blocks: usize,
}

impl Call {
    /// Lays out the calls of a signature, with `extra` bytes that the frame
    /// also has.
    pub fn new(
        convention: Convention,
        params: &[AbiType],
        result: Option<&AbiType>,
        extra: usize,
    ) -> Result<Self, String> {
        let plan = classify(convention, params, result);

        if plan.stack > MAX_STACK {
            return Err(format!(
                "the arguments take {} bytes of the stack (at most {MAX_STACK}): pass large structs by pointer",
                plan.stack
            ));
        }

        let mut end = 0;

        let mut take = |size: usize| {
            let start = end;
            end += size.next_multiple_of(BLOCK);
            start
        };

        // At least 8 bytes, since registers are read and written whole.
        let memory = |abi: &AbiType| match abi {
            AbiType::Scalar { .. } => 8,
            AbiType::Struct { size, .. } => size.next_multiple_of(8),
        };

        Ok(Self {
            convention,
            args: params.iter().map(|param| take(memory(param))).collect(),
            extra: take(extra),
            result: take(result.map_or(0, memory)),
            stack: take(plan.stack),
            blocks: end / BLOCK,
            plan,
        })
    }

    /// The memory of one call, all zeros.
    pub fn frame(&self) -> Frame {
        let mut memory = vec![Block([0; 16]); self.blocks];

        Frame {
            start: memory.as_mut_ptr().cast(),
            _memory: memory,
        }
    }

    /// Where the bytes of argument `index` go: 8 for a scalar, extended to
    /// them, or the size of the struct.
    pub fn arg(&self, frame: &Frame, index: usize) -> *mut u8 {
        frame.at(self.args[index])
    }

    pub fn extra(&self, frame: &Frame) -> *mut u8 {
        frame.at(self.extra)
    }

    /// Where the bytes of the result are after `run`. A scalar has 8, and the
    /// ones over its size can be anything.
    pub fn result(&self, frame: &Frame) -> *mut u8 {
        frame.at(self.result)
    }

    /// Calls `function` with the arguments of `frame`.
    ///
    /// Safety: `function` must have the signature and the convention of this
    /// call, `frame` must come from it, and its arguments must be written.
    pub unsafe fn run(&self, function: *const c_void, frame: &Frame) {
        let mut registers = Registers {
            function,
            stack: frame.at(self.stack).cast(),
            stack_words: self.plan.stack / 8,
            floats_used: self.plan.floats,
            ints: [0; INDIRECT_RESULT + 1],
            floats: [0; 8],
        };

        let set = |registers: &mut Registers, place: Place, word: u64| match place {
            Place::Int(at) => registers.ints[at] = word,
            Place::Float(at) => registers.floats[at] = word,

            // SAFETY: the plan keeps its places inside its stack, and the
            // frame has room for it.
            Place::Stack(at) => unsafe {
                frame.at(self.stack + at).cast::<u64>().write(word);
            },
        };

        for (passed, start) in self.plan.params.iter().zip(&self.args) {
            match passed {
                Passed::Pointer(place) => {
                    set(&mut registers, *place, frame.at(*start) as u64);
                }

                Passed::Pieces(pieces) => {
                    for piece in pieces {
                        let from = frame.at(start + piece.offset);

                        // SAFETY: a piece is inside its argument and, on the
                        // stack, inside the stack of the plan. Neither
                        // overlaps the other in the frame.
                        unsafe {
                            match piece.place {
                                Place::Stack(at) => {
                                    from.copy_to_nonoverlapping(
                                        frame.at(self.stack + at),
                                        piece.size,
                                    );
                                }

                                place => {
                                    let mut word = [0; 8];
                                    from.copy_to_nonoverlapping(word.as_mut_ptr(), piece.size);
                                    set(&mut registers, place, u64::from_ne_bytes(word));
                                }
                            }
                        }
                    }
                }
            }
        }

        if let Returned::Memory(place) = &self.plan.result {
            set(&mut registers, *place, self.result(frame) as u64);
        }

        // SAFETY: the caller guarantees that the function has this signature,
        // and the block was filled as the plan of its convention says.
        unsafe { enter(self.convention, &mut registers) };

        if let Returned::Pieces(pieces) = &self.plan.result {
            for piece in pieces {
                let word = match piece.place {
                    Place::Int(at) => registers.ints[at],
                    Place::Float(at) => registers.floats[at],
                    Place::Stack(_) => continue,
                };

                let bytes = word.to_ne_bytes();

                // SAFETY: a piece is inside the result.
                unsafe {
                    self.result(frame)
                        .add(piece.offset)
                        .copy_from_nonoverlapping(bytes.as_ptr(), piece.size);
                }
            }
        }
    }
}

/// The memory of a call: its arguments, its result and its stack.
pub struct Frame {
    /// Where `_memory` starts. Everything is reached from here, since C also
    /// gets addresses of it.
    start: *mut u8,
    _memory: Vec<Block>,
}

impl Frame {
    fn at(&self, offset: usize) -> *mut u8 {
        // `Call` only gives offsets inside the memory, or its end when what
        // is there has no bytes.
        self.start.wrapping_add(offset)
    }
}
