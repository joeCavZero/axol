//! The `random` module.
//!
//! **Not cryptographic.** The generator is xoshiro256** (Blackman and
//! Vigna): fast and statistically good, but its output can be predicted
//! from a few values. Never use it for keys, tokens or passwords.
//!
//! Without `random:seed(n)`, the state is seeded once per process from the
//! randomness the Rust std uses for `HashMap` (`RandomState`), the clock and
//! the process id, expanded with splitmix64. `random:seed(n)` makes the
//! sequence deterministic.
//!
//! `int`, `uint` and `bool` are Fire keywords and cannot name a module
//! member, so the functions are `random:integer`, `random:unsigned` and
//! `random:boolean`.
//!
//! Ranges are inclusive on both ends and unbiased (Lemire's multiply and
//! reject, never a plain `%`).

use std::cell::RefCell;
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::time::{SystemTime, UNIX_EPOCH};

use fire::prelude::*;

use crate::standard::utils::*;

pub fn setup(fire: &mut FireEnv) -> Result<FireUnit, FireError> {
    let mut module = FireUnit::library();

    let functions: [(&str, AxolNativeFunction); 8] = [
        ("seed", seed),
        ("integer", integer),
        ("unsigned", unsigned),
        ("float", float),
        ("boolean", boolean),
        ("bytes", bytes),
        ("choice", choice),
        ("shuffle", shuffle),
    ];

    match register_functions(fire, &mut module, &functions) {
        Ok(()) => Ok(module),
        Err(e) => Err(e),
    }
}

// ======================
// Generator
// ======================

/// splitmix64: expands one `u64` into a sequence, used to fill the
/// xoshiro state from a seed.
struct SplitMix64(u64);

impl SplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);

        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);

        z ^ (z >> 31)
    }
}

/// xoshiro256**.
struct Xoshiro256 {
    s: [u64; 4],
}

impl Xoshiro256 {
    fn from_seed(seed: u64) -> Self {
        let mut mix = SplitMix64(seed);

        // splitmix64 never yields four zero words in a row, so the state is
        // never all zero (the one state xoshiro cannot leave).
        Self {
            s: [mix.next(), mix.next(), mix.next(), mix.next()],
        }
    }

    fn from_entropy() -> Self {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u64(0x5eed);

        let nanos = match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(elapsed) => elapsed.as_nanos() as u64,
            Err(_) => 0,
        };

        let seed = hasher.finish() ^ nanos.rotate_left(32) ^ u64::from(std::process::id());

        Self::from_seed(seed)
    }

    fn next(&mut self) -> u64 {
        let s = &mut self.s;
        let result = s[1].wrapping_mul(5).rotate_left(7).wrapping_mul(9);
        let t = s[1] << 17;

        s[2] ^= s[0];
        s[3] ^= s[1];
        s[1] ^= s[2];
        s[0] ^= s[3];
        s[2] ^= t;
        s[3] = s[3].rotate_left(45);

        result
    }

    /// A uniform value in `[0, n)`, `n > 0` (Lemire's method: multiply,
    /// and reject the few low products that would bias the result).
    fn below(&mut self, n: u64) -> u64 {
        let mut m = u128::from(self.next()) * u128::from(n);
        let mut low = m as u64;

        if low < n {
            let threshold = n.wrapping_neg() % n;

            while low < threshold {
                m = u128::from(self.next()) * u128::from(n);
                low = m as u64;
            }
        }

        (m >> 64) as u64
    }

    /// A uniform value in `[0, span]`, inclusive. A span of `u64::MAX` is
    /// the whole range.
    fn up_to(&mut self, span: u64) -> u64 {
        match span.checked_add(1) {
            Some(n) => self.below(n),
            None => self.next(),
        }
    }

    /// A uniform `int` in `[min, max]`, `min <= max`.
    fn int_between(&mut self, min: isize, max: isize) -> isize {
        let span = (max as i64).wrapping_sub(min as i64) as u64;

        (min as i64).wrapping_add(self.up_to(span) as i64) as isize
    }

    /// A uniform `f64` in `[0, 1)` with 53 random bits.
    fn float(&mut self) -> f64 {
        (self.next() >> 11) as f64 * (1.0 / (1u64 << 53) as f64)
    }
}

thread_local! {
    static RNG: RefCell<Option<Xoshiro256>> = const { RefCell::new(None) };
}

/// Runs `f` with the generator, seeding it from entropy on first use.
fn with_rng<R>(f: impl FnOnce(&mut Xoshiro256) -> R) -> R {
    RNG.with(|cell| {
        let mut rng = cell.borrow_mut();

        let rng = rng.get_or_insert_with(Xoshiro256::from_entropy);

        f(rng)
    })
}

// ======================
// Functions
// ======================

/// `random:seed(n)`: restarts the sequence from `n` (`int` or `uint`).
fn seed(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "random:seed";

    match expect_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let seed = match arg(ctx, 0) {
        FireCell::Int(value) => value as u64,
        FireCell::Uint(value) => value as u64,
        _ => return Err(arg_error(ctx, name, 0, "an int or a uint")),
    };

    RNG.with(|cell| *cell.borrow_mut() = Some(Xoshiro256::from_seed(seed)));

    nil()
}

/// `random:integer(min, max)`: an `int` in `[min, max]`.
fn integer(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "random:integer";

    match expect_args(ctx, name, 2) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let min = match arg_int(ctx, name, 0) {
        Ok(value) => value,
        Err(e) => return Err(e),
    };

    let max = match arg_int(ctx, name, 1) {
        Ok(value) => value,
        Err(e) => return Err(e),
    };

    if min > max {
        return Err(fail(format!(
            "{name}() expected min <= max, got {min} and {max}"
        )));
    }

    Ok(int_cell(with_rng(|rng| rng.int_between(min, max))))
}

/// `random:unsigned(min, max)`: a `uint` in `[min, max]`.
fn unsigned(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "random:unsigned";

    match expect_args(ctx, name, 2) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let min = match arg_uint(ctx, name, 0) {
        Ok(value) => value,
        Err(e) => return Err(e),
    };

    let max = match arg_uint(ctx, name, 1) {
        Ok(value) => value,
        Err(e) => return Err(e),
    };

    if min > max {
        return Err(fail(format!(
            "{name}() expected min <= max, got {min} and {max}"
        )));
    }

    let offset = with_rng(|rng| rng.up_to((max - min) as u64));

    Ok(uint_cell(min + offset as usize))
}

/// `random:float()`: an `f64` in `[0, 1)`.
fn float(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match expect_no_args(ctx, "random:float") {
        Ok(()) => Ok(f64_cell(with_rng(|rng| rng.float()))),
        Err(e) => Err(e),
    }
}

/// `random:boolean()`.
fn boolean(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match expect_no_args(ctx, "random:boolean") {
        Ok(()) => Ok(bool_cell(with_rng(|rng| rng.next() >> 63 == 1))),
        Err(e) => Err(e),
    }
}

/// `random:bytes(n)`: a vec of `n` random bytes.
fn bytes(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "random:bytes";

    match expect_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let n = match arg_non_negative_int(ctx, name, 0) {
        Ok(n) => n,
        Err(e) => return Err(e),
    };

    let values = with_rng(|rng| {
        let mut values = Vec::with_capacity(n);

        while values.len() < n {
            for byte in rng.next().to_le_bytes() {
                if values.len() < n {
                    values.push(byte);
                }
            }
        }

        values
    });

    Ok(bytes_cell(ctx, &values))
}

/// `random:choice(v)`: a random item of `v`. An empty vec is an error, not
/// `nil`, since `nil` can be an item.
fn choice(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "random:choice";

    match expect_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let items = match arg_vec(ctx, name, 0) {
        Ok(items) => items,
        Err(e) => return Err(e),
    };

    if items.is_empty() {
        return Err(fail(format!("{name}() cannot choose from an empty vec")));
    }

    let index = with_rng(|rng| rng.below(items.len() as u64)) as usize;

    Ok(items[index].clone())
}

/// `random:shuffle(v)`: a new vec with the items of `v` in random order
/// (Fisher-Yates). `v` itself does not change.
fn shuffle(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "random:shuffle";

    match expect_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let mut items = match arg_vec(ctx, name, 0) {
        Ok(items) => items,
        Err(e) => return Err(e),
    };

    with_rng(|rng| {
        for i in (1..items.len()).rev() {
            let j = rng.below(i as u64 + 1) as usize;
            items.swap(i, j);
        }
    });

    // The items are copied into a new vector: mutable bindings, so the new
    // vec can be changed even if `v` was const.
    let items = items
        .into_iter()
        .map(|item| FireBinded::Mutable(item.value().clone()))
        .collect();

    Ok(vec_cell(ctx, items))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reference output of splitmix64 seeded with 1234567, from the
    /// authors' C implementation.
    #[test]
    fn splitmix64_reference() {
        let mut mix = SplitMix64(1234567);
        let expected = [
            6457827717110365317,
            3203168211198807973,
            9817491932198370423,
            4593380528125082431,
            16408922859458223821,
        ];

        for value in expected {
            assert_eq!(mix.next(), value);
        }
    }

    /// Reference output of xoshiro256** from the state [1, 2, 3, 4], from
    /// the authors' C implementation.
    #[test]
    fn xoshiro256_star_star_reference() {
        let mut rng = Xoshiro256 { s: [1, 2, 3, 4] };
        let expected = [
            11520,
            0,
            1509978240,
            1215971899390074240,
            1216172134540287360,
            607988272756665600,
            16172922978634559625,
            8476171486693032832,
            10595114339597558777,
            2904607092377533576,
        ];

        for value in expected {
            assert_eq!(rng.next(), value);
        }
    }

    #[test]
    fn full_int_range_has_no_overflow() {
        let mut rng = Xoshiro256::from_seed(7);
        let mut saw_negative = false;
        let mut saw_positive = false;

        for _ in 0..1000 {
            let value = rng.int_between(isize::MIN, isize::MAX);
            saw_negative |= value < 0;
            saw_positive |= value > 0;
        }

        assert!(saw_negative && saw_positive);
    }

    #[test]
    fn range_edges() {
        let mut rng = Xoshiro256::from_seed(1);

        for _ in 0..1000 {
            assert_eq!(rng.int_between(isize::MAX, isize::MAX), isize::MAX);
            assert_eq!(rng.int_between(isize::MIN, isize::MIN), isize::MIN);

            let value = rng.int_between(isize::MIN, isize::MIN + 1);
            assert!(value == isize::MIN || value == isize::MIN + 1);

            let value = rng.int_between(isize::MAX - 1, isize::MAX);
            assert!(value == isize::MAX - 1 || value == isize::MAX);

            assert!(rng.below(3) < 3);
            assert_eq!(rng.below(1), 0);
        }
    }

    #[test]
    fn below_is_unbiased_for_small_ranges() {
        let mut rng = Xoshiro256::from_seed(42);
        let mut counts = [0usize; 6];

        for _ in 0..60_000 {
            counts[rng.below(6) as usize] += 1;
        }

        for count in counts {
            assert!((9_000..11_000).contains(&count), "{counts:?}");
        }
    }

    #[test]
    fn float_is_in_unit_interval() {
        let mut rng = Xoshiro256::from_seed(3);

        for _ in 0..10_000 {
            let value = rng.float();
            assert!((0.0..1.0).contains(&value));
        }
    }
}
