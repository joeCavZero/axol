//! Where a C calling convention puts each argument of a call and where it
//! leaves the result.
//!
//! These are pure functions, compiled on every system, so all the
//! conventions can be tested on any machine. Only `call` depends on the
//! target.

/// How a value travels: in the integer registers or in the ones of floats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// Integers, bools and pointers.
    Int,
    F32,
    F64,
}

/// A scalar inside a struct.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Leaf {
    pub offset: usize,
    pub class: Class,
}

/// The largest struct whose leaves matter: four `f64`. A larger one goes to
/// memory in every convention, whatever it holds.
pub const MAX_LEAVES_SIZE: usize = 32;

/// The type of a parameter or of a result, as the conventions see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AbiType {
    /// `size` is the one in memory, but its 8 bytes are always given: an
    /// integer is extended to them, and a float has zeros after it.
    Scalar { class: Class, size: usize },

    /// A struct aligned to at most 8. It is given with zeros up to a multiple
    /// of 8.
    Struct {
        size: usize,

        /// The scalars, those of nested structs and arrays included. Only read
        /// up to `MAX_LEAVES_SIZE`.
        leaves: Vec<Leaf>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(test), allow(dead_code))]
pub enum Convention {
    /// x86_64 on Linux and macOS.
    SystemV,

    /// x86_64 on Windows.
    Windows,

    /// aarch64 on Linux and Windows.
    Aapcs64,

    /// aarch64 on macOS.
    Apple,
}

impl Convention {
    /// The one of this target. On a target without `ffi` it is not used.
    pub const HOST: Self = if cfg!(target_arch = "aarch64") {
        if cfg!(target_vendor = "apple") {
            Self::Apple
        } else {
            Self::Aapcs64
        }
    } else if cfg!(windows) {
        Self::Windows
    } else {
        Self::SystemV
    };

    fn int_registers(self) -> usize {
        match self {
            Self::SystemV => 6,
            Self::Windows => 4,
            Self::Aapcs64 | Self::Apple => 8,
        }
    }

    fn float_registers(self) -> usize {
        match self {
            Self::Windows => 4,
            _ => 8,
        }
    }
}

/// The index of x8, where aarch64 takes the address of a large result,
/// among the integer registers of a call.
pub const INDIRECT_RESULT: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// The integer register of this number, in the order of the convention.
    Int(usize),

    /// The float register of this number.
    Float(usize),

    /// Bytes above the stack pointer at the call.
    Stack(usize),
}

/// A piece of a value: its `size` bytes from `offset` are the ones at
/// `place`. In a register, the rest of the 8 bytes is zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Piece {
    pub offset: usize,
    pub size: usize,
    pub place: Place,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Passed {
    Pieces(Vec<Piece>),

    /// The address of a copy, which the function may change.
    Pointer(Place),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Returned {
    Nothing,

    /// In the result registers: `Int(0)` and `Int(1)` are rax and rdx, or x0
    /// and x1.
    Pieces(Vec<Piece>),

    /// The function writes it at the address it gets at this place.
    Memory(Place),
}

/// A signature, classified.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub params: Vec<Passed>,
    pub result: Returned,

    /// The bytes of stack of the call, the shadow space of Windows included.
    /// A multiple of 16.
    pub stack: usize,

    /// How many float registers have arguments.
    pub floats: usize,
}

/// Classifies a signature.
pub fn classify(convention: Convention, params: &[AbiType], result: Option<&AbiType>) -> Plan {
    let mut registers = Registers::new(convention);

    // Before the arguments: the hidden pointer may take the first register.
    let result = match result {
        Some(result) => registers.result(result),
        None => Returned::Nothing,
    };

    let params = params.iter().map(|param| registers.param(param)).collect();

    Plan {
        params,
        result,
        stack: registers.stack.next_multiple_of(16),

        // On Windows the numbers have holes, but nobody reads the count.
        floats: registers.floats.min(convention.float_registers()),
    }
}

/// What the arguments so far have taken.
struct Registers {
    convention: Convention,
    ints: usize,
    floats: usize,
    stack: usize,
}

impl Registers {
    fn new(convention: Convention) -> Self {
        Self {
            convention,
            ints: 0,
            floats: 0,

            // The shadow space, where a function may keep its registers.
            stack: if convention == Convention::Windows {
                32
            } else {
                0
            },
        }
    }

    fn result(&mut self, result: &AbiType) -> Returned {
        let (size, leaves) = match result {
            AbiType::Scalar { class, .. } => return Returned::Pieces(vec![whole(*class, 0)]),
            AbiType::Struct { size, leaves } => (*size, leaves),
        };

        match self.convention {
            Convention::SystemV if size <= 16 => {
                let mut ints = 0;
                let mut floats = 0;

                Returned::Pieces(eightbytes(size, leaves, &mut ints, &mut floats))
            }

            Convention::Windows if is_register_sized(size) => Returned::Pieces(vec![Piece {
                offset: 0,
                size,
                place: Place::Int(0),
            }]),

            Convention::SystemV | Convention::Windows => Returned::Memory(self.word(Class::Int)),

            Convention::Aapcs64 | Convention::Apple => match homogeneous(size, leaves) {
                Some(floats) => Returned::Pieces(float_pieces(&floats, Place::Float)),
                None if size <= 16 => Returned::Pieces(words(size, Place::Int)),
                None => Returned::Memory(Place::Int(INDIRECT_RESULT)),
            },
        }
    }

    fn param(&mut self, param: &AbiType) -> Passed {
        let (size, leaves) = match param {
            AbiType::Scalar { class, size } => {
                // Apple packs what is on the stack: a scalar only takes its
                // own size.
                let registers = self.free(*class);
                let packed = self.convention == Convention::Apple && registers == 0;

                return Passed::Pieces(vec![Piece {
                    offset: 0,
                    size: if packed { *size } else { 8 },
                    place: if packed {
                        self.on_stack(*size, *size)
                    } else {
                        self.word(*class)
                    },
                }]);
            }

            AbiType::Struct { size, leaves } => (*size, leaves),
        };

        match self.convention {
            Convention::SystemV => self.system_v_struct(size, leaves),

            Convention::Windows if is_register_sized(size) => Passed::Pieces(vec![Piece {
                offset: 0,
                size,
                place: self.word(Class::Int),
            }]),

            Convention::Windows => Passed::Pointer(self.word(Class::Int)),

            Convention::Aapcs64 | Convention::Apple => self.aarch64_struct(size, leaves),
        }
    }

    fn system_v_struct(&mut self, size: usize, leaves: &[Leaf]) -> Passed {
        if size <= 16 {
            let mut ints = self.ints;
            let mut floats = self.floats;
            let pieces = eightbytes(size, leaves, &mut ints, &mut floats);

            // All of it in registers, or none of it and none is spent.
            if ints <= self.convention.int_registers()
                && floats <= self.convention.float_registers()
            {
                self.ints = ints;
                self.floats = floats;

                return Passed::Pieces(pieces);
            }
        }

        self.struct_on_stack(size)
    }

    fn aarch64_struct(&mut self, size: usize, leaves: &[Leaf]) -> Passed {
        if let Some(floats) = homogeneous(size, leaves) {
            let first = self.floats;

            if first + floats.len() <= self.convention.float_registers() {
                self.floats += floats.len();

                return Passed::Pieces(float_pieces(&floats, |at| Place::Float(first + at)));
            }

            // No float after this one uses a register.
            self.floats = self.convention.float_registers();

            if self.convention == Convention::Apple {
                let align = size / floats.len();
                let place = self.on_stack(size, align);

                return Passed::Pieces(vec![Piece {
                    offset: 0,
                    size,
                    place,
                }]);
            }

            return self.struct_on_stack(size);
        }

        if size > 16 {
            return Passed::Pointer(self.word(Class::Int));
        }

        let first = self.ints;
        let count = size.div_ceil(8);

        if first + count <= self.convention.int_registers() {
            self.ints += count;

            return Passed::Pieces(words(size, |at| Place::Int(first + at)));
        }

        // No integer after this one uses a register.
        self.ints = self.convention.int_registers();
        self.struct_on_stack(size)
    }

    /// A struct copied in the arguments of the stack.
    fn struct_on_stack(&mut self, size: usize) -> Passed {
        let place = self.on_stack(size.next_multiple_of(8), 8);

        Passed::Pieces(vec![Piece {
            offset: 0,
            size,
            place,
        }])
    }

    fn on_stack(&mut self, size: usize, align: usize) -> Place {
        let offset = self.stack.next_multiple_of(align);
        self.stack = offset + size;

        Place::Stack(offset)
    }

    /// How many registers of the class are left.
    fn free(&self, class: Class) -> usize {
        match class {
            Class::Int => self.convention.int_registers().saturating_sub(self.ints),
            _ => self
                .convention
                .float_registers()
                .saturating_sub(self.floats),
        }
    }

    /// The place of the next 8 bytes of the class: a register, or the stack
    /// if there is none.
    fn word(&mut self, class: Class) -> Place {
        if self.free(class) == 0 {
            return self.on_stack(8, 8);
        }

        let place = match class {
            Class::Int => Place::Int(self.ints),
            _ => Place::Float(self.floats),
        };

        // On Windows an argument takes its position in both classes.
        let both = self.convention == Convention::Windows;

        if both || class == Class::Int {
            self.ints += 1;
        }

        if both || class != Class::Int {
            self.floats += 1;
        }

        place
    }
}

/// The 8 bytes of a scalar, in the register of this number.
fn whole(class: Class, register: usize) -> Piece {
    Piece {
        offset: 0,
        size: 8,
        place: match class {
            Class::Int => Place::Int(register),
            _ => Place::Float(register),
        },
    }
}

/// Whether Windows passes a struct of this size as an integer, even if it
/// only has floats.
fn is_register_sized(size: usize) -> bool {
    matches!(size, 1 | 2 | 4 | 8)
}

/// A struct as integers of 8 bytes, the last one of what is left.
fn words(size: usize, place: impl Fn(usize) -> Place) -> Vec<Piece> {
    (0..size.div_ceil(8))
        .map(|at| Piece {
            offset: at * 8,
            size: (size - at * 8).min(8),
            place: place(at),
        })
        .collect()
}

/// A struct of up to 16 bytes in System V: each 8 bytes go in a float register
/// if they only have floats. `ints` and `floats` are the next registers, and
/// may end past the last one.
fn eightbytes(size: usize, leaves: &[Leaf], ints: &mut usize, floats: &mut usize) -> Vec<Piece> {
    let mut pieces = words(size, Place::Int);

    for piece in &mut pieces {
        let has_int = leaves
            .iter()
            .filter(|leaf| leaf.offset / 8 == piece.offset / 8)
            .any(|leaf| leaf.class == Class::Int);

        let (next, place): (_, fn(usize) -> Place) = if has_int {
            (&mut *ints, Place::Int)
        } else {
            (&mut *floats, Place::Float)
        };

        piece.place = place(*next);
        *next += 1;
    }

    pieces
}

/// The floats of a homogeneous floating-point aggregate of aarch64: one to
/// four, all of the same type.
fn homogeneous(size: usize, leaves: &[Leaf]) -> Option<Vec<Leaf>> {
    let class = match leaves.first() {
        Some(leaf) if size <= MAX_LEAVES_SIZE => leaf.class,
        _ => return None,
    };

    let same = class != Class::Int && leaves.iter().all(|leaf| leaf.class == class);

    (same && leaves.len() <= 4).then(|| leaves.to_vec())
}

/// Each float in a register of its own.
fn float_pieces(floats: &[Leaf], place: impl Fn(usize) -> Place) -> Vec<Piece> {
    floats
        .iter()
        .enumerate()
        .map(|(at, leaf)| Piece {
            offset: leaf.offset,
            size: if leaf.class == Class::F32 { 4 } else { 8 },
            place: place(at),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::Convention::*;
    use super::*;

    const ALL: [Convention; 4] = [SystemV, Windows, Aapcs64, Apple];

    /// The type of a scalar (`i1`, `i2`, `i4`, `i8`, `f4`, `f8`) or of a struct
    /// of them (`{f4 f4}`), laid out like C.
    fn abi(text: &str) -> AbiType {
        let scalar = |text: &str| {
            let size: usize = text[1..].parse().unwrap();

            let class = match text {
                "f4" => Class::F32,
                "f8" => Class::F64,
                _ => Class::Int,
            };

            (class, size)
        };

        let Some(fields) = text.strip_prefix('{').and_then(|t| t.strip_suffix('}')) else {
            let (class, size) = scalar(text);
            return AbiType::Scalar { class, size };
        };

        let mut leaves = Vec::new();
        let mut end = 0usize;
        let mut align = 1;

        for field in fields.split_whitespace() {
            let (class, size) = scalar(field);
            let offset = end.next_multiple_of(size);

            leaves.push(Leaf { offset, class });
            end = offset + size;
            align = align.max(size);
        }

        AbiType::Struct {
            size: end.next_multiple_of(align),
            leaves,
        }
    }

    fn place(place: Place) -> String {
        match place {
            Place::Int(at) => format!("i{at}"),
            Place::Float(at) => format!("f{at}"),
            Place::Stack(at) => format!("s{at}"),
        }
    }

    /// `offset:size@place` for each piece, or `*place` for a pointer.
    fn pieces(pieces: &[Piece]) -> String {
        let shown: Vec<String> = pieces
            .iter()
            .map(|piece| format!("{}:{}@{}", piece.offset, piece.size, place(piece.place)))
            .collect();

        shown.join("+")
    }

    /// A signature as `result(param, ...)`, and its plan as
    /// `result | param | ... | stack`.
    fn plan(convention: Convention, signature: &str) -> String {
        let (result, params) = signature.split_once('(').unwrap();
        let params = params.strip_suffix(')').unwrap();

        let params: Vec<AbiType> = params
            .split(',')
            .map(str::trim)
            .filter(|param| !param.is_empty())
            .flat_map(|param| match param.split_once('*') {
                Some((count, param)) => vec![abi(param); count.parse().unwrap()],
                None => vec![abi(param)],
            })
            .collect();

        let result = (result != "void").then(|| abi(result));
        let plan = classify(convention, &params, result.as_ref());

        assert_eq!(plan.stack % 16, 0);

        let mut shown = vec![match &plan.result {
            Returned::Nothing => "-".to_string(),
            Returned::Pieces(result) => pieces(result),
            Returned::Memory(at) => format!("*{}", place(*at)),
        }];

        shown.extend(plan.params.iter().map(|param| match param {
            Passed::Pieces(param) => pieces(param),
            Passed::Pointer(at) => format!("*{}", place(*at)),
        }));

        shown.push(plan.stack.to_string());
        shown.join(" | ")
    }

    /// Each signature with its plan in `ALL`, in order.
    fn check(cases: &[(&str, [&str; 4])]) {
        for (signature, expected) in cases {
            for (convention, expected) in ALL.into_iter().zip(expected) {
                assert_eq!(
                    plan(convention, signature),
                    *expected,
                    "{convention:?} {signature}"
                );
            }
        }
    }

    #[test]
    fn scalars() {
        check(&[
            ("void()", ["- | 0", "- | 32", "- | 0", "- | 0"]),
            (
                "f4(i4, f8, i1, f4)",
                [
                    "0:8@f0 | 0:8@i0 | 0:8@f0 | 0:8@i1 | 0:8@f1 | 0",
                    // The position counts for both classes.
                    "0:8@f0 | 0:8@i0 | 0:8@f1 | 0:8@i2 | 0:8@f3 | 32",
                    "0:8@f0 | 0:8@i0 | 0:8@f0 | 0:8@i1 | 0:8@f1 | 0",
                    "0:8@f0 | 0:8@i0 | 0:8@f0 | 0:8@i1 | 0:8@f1 | 0",
                ],
            ),
        ]);
    }

    /// Small scalars on the stack are where Apple differs.
    #[test]
    fn scalars_on_the_stack() {
        let last = |convention, signature: &str, count: usize| {
            let plan = plan(convention, signature);
            let parts: Vec<&str> = plan.split(" | ").collect();

            parts[parts.len() - count..].join(" | ")
        };

        let signature = "void(8*i8, 8*f8, i1, i2, i1, i4, f4, i8, i1)";

        assert_eq!(
            last(Aapcs64, signature, 8),
            "0:8@s0 | 0:8@s8 | 0:8@s16 | 0:8@s24 | 0:8@s32 | 0:8@s40 | 0:8@s48 | 64"
        );
        assert_eq!(
            last(Apple, signature, 8),
            "0:1@s0 | 0:2@s2 | 0:1@s4 | 0:4@s8 | 0:4@s12 | 0:8@s16 | 0:1@s24 | 32"
        );
        assert_eq!(
            last(SystemV, "void(6*i8, 8*f8, i1, f4)", 3),
            "0:8@s0 | 0:8@s8 | 16"
        );
        assert_eq!(
            last(Windows, "void(4*f8, i1, f4, i2)", 4),
            "0:8@s32 | 0:8@s40 | 0:8@s48 | 64"
        );
    }

    #[test]
    fn small_structs() {
        check(&[
            // Color
            (
                "{i1 i1 i1 i1}({i1 i1 i1 i1})",
                [
                    "0:4@i0 | 0:4@i0 | 0",
                    "0:4@i0 | 0:4@i0 | 32",
                    "0:4@i0 | 0:4@i0 | 0",
                    "0:4@i0 | 0:4@i0 | 0",
                ],
            ),
            // Vector2
            (
                "{f4 f4}({f4 f4})",
                [
                    "0:8@f0 | 0:8@f0 | 0",
                    "0:8@i0 | 0:8@i0 | 32",
                    "0:4@f0+4:4@f1 | 0:4@f0+4:4@f1 | 0",
                    "0:4@f0+4:4@f1 | 0:4@f0+4:4@f1 | 0",
                ],
            ),
            // Vector3
            (
                "{f4 f4 f4}({f4 f4 f4})",
                [
                    "0:8@f0+8:4@f1 | 0:8@f0+8:4@f1 | 0",
                    "*i0 | *i1 | 32",
                    "0:4@f0+4:4@f1+8:4@f2 | 0:4@f0+4:4@f1+8:4@f2 | 0",
                    "0:4@f0+4:4@f1+8:4@f2 | 0:4@f0+4:4@f1+8:4@f2 | 0",
                ],
            ),
            // One class for each 8 bytes
            (
                "{i8 f4}({f8 i4})",
                [
                    "0:8@i0+8:8@f0 | 0:8@f0+8:8@i0 | 0",
                    "*i0 | *i1 | 32",
                    "0:8@i0+8:8@i1 | 0:8@i0+8:8@i1 | 0",
                    "0:8@i0+8:8@i1 | 0:8@i0+8:8@i1 | 0",
                ],
            ),
            // An integer next to a float
            (
                "{f4 i4}({f4 i4})",
                [
                    "0:8@i0 | 0:8@i0 | 0",
                    "0:8@i0 | 0:8@i0 | 32",
                    "0:8@i0 | 0:8@i0 | 0",
                    "0:8@i0 | 0:8@i0 | 0",
                ],
            ),
            // Sizes that are not a power of two
            (
                "{i1 i1 i1}({i1 i1 i1 i1 i1})",
                [
                    "0:3@i0 | 0:5@i0 | 0",
                    "*i0 | *i1 | 32",
                    "0:3@i0 | 0:5@i0 | 0",
                    "0:3@i0 | 0:5@i0 | 0",
                ],
            ),
        ]);
    }

    #[test]
    fn large_structs() {
        check(&[
            // Texture2D, with a hidden pointer before the integers
            (
                "{i4 i4 i4 i4 i4}(i8, {i4 i4 i4 i4 i4}, i8)",
                [
                    "*i0 | 0:8@i1 | 0:20@s0 | 0:8@i2 | 32",
                    "*i0 | 0:8@i1 | *i2 | 0:8@i3 | 32",
                    "*i8 | 0:8@i0 | *i1 | 0:8@i2 | 0",
                    "*i8 | 0:8@i0 | *i1 | 0:8@i2 | 0",
                ],
            ),
            // Floats that are more than 16 bytes, but only four
            (
                "{f8 f8 f8 f8}({f8 f8 f8 f8})",
                [
                    "*i0 | 0:32@s0 | 32",
                    "*i0 | *i1 | 32",
                    "0:8@f0+8:8@f1+16:8@f2+24:8@f3 | 0:8@f0+8:8@f1+16:8@f2+24:8@f3 | 0",
                    "0:8@f0+8:8@f1+16:8@f2+24:8@f3 | 0:8@f0+8:8@f1+16:8@f2+24:8@f3 | 0",
                ],
            ),
            // Five floats are too many
            (
                "void({f4 f4 f4 f4 f4})",
                [
                    "- | 0:20@s0 | 32",
                    "- | *i0 | 32",
                    "- | *i0 | 0",
                    "- | *i0 | 0",
                ],
            ),
        ]);
    }

    #[test]
    fn structs_without_registers() {
        // One integer register is left, and a struct needs two: System V
        // still uses it for what comes next, and aarch64 does not.
        assert!(
            plan(SystemV, "void(5*i8, {i8 i8}, i8, i8)")
                .ends_with("0:16@s0 | 0:8@i5 | 0:8@s16 | 32")
        );

        for convention in [Aapcs64, Apple] {
            assert!(
                plan(convention, "void(7*i8, {i8 i8}, i8, f4)")
                    .ends_with("0:16@s0 | 0:8@s16 | 0:8@f0 | 32"),
            );
        }

        // The same for floats.
        assert!(
            plan(SystemV, "void(7*f8, {f4 f4 f4}, f8, f8)")
                .ends_with("0:12@s0 | 0:8@f7 | 0:8@s16 | 32")
        );
        assert!(
            plan(Aapcs64, "void(7*f8, {f4 f4 f4}, f4, i4)")
                .ends_with("0:12@s0 | 0:8@s16 | 0:8@i0 | 32")
        );
        assert!(
            plan(Apple, "void(7*f8, {f4 f4 f4}, f4, i4)")
                .ends_with("0:12@s0 | 0:4@s12 | 0:8@i0 | 16")
        );

        // Apple packs floats alone, and rounds the other structs.
        assert!(
            plan(Apple, "void(8*i8, i1, {i1 i1 i1}, i1)")
                .ends_with("0:1@s0 | 0:3@s8 | 0:1@s16 | 32")
        );
        assert!(
            plan(Aapcs64, "void(8*i8, i1, {i1 i1 i1}, i1)")
                .ends_with("0:8@s0 | 0:3@s8 | 0:8@s16 | 32")
        );

        // A pointer to a copy is an integer like the others.
        assert!(plan(Apple, "void(8*i8, i1, {i8 i8 i8})").ends_with("0:1@s0 | *s8 | 16"));
        assert!(plan(Windows, "void(4*f8, {i1 i1 i1}, {f4})").ends_with("*s32 | 0:4@s40 | 48"));

        // 7 integers and a Color
        assert!(plan(SystemV, "void(7*i4, {i1 i1 i1 i1})").ends_with("0:8@s0 | 0:4@s8 | 16"));
        assert!(plan(Aapcs64, "void(7*i4, {i1 i1 i1 i1})").ends_with("0:8@i6 | 0:4@i7 | 0"));
    }

    /// The places that clang 18 gives for `arm64-apple-macos`, which cannot
    /// run on another machine.
    #[test]
    fn the_stack_of_apple_is_the_one_of_clang() {
        let plan = plan(
            Apple,
            "void(8*i8, 8*f8, i1, i2, {i1 i1 i1}, i1, {f4 f4 f4}, f4, {f4 f4}, f8, {i4 i4 i4}, i1, {i8 i8 i8}, i1, i4)",
        );

        assert!(
            plan.ends_with(
                "0:1@s0 | 0:2@s2 | 0:3@s8 | 0:1@s16 | 0:12@s20 | 0:4@s32 | 0:8@s36 | 0:8@s48 | 0:12@s56 | 0:1@s72 | *s80 | 0:1@s88 | 0:4@s92 | 96"
            ),
            "{plan}"
        );
    }

    #[test]
    fn a_struct_needs_all_its_registers() {
        // The 8 bytes of floats would fit, but the integer ones do not.
        assert!(plan(SystemV, "void(6*i8, {i8 f8}, f8)").ends_with("0:16@s0 | 0:8@f0 | 16"));
    }

    #[test]
    fn the_number_of_floats() {
        let floats = |signature: &[&str]| {
            let params: Vec<AbiType> = signature.iter().map(|param| abi(param)).collect();
            classify(SystemV, &params, None).floats
        };

        assert_eq!(floats(&["i4"]), 0);
        assert_eq!(floats(&["f4", "i4", "{f4 f4 f4}"]), 3);
        assert_eq!(floats(&["f8"; 20]), 8);
    }
}
