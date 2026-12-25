//! The `channels` module: queues that threads use to pass values to each other.
//!
//! A channel is an object like the ones of `collections`, with its items in the
//! same buffer as a `Deque`. A thread that waits for an item waits for the
//! object itself (Fire's `wait_for_resource`): `send` wakes one of them and
//! `close` all.

use fire::prelude::*;

use crate::standard::collections::container::*;
use crate::standard::collections::ring::*;
use crate::standard::thread::expect_can_wait;
use crate::standard::utils::*;

const FIELDS: [&str; 4] = [ITEMS_FIELD, HEAD_FIELD, LEN_FIELD, CLOSED_FIELD];

#[derive(Clone, Copy)]
struct Channel {
    container: AxolContainer,
    ring: AxolRing,
    closed: FireNamePoolPtr,
}

type Method = fn(&mut FireNativeFunctionCallContext, Channel) -> Result<FireBindedCell, FireError>;

pub fn setup(fire: &mut FireEnv) -> Result<FireUnit, FireError> {
    let mut module = FireUnit::library();

    let channel = Channel {
        container: AxolContainer::new(fire, &mut module, CHANNEL, &FIELDS),
        ring: AxolRing::new(fire),
        closed: fire.ensure_pooled_name_ptr(CLOSED_FIELD.to_string()),
    };

    let methods: [(&str, Method); 6] = [
        ("send", send),
        ("receive", receive),
        ("try_receive", try_receive),
        ("close", close),
        ("is_closed", is_closed),
        ("len", len),
    ];

    for (name, method) in methods {
        add_method(fire, channel.container.type_ptr, name, move |ctx| {
            method(ctx, channel)
        });
    }

    match module.register_immutable_native_function(fire, "new", move |ctx| new(ctx, channel)) {
        Ok(()) => Ok(module),
        Err(e) => Err(e),
    }
}

/// `channels:new()`.
fn new(
    ctx: &mut FireNativeFunctionCallContext,
    channel: Channel,
) -> Result<FireBindedCell, FireError> {
    match expect_no_args(ctx, "channels:new") {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let mut fields = AxolRing::fields(ctx, Vec::new());
    fields.push((CLOSED_FIELD, bool_cell(false)));

    new_typed_object(ctx, channel.container.type_ptr, fields)
}

impl Channel {
    fn is_closed(self, ctx: &FireNativeFunctionCallContext, object: FireHeapPtr) -> bool {
        matches!(field(ctx, object, self.closed), Some(FireCell::Bool(true)))
    }
}

/// `c.send(x)`: `x` goes to the end, and one of the threads that wait wakes up.
fn send(
    ctx: &mut FireNativeFunctionCallContext,
    channel: Channel,
) -> Result<FireBindedCell, FireError> {
    let name = "channels:Channel.send";

    let object = match channel.container.receiver_mut(ctx, name, 1) {
        Ok(object) => object,
        Err(e) => return Err(e),
    };

    let item = arg(ctx, 1);

    if matches!(item, FireCell::Nil) {
        return Err(fail(format!(
            "{name}() can't send nil: it is what receive() gives when the channel is closed"
        )));
    }

    if channel.is_closed(ctx, object) {
        return Err(fail(format!("{name}() called on a closed channel")));
    }

    match channel
        .ring
        .push_back(ctx, name, object, FireBinded::Mutable(item))
    {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    match ctx.env_mut().wake_thread(object) {
        Ok(_) => nil(),
        Err(e) => Err(e),
    }
}

/// `c.receive()`: the first item, taken out. While there is none, the thread
/// waits; if the channel is closed, `nil`.
///
/// A thread that waited is called here again, from the start: nothing before
/// the wait may have an effect. Another thread may have taken the item that
/// woke it, and then it waits again.
fn receive(
    ctx: &mut FireNativeFunctionCallContext,
    channel: Channel,
) -> Result<FireBindedCell, FireError> {
    let name = "channels:Channel.receive";

    let object = match channel.container.receiver_mut(ctx, name, 0) {
        Ok(object) => object,
        Err(e) => return Err(e),
    };

    match channel.ring.pop_front(ctx, name, object) {
        Ok(Some(item)) => return Ok(item),
        Ok(None) => {}
        Err(e) => return Err(e),
    }

    if channel.is_closed(ctx, object) {
        return nil();
    }

    match expect_can_wait(ctx, name) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    match ctx.wait_for_resource(object) {
        // Ignored: `receive` is called again.
        Ok(()) => nil(),
        Err(e) => Err(e),
    }
}

/// `c.try_receive()`: the first item, taken out, or `nil`. Never waits.
fn try_receive(
    ctx: &mut FireNativeFunctionCallContext,
    channel: Channel,
) -> Result<FireBindedCell, FireError> {
    let name = "channels:Channel.try_receive";

    let object = match channel.container.receiver_mut(ctx, name, 0) {
        Ok(object) => object,
        Err(e) => return Err(e),
    };

    match channel.ring.pop_front(ctx, name, object) {
        Ok(Some(item)) => Ok(item),
        Ok(None) => nil(),
        Err(e) => Err(e),
    }
}

/// `c.close()`: nothing else can be sent, and every thread that waits wakes up.
/// Closing twice does nothing.
fn close(
    ctx: &mut FireNativeFunctionCallContext,
    channel: Channel,
) -> Result<FireBindedCell, FireError> {
    let name = "channels:Channel.close";

    let object = match channel.container.receiver_mut(ctx, name, 0) {
        Ok(object) => object,
        Err(e) => return Err(e),
    };

    match set_field(ctx, object, channel.closed, bool_cell(true)) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    match ctx.env_mut().wake_threads(object) {
        Ok(_) => nil(),
        Err(e) => Err(e),
    }
}

/// `c.is_closed()`: there may still be items to receive.
fn is_closed(
    ctx: &mut FireNativeFunctionCallContext,
    channel: Channel,
) -> Result<FireBindedCell, FireError> {
    match channel
        .container
        .receiver(ctx, "channels:Channel.is_closed", 0)
    {
        Ok(object) => Ok(bool_cell(channel.is_closed(ctx, object))),
        Err(e) => Err(e),
    }
}

/// `c.len()`: how many items were sent and not received yet.
fn len(
    ctx: &mut FireNativeFunctionCallContext,
    channel: Channel,
) -> Result<FireBindedCell, FireError> {
    let name = "channels:Channel.len";

    let object = match channel.container.receiver(ctx, name, 0) {
        Ok(object) => object,
        Err(e) => return Err(e),
    };

    match channel.ring.len(ctx, name, object) {
        Ok(len) => Ok(int_cell(usize_to_int(len))),
        Err(e) => Err(e),
    }
}
