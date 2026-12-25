//! A queue open at both ends: the storage of `collections:Deque` and of
//! `channels:Channel`.
//!
//! It is a circular buffer: the slots are a vector of Fire in a field of the
//! object, and where the first item is and how many there are, `int` fields.
//! The slots without an item hold `nil`, so that the garbage collector does not
//! keep what was taken out.

use fire::prelude::*;

use super::container::*;
use crate::standard::utils::*;

const FIRST_CAPACITY: usize = 4;

pub const RING_FIELDS: [&str; 3] = [ITEMS_FIELD, HEAD_FIELD, LEN_FIELD];

/// The names of the fields.
#[derive(Clone, Copy)]
pub struct AxolRing {
    items: FireNamePoolPtr,
    head: FireNamePoolPtr,
    len: FireNamePoolPtr,
}

/// What the fields of an object say.
struct State {
    /// The vector of slots.
    slots: FireHeapPtr,
    capacity: usize,

    /// The slot of the first item.
    head: usize,
    len: usize,
}

impl State {
    /// The slot of the item `index`, or of the one that would come after the
    /// last. There must be at least one slot.
    fn slot(&self, index: usize) -> usize {
        (self.head + index) % self.capacity
    }
}

impl AxolRing {
    pub fn new(fire: &mut FireEnv) -> Self {
        let mut name = |name: &str| fire.ensure_pooled_name_ptr(name.to_string());

        Self {
            items: name(ITEMS_FIELD),
            head: name(HEAD_FIELD),
            len: name(LEN_FIELD),
        }
    }

    /// The fields of a new object with `items`.
    pub fn fields(
        ctx: &mut FireNativeFunctionCallContext,
        items: Vec<FireBindedCell>,
    ) -> Vec<(&'static str, FireBindedCell)> {
        let len = usize_to_int(items.len());

        vec![
            (ITEMS_FIELD, vec_cell(ctx, items)),
            (HEAD_FIELD, int_cell(0)),
            (LEN_FIELD, int_cell(len)),
        ]
    }

    fn state(
        self,
        ctx: &FireNativeFunctionCallContext,
        method: &str,
        object: FireHeapPtr,
    ) -> Result<State, FireError> {
        let slots = match reference_field(ctx, method, object, self.items) {
            Ok(slots) => slots,
            Err(e) => return Err(e),
        };

        let capacity = match vec_at(ctx, method, slots) {
            Ok(slots) => slots.len(),
            Err(e) => return Err(e),
        };

        let head = match number_field(ctx, method, object, self.head) {
            Ok(head) => head,
            Err(e) => return Err(e),
        };

        let len = match number_field(ctx, method, object, self.len) {
            Ok(len) => len,
            Err(e) => return Err(e),
        };

        if len > capacity || head >= capacity.max(1) {
            return Err(damaged(method));
        }

        Ok(State {
            slots,
            capacity,
            head,
            len,
        })
    }

    fn save(
        self,
        ctx: &mut FireNativeFunctionCallContext,
        object: FireHeapPtr,
        head: usize,
        len: usize,
    ) -> Result<(), FireError> {
        match set_field(ctx, object, self.head, int_cell(usize_to_int(head))) {
            Ok(()) => set_field(ctx, object, self.len, int_cell(usize_to_int(len))),
            Err(e) => Err(e),
        }
    }

    pub fn len(
        self,
        ctx: &FireNativeFunctionCallContext,
        method: &str,
        object: FireHeapPtr,
    ) -> Result<usize, FireError> {
        self.state(ctx, method, object).map(|state| state.len)
    }

    /// The state with room for one more item: when all the slots are taken, there
    /// are twice as many, with the items from the first one on.
    fn state_with_room(
        self,
        ctx: &mut FireNativeFunctionCallContext,
        method: &str,
        object: FireHeapPtr,
    ) -> Result<State, FireError> {
        let state = match self.state(ctx, method, object) {
            Ok(state) => state,
            Err(e) => return Err(e),
        };

        if state.len < state.capacity {
            return Ok(state);
        }

        let capacity = (state.capacity * 2).max(FIRST_CAPACITY);

        match vec_at_mut(ctx, method, state.slots) {
            Ok(slots) => {
                slots.rotate_left(state.head);
                slots.resize(capacity, nil_cell());
            }

            Err(e) => return Err(e),
        }

        Ok(State {
            capacity,
            head: 0,
            ..state
        })
    }

    pub fn push_back(
        self,
        ctx: &mut FireNativeFunctionCallContext,
        method: &str,
        object: FireHeapPtr,
        item: FireBindedCell,
    ) -> Result<(), FireError> {
        let state = match self.state_with_room(ctx, method, object) {
            Ok(state) => state,
            Err(e) => return Err(e),
        };

        match vec_at_mut(ctx, method, state.slots) {
            Ok(slots) => slots[state.slot(state.len)] = item,
            Err(e) => return Err(e),
        }

        self.save(ctx, object, state.head, state.len + 1)
    }

    pub fn push_front(
        self,
        ctx: &mut FireNativeFunctionCallContext,
        method: &str,
        object: FireHeapPtr,
        item: FireBindedCell,
    ) -> Result<(), FireError> {
        let state = match self.state_with_room(ctx, method, object) {
            Ok(state) => state,
            Err(e) => return Err(e),
        };

        let head = state.slot(state.capacity - 1);

        match vec_at_mut(ctx, method, state.slots) {
            Ok(slots) => slots[head] = item,
            Err(e) => return Err(e),
        }

        self.save(ctx, object, head, state.len + 1)
    }

    /// Takes the first item out; `None` if there is none.
    pub fn pop_front(
        self,
        ctx: &mut FireNativeFunctionCallContext,
        method: &str,
        object: FireHeapPtr,
    ) -> Result<Option<FireBindedCell>, FireError> {
        let state = match self.state(ctx, method, object) {
            Ok(state) if state.len == 0 => return Ok(None),
            Ok(state) => state,
            Err(e) => return Err(e),
        };

        self.take(ctx, method, object, &state, 0, state.slot(1))
    }

    /// Takes the last item out; `None` if there is none.
    pub fn pop_back(
        self,
        ctx: &mut FireNativeFunctionCallContext,
        method: &str,
        object: FireHeapPtr,
    ) -> Result<Option<FireBindedCell>, FireError> {
        let state = match self.state(ctx, method, object) {
            Ok(state) if state.len == 0 => return Ok(None),
            Ok(state) => state,
            Err(e) => return Err(e),
        };

        self.take(ctx, method, object, &state, state.len - 1, state.head)
    }

    /// Takes the item `index`, one of the two ends, out. The first one is then
    /// in the slot `head`.
    fn take(
        self,
        ctx: &mut FireNativeFunctionCallContext,
        method: &str,
        object: FireHeapPtr,
        state: &State,
        index: usize,
        head: usize,
    ) -> Result<Option<FireBindedCell>, FireError> {
        let item = match vec_at_mut(ctx, method, state.slots) {
            Ok(slots) => std::mem::replace(&mut slots[state.slot(index)], nil_cell()),
            Err(e) => return Err(e),
        };

        match self.save(ctx, object, head, state.len - 1) {
            Ok(()) => Ok(Some(item)),
            Err(e) => Err(e),
        }
    }

    /// The item `index`, from the front; `None` if there are not that many.
    pub fn get(
        self,
        ctx: &FireNativeFunctionCallContext,
        method: &str,
        object: FireHeapPtr,
        index: usize,
    ) -> Result<Option<FireBindedCell>, FireError> {
        let state = match self.state(ctx, method, object) {
            Ok(state) if index >= state.len => return Ok(None),
            Ok(state) => state,
            Err(e) => return Err(e),
        };

        match vec_at(ctx, method, state.slots) {
            Ok(slots) => Ok(Some(slots[state.slot(index)].clone())),
            Err(e) => Err(e),
        }
    }

    /// Every item, from the front to the back.
    pub fn values(
        self,
        ctx: &FireNativeFunctionCallContext,
        method: &str,
        object: FireHeapPtr,
    ) -> Result<Vec<FireBindedCell>, FireError> {
        let state = match self.state(ctx, method, object) {
            Ok(state) => state,
            Err(e) => return Err(e),
        };

        match vec_at(ctx, method, state.slots) {
            Ok(slots) => Ok((0..state.len)
                .map(|index| slots[state.slot(index)].clone())
                .collect()),
            Err(e) => Err(e),
        }
    }

    pub fn clear(
        self,
        ctx: &mut FireNativeFunctionCallContext,
        method: &str,
        object: FireHeapPtr,
    ) -> Result<(), FireError> {
        let state = match self.state(ctx, method, object) {
            Ok(state) => state,
            Err(e) => return Err(e),
        };

        match vec_at_mut(ctx, method, state.slots) {
            Ok(slots) => *slots = Vec::new(),
            Err(e) => return Err(e),
        }

        self.save(ctx, object, 0, 0)
    }
}
