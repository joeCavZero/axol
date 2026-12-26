//! A compiled file of Fire code as bytes.
//!
//! What Fire compiles is full of pointers of the `FireEnv` that compiled it:
//! to names, which become indexes of a table of texts, and to globals, which
//! become indexes of a list with the file's own (by name) and then the ones it
//! uses from the prelude (`is`, `throw`, `import`...), which exist in every
//! run. Any other pointer is an error.
//!
//! ```text
//! names      how many, then each text
//! globals    how many, then each one: name, GLOBAL_* bits
//! prelude    how many, then each name
//! init       a function
//!
//! function   PARAMS_*, how many, code
//! operation  code
//! code       how many constants, then each one: CONST_*, value
//!            how many instructions, then each one: number, operand
//!            for each instruction, its line, column and length
//! ```
//!
//! The numbers here are part of the format: a new one can be added, but the
//! ones that exist never change without a new `FORMAT`.

use std::collections::HashMap;

use fire::prelude::*;

use super::bytes::{AxolDamage, AxolReader, AxolWriter};

/// How many functions can be one inside the other. Each level uses the native
/// stack, and the bytes may be anything.
const MAX_DEPTH: usize = 200;

const GLOBAL_MUTABLE: u8 = 1;
/// Reading it before its initializer runs is an error.
const GLOBAL_UNINITIALIZED: u8 = 2;

const PARAMS_FIXED: u8 = 0;
const PARAMS_VARIADIC: u8 = 1;

const CONST_NIL: u8 = 0;
const CONST_INT: u8 = 1;
const CONST_UINT: u8 = 2;
const CONST_FLOAT32: u8 = 3;
const CONST_FLOAT64: u8 = 4;
const CONST_BYTE: u8 = 5;
const CONST_BOOL: u8 = 6;
const CONST_TYPE: u8 = 7;
const CONST_FUNCTION: u8 = 8;
const CONST_OPERATION: u8 = 9;

/// The part of an instruction that is not its number.
enum Operand {
    None,
    /// A local, or how many values the instruction takes.
    Count(usize),
    Const(usize),
    Jump(usize),
    Name(FireNamePoolPtr),
    Global(FireHeapPtr),
}

/// The number of an instruction and its operand. There is no `_` on purpose:
/// a new instruction of Fire must not compile before it has a number here, in
/// `read_instruction` and, if it changes what old files mean, a new `FORMAT`.
fn instruction_parts(instruction: &FireInstruction) -> (u8, Operand) {
    use FireInstruction as I;

    match instruction {
        I::PushConst(index) => (1, Operand::Const(*index)),
        I::PushLocal(local) => (2, Operand::Count(*local)),
        I::ReserveLocal(local) => (3, Operand::Count(*local)),
        I::StoreLocal(local) => (4, Operand::Count(*local)),
        I::BindLocal(local) => (5, Operand::Count(*local)),
        I::PushHeap(global) => (6, Operand::Global(*global)),
        I::PushHeapRef(global) => (7, Operand::Global(*global)),
        I::StoreHeap => (8, Operand::None),
        I::PushString(name) => (9, Operand::Name(*name)),
        I::CreateEmptyModule => (10, Operand::None),
        I::CreateVector(count) => (11, Operand::Count(*count)),
        I::CreateSuperType(count) => (12, Operand::Count(*count)),
        I::CreateMap(count) => (13, Operand::Count(*count)),
        I::CreateTypedObject => (14, Operand::None),
        I::Convert => (15, Operand::None),
        I::Duplicate => (16, Operand::None),
        I::Pop => (17, Operand::None),
        I::Swap => (18, Operand::None),
        I::Add => (19, Operand::None),
        I::Subtract => (20, Operand::None),
        I::Multiply => (21, Operand::None),
        I::Divide => (22, Operand::None),
        I::Power => (23, Operand::None),
        I::Remainder => (24, Operand::None),
        I::Negate => (25, Operand::None),
        I::Concat => (26, Operand::None),
        I::And => (27, Operand::None),
        I::Or => (28, Operand::None),
        I::Not => (29, Operand::None),
        I::Equals => (30, Operand::None),
        I::NotEquals => (31, Operand::None),
        I::GreaterThan => (32, Operand::None),
        I::GreaterEqualsThan => (33, Operand::None),
        I::LessThan => (34, Operand::None),
        I::LessEqualsThan => (35, Operand::None),
        I::OperationCall => (36, Operand::None),
        I::TryOperationCall => (37, Operand::None),
        I::FunctionCall(count) => (38, Operand::Count(*count)),
        I::FunctionCallSpread(count) => (39, Operand::Count(*count)),
        I::TryFunctionCall(count) => (40, Operand::Count(*count)),
        I::TryFunctionCallSpread(count) => (41, Operand::Count(*count)),
        I::GetIndex => (42, Operand::None),
        I::SetIndex => (43, Operand::None),
        I::CheckIndexTarget => (44, Operand::None),
        I::GetAttribute(name) => (45, Operand::Name(*name)),
        I::SetAttribute(name) => (46, Operand::Name(*name)),
        I::SetConstAttribute(name) => (47, Operand::Name(*name)),
        I::InitField(name) => (48, Operand::Name(*name)),
        I::GetMember(name) => (49, Operand::Name(*name)),
        I::SetMember(name) => (50, Operand::Name(*name)),
        I::SetConstMember(name) => (51, Operand::Name(*name)),
        I::Jump(target) => (52, Operand::Jump(*target)),
        I::JumpIfTrue(target) => (53, Operand::Jump(*target)),
        I::JumpIfFalse(target) => (54, Operand::Jump(*target)),
        I::IterStart => (55, Operand::None),
        I::IterNext => (56, Operand::None),
        I::IterKey => (57, Operand::None),
        I::IterValue => (58, Operand::None),
        I::Return => (59, Operand::None),
    }
}

/// The number of a built-in type; `None` for a type declared in Fire, which
/// is never a constant.
fn type_number(value: &FireType) -> Option<u8> {
    let number = match value {
        FireType::Nil => 1,
        FireType::Int => 2,
        FireType::Uint => 3,
        FireType::Float32 => 4,
        FireType::Float64 => 5,
        FireType::Byte => 6,
        FireType::Bool => 7,
        FireType::String => 8,
        FireType::Object => 9,
        FireType::Vector => 10,
        FireType::Map => 11,
        FireType::Type => 12,
        FireType::Module => 13,
        FireType::Function => 14,
        FireType::Operator => 15,
        FireType::Thread => 16,
        FireType::Any => 17,
        FireType::Custom(_) => return None,
    };

    Some(number)
}

fn type_of_number(number: u8) -> Result<FireType, AxolDamage> {
    Ok(match number {
        1 => FireType::Nil,
        2 => FireType::Int,
        3 => FireType::Uint,
        4 => FireType::Float32,
        5 => FireType::Float64,
        6 => FireType::Byte,
        7 => FireType::Bool,
        8 => FireType::String,
        9 => FireType::Object,
        10 => FireType::Vector,
        11 => FireType::Map,
        12 => FireType::Type,
        13 => FireType::Module,
        14 => FireType::Function,
        15 => FireType::Operator,
        16 => FireType::Thread,
        17 => FireType::Any,
        _ => return Err(format!("unknown type {number}")),
    })
}

// ======================
// Encoding
// ======================

/// The bytes of `unit`, which was loaded with `prelude` and whose init did not
/// run. The same source always gives the same bytes.
pub fn encode_unit(fire: &FireEnv, unit: &FireUnit, prelude: &FireUnit) -> Result<Vec<u8>, String> {
    let mut encoder = Encoder {
        fire,
        names: Vec::new(),
        name_indexes: HashMap::new(),
        globals: HashMap::new(),
        prelude: HashMap::new(),
        used: Vec::new(),
        used_indexes: HashMap::new(),
    };

    let mut globals = AxolWriter::new();
    let own = encoder.sorted(unit)?;

    globals.size(own.len())?;

    for (index, (name, global)) in own.into_iter().enumerate() {
        let ptr = *global.value();
        let mut bits = 0;

        if matches!(global, FireBinded::Mutable(_)) {
            bits |= GLOBAL_MUTABLE;
        }

        if fire.uninitialized_global_name(ptr).is_some() {
            bits |= GLOBAL_UNINITIALIZED;
        }

        globals.size(encoder.name(name)?)?;
        globals.u8(bits);
        encoder.globals.insert(ptr, index);
    }

    for (name, global) in encoder.sorted(prelude)? {
        encoder.prelude.entry(*global.value()).or_insert(name);
    }

    let init = match unit.init().and_then(|init| fire.get_heap(init)) {
        Some(FireValue::Box(FireBox::Function(FireFunction::Bytecode(init)))) => init,
        _ => return Err("the file has no init function".to_string()),
    };

    let mut code = AxolWriter::new();
    encoder.function(&mut code, init, 0)?;

    // Before the names, since it may add some.
    let mut used = AxolWriter::new();
    used.size(encoder.used.len())?;

    for name in encoder.used.clone() {
        used.size(encoder.name(name)?)?;
    }

    let mut out = AxolWriter::new();
    out.size(encoder.names.len())?;

    for name in &encoder.names {
        out.text(name)?;
    }

    for part in [globals, used, code] {
        out.bytes.extend(part.bytes);
    }

    Ok(out.bytes)
}

struct Encoder<'a> {
    fire: &'a FireEnv,

    names: Vec<&'a str>,
    name_indexes: HashMap<FireNamePoolPtr, usize>,

    /// The file's own globals, by index.
    globals: HashMap<FireHeapPtr, usize>,

    /// Every global of the prelude, and the ones the file uses: their indexes
    /// come after the ones of `globals`.
    prelude: HashMap<FireHeapPtr, FireNamePoolPtr>,
    used: Vec<FireNamePoolPtr>,
    used_indexes: HashMap<FireHeapPtr, usize>,
}

impl<'a> Encoder<'a> {
    fn text(&self, name: FireNamePoolPtr) -> Result<&'a str, String> {
        match self.fire.get_pooled_name(name) {
            Some(text) => Ok(text),
            None => Err(format!("name #{} does not exist", name.0)),
        }
    }

    /// The globals of a unit, sorted by name.
    fn sorted(&self, unit: &FireUnit) -> Result<Vec<(FireNamePoolPtr, FireBindedHeapPtr)>, String> {
        let mut globals = Vec::new();

        for (name, global) in unit.globals() {
            globals.push((self.text(*name)?, *name, global.clone()));
        }

        globals.sort_by_key(|(text, _, _)| *text);

        Ok(globals
            .into_iter()
            .map(|(_, name, global)| (name, global))
            .collect())
    }

    /// The index of a name, added to the table if it is new.
    fn name(&mut self, name: FireNamePoolPtr) -> Result<usize, String> {
        if let Some(index) = self.name_indexes.get(&name) {
            return Ok(*index);
        }

        let index = self.names.len();

        self.names.push(self.text(name)?);
        self.name_indexes.insert(name, index);

        Ok(index)
    }

    fn global(&mut self, ptr: FireHeapPtr) -> Result<usize, String> {
        if let Some(index) = self.globals.get(&ptr).or(self.used_indexes.get(&ptr)) {
            return Ok(*index);
        }

        let Some(name) = self.prelude.get(&ptr) else {
            return Err(format!("the code uses value #{}, not a global", ptr.0));
        };

        let index = self.globals.len() + self.used.len();

        self.used.push(*name);
        self.used_indexes.insert(ptr, index);

        Ok(index)
    }

    fn function(
        &mut self,
        out: &mut AxolWriter,
        function: &FireBytecodeFunction,
        depth: usize,
    ) -> Result<(), String> {
        let FireBytecodeFunction {
            bytecode,
            positions,
            consts,
            using_values,
            params,
        } = function;

        let (kind, count) = match params {
            FireBytecodeFunctionParams::Fixed(count) => (PARAMS_FIXED, *count),
            FireBytecodeFunctionParams::Variadic(count) => (PARAMS_VARIADIC, *count),
        };

        out.u8(kind);
        out.size(count)?;
        self.code(out, bytecode, positions, consts, using_values, depth)
    }

    fn operation(
        &mut self,
        out: &mut AxolWriter,
        operation: &FireBytecodeOperation,
        depth: usize,
    ) -> Result<(), String> {
        let FireBytecodeOperation {
            bytecode,
            positions,
            consts,
            using_values,
        } = operation;

        self.code(out, bytecode, positions, consts, using_values, depth)
    }

    fn code(
        &mut self,
        out: &mut AxolWriter,
        bytecode: &[FireInstruction],
        positions: &[FirePosition],
        consts: &[FireValue],
        using_values: &[FireHeapPtr],
        depth: usize,
    ) -> Result<(), String> {
        if !using_values.is_empty() {
            return Err("a function keeps values of its own".to_string());
        }

        if positions.len() != bytecode.len() {
            return Err("a function has instructions without a position".to_string());
        }

        out.size(consts.len())?;

        for constant in consts {
            self.constant(out, constant, depth)?;
        }

        out.size(bytecode.len())?;

        for instruction in bytecode {
            let (number, operand) = instruction_parts(instruction);

            out.u8(number);

            match operand {
                Operand::None => {}
                Operand::Count(value) | Operand::Const(value) | Operand::Jump(value) => {
                    out.size(value)?
                }
                Operand::Name(name) => out.size(self.name(name)?)?,
                Operand::Global(ptr) => out.size(self.global(ptr)?)?,
            }
        }

        for position in positions {
            // Without the id: the file is the one the code is in.
            let FirePosition {
                id: _,
                line,
                column,
                length,
            } = position;

            out.size(*line)?;
            write_optional(out, *column)?;
            write_optional(out, *length)?;
        }

        Ok(())
    }

    fn constant(
        &mut self,
        out: &mut AxolWriter,
        value: &FireValue,
        depth: usize,
    ) -> Result<(), String> {
        let depth = depth + 1;

        if depth > MAX_DEPTH {
            return Err(format!(
                "more than {MAX_DEPTH} functions one inside the other"
            ));
        }

        match value {
            FireValue::Cell(cell) => match cell {
                FireCell::Nil => out.u8(CONST_NIL),

                FireCell::Int(value) => {
                    out.u8(CONST_INT);
                    out.u64(*value as i64 as u64);
                }

                FireCell::Uint(value) => {
                    out.u8(CONST_UINT);
                    out.u64(*value as u64);
                }

                FireCell::Float32(value) => {
                    out.u8(CONST_FLOAT32);
                    out.u32(value.to_bits());
                }

                FireCell::Float64(value) => {
                    out.u8(CONST_FLOAT64);
                    out.u64(value.to_bits());
                }

                FireCell::Byte(value) => {
                    out.u8(CONST_BYTE);
                    out.u8(*value);
                }

                FireCell::Bool(value) => {
                    out.u8(CONST_BOOL);
                    out.bool(*value);
                }

                FireCell::Reference(ptr) => {
                    return Err(format!("a constant is a reference to value #{}", ptr.0));
                }
            },

            FireValue::Box(value) => match value {
                FireBox::Type(value) => match type_number(value) {
                    Some(number) => {
                        out.u8(CONST_TYPE);
                        out.u8(number);
                    }
                    None => return Err("a constant is a declared type".to_string()),
                },

                FireBox::Function(FireFunction::Bytecode(function)) => {
                    out.u8(CONST_FUNCTION);
                    self.function(out, function, depth)?;
                }

                FireBox::Operation(FireOperation::Bytecode(operation)) => {
                    out.u8(CONST_OPERATION);
                    self.operation(out, operation, depth)?;
                }

                FireBox::Function(FireFunction::Native(_))
                | FireBox::Operation(FireOperation::Native(_)) => {
                    return Err("a constant is a native function".to_string());
                }

                FireBox::String(_)
                | FireBox::Object(_)
                | FireBox::Vector(_)
                | FireBox::Map(_)
                | FireBox::Module(_)
                | FireBox::Thread(_) => {
                    return Err("a constant is of a kind that has no format".to_string());
                }
            },
        }

        Ok(())
    }
}

/// 0 is nothing, and any other number is one more than the value.
fn write_optional(out: &mut AxolWriter, value: Option<usize>) -> Result<(), String> {
    out.size(match value {
        Some(value) => value.saturating_add(1),
        None => 0,
    })
}

fn read_optional(reader: &mut AxolReader) -> Result<Option<usize>, AxolDamage> {
    Ok(reader.size()?.checked_sub(1))
}

// ======================
// Decoding
// ======================

/// The unit that `encode_unit` wrote, as if Fire had just loaded it with
/// `prelude`: its init did not run. `source_id` is the one of its positions.
pub fn decode_unit(
    fire: &mut FireEnv,
    bytes: &[u8],
    prelude: &FireUnit,
    source_id: usize,
) -> Result<FireUnit, AxolDamage> {
    let mut reader = AxolReader::new(bytes);
    let mut names = Vec::new();

    for _ in 0..reader.size()? {
        names.push(fire.ensure_pooled_name_ptr(reader.text()?));
    }

    let mut own = HashMap::new();
    let mut globals = Vec::new();

    for _ in 0..reader.size()? {
        let name = *item(&names, reader.size()?, "name")?;
        let bits = reader.u8()?;

        if bits & !(GLOBAL_MUTABLE | GLOBAL_UNINITIALIZED) != 0 {
            return Err(format!("unknown kind of global {bits}"));
        }

        let ptr = fire.create_heap_value(FireValue::Cell(FireCell::Nil));

        if bits & GLOBAL_UNINITIALIZED != 0 {
            let text = fire.get_pooled_name(name).cloned().unwrap_or_default();
            fire.mark_uninitialized_global(ptr, text);
        }

        let global = if bits & GLOBAL_MUTABLE != 0 {
            FireBinded::Mutable(ptr)
        } else {
            FireBinded::Immutable(ptr)
        };

        globals.push(ptr);
        own.insert(name, global);
    }

    for _ in 0..reader.size()? {
        let name = *item(&names, reader.size()?, "name")?;

        match prelude.get_global_ptr(name) {
            Some(ptr) => globals.push(ptr),

            None => {
                return Err(format!(
                    "it uses '{}', which this version does not have",
                    fire.get_pooled_name(name).map_or("", String::as_str)
                ));
            }
        }
    }

    let mut decoder = Decoder {
        reader,
        names,
        globals,
        source_id,
    };

    let init = decoder.function(0)?;
    decoder.reader.finish()?;

    let init = fire.create_heap_value(FireValue::Box(FireBox::Function(init)));

    // What Fire does with what it loads: the program reaches these through
    // the unit, so the collector must not free them.
    fire.pinned_mut().insert(init);
    fire.pinned_mut()
        .extend(own.values().map(|global| *global.value()));

    // For its hooks, not its globals.
    let mut unit = FireUnit::empty(init);
    unit.use_unit(prelude);
    *unit.globals_mut() = own;

    Ok(unit)
}

struct Decoder<'a> {
    reader: AxolReader<'a>,
    names: Vec<FireNamePoolPtr>,
    globals: Vec<FireHeapPtr>,
    source_id: usize,
}

struct Code {
    bytecode: Vec<FireInstruction>,
    positions: Vec<FirePosition>,
    consts: Vec<FireValue>,
}

impl Decoder<'_> {
    fn function(&mut self, depth: usize) -> Result<FireFunction, AxolDamage> {
        let kind = self.reader.u8()?;
        let count = self.reader.size()?;

        let params = match kind {
            PARAMS_FIXED => FireBytecodeFunctionParams::Fixed(count),
            PARAMS_VARIADIC => FireBytecodeFunctionParams::Variadic(count),
            _ => return Err(format!("unknown kind of parameters {kind}")),
        };

        let Code {
            bytecode,
            positions,
            consts,
        } = self.code(depth)?;

        Ok(FireFunction::Bytecode(FireBytecodeFunction {
            bytecode,
            positions,
            consts,
            using_values: Vec::new(),
            params,
        }))
    }

    fn operation(&mut self, depth: usize) -> Result<FireOperation, AxolDamage> {
        let Code {
            bytecode,
            positions,
            consts,
        } = self.code(depth)?;

        Ok(FireOperation::Bytecode(FireBytecodeOperation {
            bytecode,
            positions,
            consts,
            using_values: Vec::new(),
        }))
    }

    fn code(&mut self, depth: usize) -> Result<Code, AxolDamage> {
        let mut consts = Vec::new();

        for _ in 0..self.reader.size()? {
            consts.push(self.constant(depth)?);
        }

        let count = self.reader.size()?;
        let mut bytecode = Vec::new();

        for _ in 0..count {
            bytecode.push(self.instruction(consts.len(), count)?);
        }

        let mut positions = Vec::new();

        for _ in 0..count {
            let line = self.reader.size()?;
            let column = read_optional(&mut self.reader)?;
            let length = read_optional(&mut self.reader)?;

            positions.push(FirePosition::new(self.source_id, line, column).with_length(length));
        }

        Ok(Code {
            bytecode,
            positions,
            consts,
        })
    }

    fn constant(&mut self, depth: usize) -> Result<FireValue, AxolDamage> {
        let depth = depth + 1;

        if depth > MAX_DEPTH {
            return Err("too many functions one inside the other".to_string());
        }

        let reader = &mut self.reader;

        let cell = match reader.u8()? {
            CONST_NIL => FireCell::Nil,

            CONST_INT => {
                let value = reader.u64()? as i64;

                match isize::try_from(value) {
                    Ok(value) => FireCell::Int(value),
                    Err(_) => return Err(format!("{value} is too big for this system")),
                }
            }

            CONST_UINT => {
                let value = reader.u64()?;

                match usize::try_from(value) {
                    Ok(value) => FireCell::Uint(value),
                    Err(_) => return Err(format!("{value} is too big for this system")),
                }
            }

            CONST_FLOAT32 => FireCell::Float32(f32::from_bits(reader.u32()?)),
            CONST_FLOAT64 => FireCell::Float64(f64::from_bits(reader.u64()?)),
            CONST_BYTE => FireCell::Byte(reader.u8()?),
            CONST_BOOL => FireCell::Bool(reader.bool()?),

            CONST_TYPE => {
                let value = type_of_number(reader.u8()?)?;
                return Ok(FireValue::Box(FireBox::Type(value)));
            }

            CONST_FUNCTION => {
                return Ok(FireValue::Box(FireBox::Function(self.function(depth)?)));
            }

            CONST_OPERATION => {
                return Ok(FireValue::Box(FireBox::Operation(self.operation(depth)?)));
            }

            other => return Err(format!("unknown constant {other}")),
        };

        Ok(FireValue::Cell(cell))
    }

    fn name(&mut self) -> Result<FireNamePoolPtr, AxolDamage> {
        item(&self.names, self.reader.size()?, "name").copied()
    }

    fn global(&mut self) -> Result<FireHeapPtr, AxolDamage> {
        item(&self.globals, self.reader.size()?, "global").copied()
    }

    /// A jump of a function with `count` instructions.
    fn jump(&mut self, count: usize) -> Result<usize, AxolDamage> {
        match self.reader.size()? {
            target if target <= count => Ok(target),
            target => Err(format!(
                "jump to instruction {target}, which does not exist"
            )),
        }
    }

    /// The numbers are the ones of `instruction_parts`.
    fn instruction(
        &mut self,
        consts: usize,
        instructions: usize,
    ) -> Result<FireInstruction, AxolDamage> {
        use FireInstruction as I;

        Ok(match self.reader.u8()? {
            1 => match self.reader.size()? {
                index if index < consts => I::PushConst(index),
                index => return Err(format!("constant {index} does not exist")),
            },
            2 => I::PushLocal(self.reader.size()?),
            3 => I::ReserveLocal(self.reader.size()?),
            4 => I::StoreLocal(self.reader.size()?),
            5 => I::BindLocal(self.reader.size()?),
            6 => I::PushHeap(self.global()?),
            7 => I::PushHeapRef(self.global()?),
            8 => I::StoreHeap,
            9 => I::PushString(self.name()?),
            10 => I::CreateEmptyModule,
            11 => I::CreateVector(self.reader.size()?),
            12 => I::CreateSuperType(self.reader.size()?),
            13 => I::CreateMap(self.reader.size()?),
            14 => I::CreateTypedObject,
            15 => I::Convert,
            16 => I::Duplicate,
            17 => I::Pop,
            18 => I::Swap,
            19 => I::Add,
            20 => I::Subtract,
            21 => I::Multiply,
            22 => I::Divide,
            23 => I::Power,
            24 => I::Remainder,
            25 => I::Negate,
            26 => I::Concat,
            27 => I::And,
            28 => I::Or,
            29 => I::Not,
            30 => I::Equals,
            31 => I::NotEquals,
            32 => I::GreaterThan,
            33 => I::GreaterEqualsThan,
            34 => I::LessThan,
            35 => I::LessEqualsThan,
            36 => I::OperationCall,
            37 => I::TryOperationCall,
            38 => I::FunctionCall(self.reader.size()?),
            39 => I::FunctionCallSpread(self.reader.size()?),
            40 => I::TryFunctionCall(self.reader.size()?),
            41 => I::TryFunctionCallSpread(self.reader.size()?),
            42 => I::GetIndex,
            43 => I::SetIndex,
            44 => I::CheckIndexTarget,
            45 => I::GetAttribute(self.name()?),
            46 => I::SetAttribute(self.name()?),
            47 => I::SetConstAttribute(self.name()?),
            48 => I::InitField(self.name()?),
            49 => I::GetMember(self.name()?),
            50 => I::SetMember(self.name()?),
            51 => I::SetConstMember(self.name()?),
            52 => I::Jump(self.jump(instructions)?),
            53 => I::JumpIfTrue(self.jump(instructions)?),
            54 => I::JumpIfFalse(self.jump(instructions)?),
            55 => I::IterStart,
            56 => I::IterNext,
            57 => I::IterKey,
            58 => I::IterValue,
            59 => I::Return,
            other => return Err(format!("unknown instruction {other}")),
        })
    }
}

fn item<'a, T>(items: &'a [T], index: usize, what: &str) -> Result<&'a T, AxolDamage> {
    match items.get(index) {
        Some(item) => Ok(item),
        None => Err(format!("{what} {index} does not exist")),
    }
}
