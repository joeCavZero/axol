//! The methods of vectors.
//!
//! The ones that change the vector go through `items_mut`, which refuses a
//! frozen one. The ones that take a function walk a copy of the items made
//! when the method is called, so the function can change or freeze the
//! vector.

use std::cmp::Ordering;

use fire::prelude::*;

use super::callback::{AxolCallback, with_roots};
use super::*;

pub const METHODS: [AxolMethod; 30] = [
    ("len", len),
    ("is_empty", is_empty),
    ("first", first),
    ("last", last),
    ("push", push),
    ("insert", insert),
    ("clear", clear),
    ("extend", extend),
    ("sort", sort),
    ("sort_by", sort_by),
    ("reverse", reverse),
    ("pop", pop),
    ("remove", remove),
    ("slice", slice),
    ("copy", copy),
    ("concat", concat),
    ("join", join),
    ("contains", contains),
    ("index_of", index_of),
    ("sum", sum),
    ("min", min),
    ("max", max),
    ("transform", transform),
    ("filter", filter),
    ("reduce", reduce),
    ("some", some),
    ("all", all),
    ("find", find),
    ("freeze", freeze),
    ("is_frozen", is_frozen),
];

/// Checks the arity and gives the receiver's items.
fn items_with_args<'a>(
    ctx: &'a FireNativeFunctionCallContext,
    name: &str,
    args: usize,
) -> Result<&'a [FireBindedCell], FireError> {
    match expect_method_args(ctx, name, args) {
        Ok(()) => vec_argument(ctx, name, 0),
        Err(e) => Err(e),
    }
}

/// The receiver's items, to change them; an error if it is frozen.
fn items_mut<'a>(
    ctx: &'a mut FireNativeFunctionCallContext,
) -> Result<&'a mut Vec<FireBindedCell>, FireError> {
    match ctx.get_arg_value_mut(0) {
        Ok(FireValue::Box(FireBox::Vector(vector))) => Ok(&mut vector.values),
        Ok(_) => Err(FireError::ExpectedVector),
        Err(e) => Err(e),
    }
}

fn out_of_range(name: &str, index: usize, len: usize) -> FireError {
    fail(format!(
        "{name}() index {index} is out of range for a vec of {len} items"
    ))
}

// ======================
// Access
// ======================

fn len(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match items_with_args(ctx, "len", 0) {
        Ok(items) => Ok(int_cell(usize_to_int(items.len()))),
        Err(e) => Err(e),
    }
}

fn is_empty(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match items_with_args(ctx, "is_empty", 0) {
        Ok(items) => Ok(bool_cell(items.is_empty())),
        Err(e) => Err(e),
    }
}

fn first(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match items_with_args(ctx, "first", 0) {
        Ok(items) => Ok(items.first().cloned().unwrap_or_else(nil_cell)),
        Err(e) => Err(e),
    }
}

fn last(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match items_with_args(ctx, "last", 0) {
        Ok(items) => Ok(items.last().cloned().unwrap_or_else(nil_cell)),
        Err(e) => Err(e),
    }
}

// ======================
// Changing the vector
// ======================

fn push(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match expect_method_args(ctx, "push", 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let item = FireBinded::Mutable(arg(ctx, 1));

    match items_mut(ctx) {
        Ok(items) => {
            items.push(item);
            nil()
        }

        Err(e) => Err(e),
    }
}

/// `v.insert(i, x)`: `i` may be `v.len()`, to add at the end.
fn insert(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match expect_method_args(ctx, "insert", 2) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let index = match index_argument(ctx, "insert", 1) {
        Ok(index) => index,
        Err(e) => return Err(e),
    };

    let item = FireBinded::Mutable(arg(ctx, 2));

    match items_mut(ctx) {
        Ok(items) if index > items.len() => Err(out_of_range("insert", index, items.len())),

        Ok(items) => {
            items.insert(index, item);
            nil()
        }

        Err(e) => Err(e),
    }
}

fn clear(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match expect_method_args(ctx, "clear", 0) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    match items_mut(ctx) {
        Ok(items) => {
            items.clear();
            nil()
        }

        Err(e) => Err(e),
    }
}

/// `v.extend(other)`: `other` may be `v` itself.
fn extend(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match expect_method_args(ctx, "extend", 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let other = match vec_argument(ctx, "extend", 1) {
        Ok(other) => other.to_vec(),
        Err(e) => return Err(e),
    };

    match items_mut(ctx) {
        Ok(items) => {
            items.extend(other);
            nil()
        }

        Err(e) => Err(e),
    }
}

fn reverse(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match expect_method_args(ctx, "reverse", 0) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    match items_mut(ctx) {
        Ok(items) => {
            items.reverse();
            nil()
        }

        Err(e) => Err(e),
    }
}

fn pop(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match expect_method_args(ctx, "pop", 0) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    match items_mut(ctx) {
        Ok(items) => Ok(items.pop().unwrap_or_else(nil_cell)),
        Err(e) => Err(e),
    }
}

fn remove(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match expect_method_args(ctx, "remove", 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let index = match index_argument(ctx, "remove", 1) {
        Ok(index) => index,
        Err(e) => return Err(e),
    };

    match items_mut(ctx) {
        Ok(items) if index >= items.len() => Err(out_of_range("remove", index, items.len())),
        Ok(items) => Ok(items.remove(index)),
        Err(e) => Err(e),
    }
}

// ======================
// Sorting
// ======================

/// `v.sort()`: numbers of one type, or strings (by code point). NaN goes
/// last.
fn sort(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let items = match items_with_args(ctx, "sort", 0) {
        Ok(items) => items.to_vec(),
        Err(e) => return Err(e),
    };

    // A frozen vector is an error whatever it holds.
    match items_mut(ctx) {
        Ok(_) => {}
        Err(e) => return Err(e),
    }

    let texts: Option<Vec<String>> = items
        .iter()
        .map(|item| string_of(ctx, item.value()))
        .collect();

    let sorted: Vec<FireBindedCell> = match texts {
        Some(texts) => {
            let mut keyed: Vec<_> = texts.into_iter().zip(items).collect();
            keyed.sort_by(|(left, _), (right, _)| left.cmp(right));
            keyed.into_iter().map(|(_, item)| item).collect()
        }

        None => match numbers(ctx, "sort", "numbers of one type or strings", &items) {
            Ok(mut numbers) => {
                numbers.sort_by(compare_numbers);
                numbers.into_iter().map(FireBinded::Mutable).collect()
            }

            Err(e) => return Err(e),
        },
    };

    match items_mut(ctx) {
        Ok(items) => {
            *items = sorted;
            nil()
        }

        Err(e) => Err(e),
    }
}

/// A total order, as Rust's sort requires: NaN after every other number and
/// equal to itself. Both numbers have the same type.
fn compare_numbers(left: &FireCell, right: &FireCell) -> Ordering {
    let is_nan = |cell: &FireCell| match cell {
        FireCell::Float32(value) => value.is_nan(),
        FireCell::Float64(value) => value.is_nan(),
        _ => false,
    };

    match (is_nan(left), is_nan(right)) {
        (false, false) if is_less(left, right) => Ordering::Less,
        (false, false) if is_less(right, left) => Ordering::Greater,
        (left_nan, right_nan) => left_nan.cmp(&right_nan),
    }
}

/// `v.sort_by(f, extras...)`: `f(a, b, extras...)` tells whether `a` comes
/// before `b`. The vector only changes at the end, so an error in `f` leaves
/// it as it was.
fn sort_by(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let (items, callback) = match items_and_callback(ctx, "sort_by") {
        Ok(found) => found,
        Err(e) => return Err(e),
    };

    // Before `f` runs for nothing.
    match items_mut(ctx) {
        Ok(_) => {}
        Err(e) => return Err(e),
    }

    with_roots(ctx, &items, |ctx, _| {
        let sorted = match merge_sort(items.clone(), |left, right| {
            callback.test(ctx, vec![left.clone(), right.clone()])
        }) {
            Ok(sorted) => sorted,
            Err(e) => return Err(e),
        };

        // `f` may have frozen the vector.
        match items_mut(ctx) {
            Ok(items) => {
                *items = sorted;
                nil()
            }

            Err(e) => Err(e),
        }
    })
}

/// A stable merge sort by `before(a, b)`, which may fail. It is written here
/// because Rust's own sort may panic when the order is inconsistent, and
/// `before` is a function of the program: here an inconsistent one only
/// gives an unspecified order of the same items.
fn merge_sort<T: Clone, E>(
    mut items: Vec<T>,
    mut before: impl FnMut(&T, &T) -> Result<bool, E>,
) -> Result<Vec<T>, E> {
    let mut width = 1;

    while width < items.len() {
        let mut merged = Vec::with_capacity(items.len());

        for run in items.chunks(width * 2) {
            let (mut left, mut right) = run.split_at(width.min(run.len()));

            while let (Some(first_left), Some(first_right)) = (left.first(), right.first()) {
                // The right one only goes first when it must: equal items
                // keep their order.
                match before(first_right, first_left) {
                    Ok(true) => {
                        merged.push(first_right.clone());
                        right = &right[1..];
                    }

                    Ok(false) => {
                        merged.push(first_left.clone());
                        left = &left[1..];
                    }

                    Err(e) => return Err(e),
                }
            }

            merged.extend_from_slice(left);
            merged.extend_from_slice(right);
        }

        items = merged;
        width *= 2;
    }

    Ok(items)
}

// ======================
// New values
// ======================

fn slice(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let items = match items_with_args(ctx, "slice", 2) {
        Ok(items) => items,
        Err(e) => return Err(e),
    };

    match slice_arguments(ctx, items.len(), &format!("vec of {} items", items.len())) {
        Ok((start, end)) => {
            let items = items[start..end].to_vec();

            Ok(vec_cell(ctx, items))
        }

        Err(e) => Err(e),
    }
}

fn copy(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match items_with_args(ctx, "copy", 0) {
        Ok(items) => {
            let items = items.to_vec();

            Ok(vec_cell(ctx, items))
        }

        Err(e) => Err(e),
    }
}

fn concat(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let mut items = match items_with_args(ctx, "concat", 1) {
        Ok(items) => items.to_vec(),
        Err(e) => return Err(e),
    };

    match vec_argument(ctx, "concat", 1) {
        Ok(other) => {
            items.extend_from_slice(other);
            Ok(vec_cell(ctx, items))
        }

        Err(e) => Err(e),
    }
}

/// `v.join(sep)`: every item must be a string.
fn join(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let items = match items_with_args(ctx, "join", 1) {
        Ok(items) => items,
        Err(e) => return Err(e),
    };

    let sep = match string_argument(ctx, "join", 1) {
        Ok(sep) => sep,
        Err(e) => return Err(e),
    };

    let mut parts = Vec::with_capacity(items.len());

    for (index, item) in items.iter().enumerate() {
        match string_of(ctx, item.value()) {
            Some(part) => parts.push(part),

            None => {
                return Err(fail(format!(
                    "join() expected only strings, but item {index} is {}: convert it with strings:from(x)",
                    kind_name(ctx, item.value())
                )));
            }
        }
    }

    Ok(string_cell(ctx, parts.join(&sep)))
}

// ======================
// Search
// ======================

/// The index of the first item equal to argument 1. Numbers, bools, `nil`
/// and strings are compared by value, anything else by reference. Values of
/// different types are just not equal.
fn position(ctx: &FireNativeFunctionCallContext, items: &[FireBindedCell]) -> Option<usize> {
    let wanted = arg(ctx, 1);
    let wanted_text = string_of(ctx, &wanted);

    items.iter().position(|item| {
        let item = deref_cell(ctx, item.value());

        if item.equals(&wanted) {
            return true;
        }

        match (&item, &wanted_text) {
            (FireCell::Reference(ptr), Some(wanted)) => matches!(
                ctx.get_value(*ptr),
                Some(FireValue::Box(FireBox::String(text))) if text == wanted
            ),

            _ => false,
        }
    })
}

fn contains(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match items_with_args(ctx, "contains", 1) {
        Ok(items) => Ok(bool_cell(position(ctx, items).is_some())),
        Err(e) => Err(e),
    }
}

fn index_of(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match items_with_args(ctx, "index_of", 1) {
        Ok(items) => match position(ctx, items) {
            Some(index) => Ok(int_cell(usize_to_int(index))),
            None => nil(),
        },

        Err(e) => Err(e),
    }
}

// ======================
// Numbers
// ======================

/// The items as numbers of one type; `expected` says what the method takes.
fn numbers(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    expected: &str,
    items: &[FireBindedCell],
) -> Result<Vec<FireCell>, FireError> {
    let mut numbers = Vec::with_capacity(items.len());
    let mut first_kind = None;

    for (index, item) in items.iter().enumerate() {
        let cell = deref_cell(ctx, item.value());
        let kind = kind_name(ctx, &cell);
        let first_kind = *first_kind.get_or_insert(kind);

        if kind != first_kind {
            return Err(fail(format!(
                "{name}() expected {expected}, but item 0 is {first_kind} and item {index} is {kind}"
            )));
        }

        if !matches!(kind, "int" | "uint" | "byte" | "f32" | "f64") {
            return Err(fail(format!(
                "{name}() expected {expected}, but item {index} is {kind}"
            )));
        }

        numbers.push(cell);
    }

    Ok(numbers)
}

/// `left < right`, for two numbers of the same type.
fn is_less(left: &FireCell, right: &FireCell) -> bool {
    left.less_than(right).unwrap_or(false)
}

fn sum(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let numbers = match items_with_args(ctx, "sum", 0) {
        Ok(items) => match numbers(ctx, "sum", "numbers of one type", items) {
            Ok(numbers) => numbers,
            Err(e) => return Err(e),
        },

        Err(e) => return Err(e),
    };

    let mut numbers = numbers.into_iter();
    let mut total = numbers.next().unwrap_or(FireCell::Int(0));

    for number in numbers {
        let next = match (&total, &number) {
            (FireCell::Int(a), FireCell::Int(b)) => a.checked_add(*b).map(FireCell::Int),
            (FireCell::Uint(a), FireCell::Uint(b)) => a.checked_add(*b).map(FireCell::Uint),
            (FireCell::Byte(a), FireCell::Byte(b)) => a.checked_add(*b).map(FireCell::Byte),
            (FireCell::Float32(a), FireCell::Float32(b)) => Some(FireCell::Float32(a + b)),
            (FireCell::Float64(a), FireCell::Float64(b)) => Some(FireCell::Float64(a + b)),
            _ => None,
        };

        total = match next {
            Some(next) => next,

            None => {
                return Err(fail(format!(
                    "sum() overflow: the result does not fit in {}",
                    kind_name(ctx, &total)
                )));
            }
        };
    }

    Ok(FireBinded::Mutable(total))
}

/// The number no other `comes_before`; NaN if there is one, `nil`
/// for an empty vector.
fn extreme(
    ctx: &FireNativeFunctionCallContext,
    name: &str,
    comes_before: fn(&FireCell, &FireCell) -> bool,
) -> Result<FireBindedCell, FireError> {
    let numbers = match items_with_args(ctx, name, 0) {
        Ok(items) => match numbers(ctx, name, "numbers of one type", items) {
            Ok(numbers) => numbers,
            Err(e) => return Err(e),
        },

        Err(e) => return Err(e),
    };

    // Only NaN differs from itself.
    if let Some(nan) = numbers.iter().find(|number| !number.equals(number)) {
        return Ok(FireBinded::Mutable(nan.clone()));
    }

    let found = numbers.into_iter().reduce(|best, number| {
        if comes_before(&number, &best) {
            number
        } else {
            best
        }
    });

    Ok(FireBinded::Mutable(found.unwrap_or(FireCell::Nil)))
}

fn min(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    extreme(ctx, "min", is_less)
}

fn max(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    extreme(ctx, "max", |number, best| is_less(best, number))
}

// ======================
// With a function
// ======================

/// The receiver's items and the function in argument 1, whose extra
/// arguments follow it.
fn items_and_callback(
    ctx: &FireNativeFunctionCallContext,
    name: &'static str,
) -> Result<(Vec<FireBindedCell>, AxolCallback), FireError> {
    match expect_method_args_at_least(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let callback = match AxolCallback::new(ctx, name, 1) {
        Ok(callback) => callback,
        Err(e) => return Err(e),
    };

    match vec_argument(ctx, name, 0) {
        Ok(items) => Ok((items.to_vec(), callback)),
        Err(e) => Err(e),
    }
}

/// `v.transform(f, extras...)`: what `f(item, extras...)` returns for each item.
fn transform(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let (items, callback) = match items_and_callback(ctx, "transform") {
        Ok(found) => found,
        Err(e) => return Err(e),
    };

    with_roots(ctx, &items, |ctx, roots| {
        let mut results = Vec::with_capacity(items.len());

        for item in &items {
            let result = match callback.call(ctx, vec![item.clone()]) {
                Ok(result) => result,
                Err(e) => return Err(e),
            };

            match roots.push(ctx, result.clone()) {
                Ok(()) => results.push(result),
                Err(e) => return Err(e),
            }
        }

        Ok(vec_cell(ctx, results))
    })
}

fn filter(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let (items, callback) = match items_and_callback(ctx, "filter") {
        Ok(found) => found,
        Err(e) => return Err(e),
    };

    with_roots(ctx, &items, |ctx, _| {
        let mut kept = Vec::new();

        for item in &items {
            match callback.test(ctx, vec![item.clone()]) {
                Ok(true) => kept.push(item.clone()),
                Ok(false) => {}
                Err(e) => return Err(e),
            }
        }

        Ok(vec_cell(ctx, kept))
    })
}

/// `v.reduce(initial, f, extras...)`: `f(accumulated, item, extras...)` for
/// each item, each result being the next `accumulated`.
fn reduce(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match expect_method_args_at_least(ctx, "reduce", 2) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let callback = match AxolCallback::new(ctx, "reduce", 2) {
        Ok(callback) => callback,
        Err(e) => return Err(e),
    };

    let items = match vec_argument(ctx, "reduce", 0) {
        Ok(items) => items.to_vec(),
        Err(e) => return Err(e),
    };

    with_roots(ctx, &items, |ctx, _| {
        let mut accumulated = FireBinded::Mutable(arg(ctx, 1));

        // `accumulated` needs no protection: it goes straight from one call
        // to the arguments of the next.
        for item in &items {
            accumulated = match callback.call(ctx, vec![accumulated, item.clone()]) {
                Ok(result) => result,
                Err(e) => return Err(e),
            };
        }

        Ok(accumulated)
    })
}

/// The first item for which the function returns `wanted`.
fn find_result(
    ctx: &mut FireNativeFunctionCallContext,
    name: &'static str,
    wanted: bool,
) -> Result<Option<FireBindedCell>, FireError> {
    let (items, callback) = match items_and_callback(ctx, name) {
        Ok(found) => found,
        Err(e) => return Err(e),
    };

    with_roots(ctx, &items, |ctx, _| {
        for item in &items {
            match callback.test(ctx, vec![item.clone()]) {
                Ok(result) if result == wanted => return Ok(Some(item.clone())),
                Ok(_) => {}
                Err(e) => return Err(e),
            }
        }

        Ok(None)
    })
}

fn some(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match find_result(ctx, "some", true) {
        Ok(found) => Ok(bool_cell(found.is_some())),
        Err(e) => Err(e),
    }
}

fn all(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match find_result(ctx, "all", false) {
        Ok(found) => Ok(bool_cell(found.is_none())),
        Err(e) => Err(e),
    }
}

fn find(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match find_result(ctx, "find", true) {
        Ok(found) => Ok(found.unwrap_or_else(nil_cell)),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sorted(items: &[i32], before: impl Fn(i32, i32) -> bool) -> Vec<i32> {
        merge_sort(items.to_vec(), |a, b| Ok::<_, ()>(before(*a, *b))).unwrap()
    }

    #[test]
    fn merge_sort_is_stable() {
        for len in 0..40 {
            let items: Vec<i32> = (0..len).map(|i| i * 7919 % 101).collect();
            let mut expected = items.clone();
            expected.sort_by_key(|item| item / 10);

            assert_eq!(sorted(&items, |a, b| a / 10 < b / 10), expected);
        }
    }

    #[test]
    fn merge_sort_keeps_the_items_under_an_inconsistent_order() {
        let items: Vec<i32> = (0..100).collect();

        for before in [|_, _| true, |a: i32, b: i32| (a * 31 + b * 17) % 3 == 0] {
            let mut result = sorted(&items, before);
            result.sort();
            assert_eq!(result, items);
        }
    }

    #[test]
    fn merge_sort_stops_at_an_error() {
        assert_eq!(
            merge_sort(vec![2, 1], |_, _| Err::<bool, _>("no")),
            Err("no")
        );
    }

    #[test]
    fn nan_sorts_last() {
        let mut cells = [f64::NAN, 2.0, f64::NAN, -1.0].map(FireCell::Float64);
        cells.sort_by(compare_numbers);

        assert!(matches!(cells[0], FireCell::Float64(-1.0)));
        assert!(matches!(cells[1], FireCell::Float64(2.0)));
    }
}
