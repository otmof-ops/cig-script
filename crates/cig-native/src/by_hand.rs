// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! What two bodies do about a call that one makes of the other by itself
//! ([`mod@crate::frames`]), written out in Rust.
//!
//! It is for the runtime's own tests, whose bodies are plain Rust: they have no
//! code generator at hand. A body that a generator made does the same with the
//! same words, and calls no function here. The context a test gives has to be
//! one its host keeps records for ([`Context::top`]).

use crate::frames::{Frame, Functions, HERE, IN_PLACE, NEW};
use crate::layout::{self, ARGUMENTS};
use crate::{block, value, Context, Host};

/// What every helper does before it asks its host for anything: the host is
/// made to stand at the record on top.
pub fn asks<H: Host>(ctx: &mut Context, host: &mut H) {
    // SAFETY: the record of a call, as the loader's helpers find it.
    if unsafe { (*ctx.top).marks } & HERE == 0 {
        host.stand(ctx);
    }
}

/// What the caller does before it makes a call inside calls it has in place,
/// which are at `pcs` in their callers, the outermost first: they have no frame,
/// and get a record each. `false` where there is no room for them, and nothing
/// is changed then.
pub fn goes_inside(ctx: &mut Context, pcs: &[u32]) -> bool {
    let size = layout::FRAME_SIZE;
    let last = ctx.top.wrapping_byte_add(pcs.len() * size);
    if last.cast_const() >= ctx.top_end {
        return false;
    }
    for pc in pcs {
        ctx.top = ctx.top.wrapping_byte_add(size);
        // SAFETY: a record below the end of the room.
        unsafe {
            (*ctx.top).marks = NEW | IN_PLACE | pc;
            let entered = ctx.top.byte_add(layout::FRAME_ENTERED);
            entered.cast::<i64>().write(ctx.steps_left);
        }
    }
    true
}

/// The call is over, and the `deep` it was inside of have no record any more.
pub fn comes_out(ctx: &mut Context, deep: usize) {
    ctx.top = ctx.top.wrapping_byte_sub(deep * layout::FRAME_SIZE);
}

/// A tag and a word: a value as a call hands it over.
pub type Handed = (u8, u64);

/// The first arguments of a call, null where there are fewer.
pub type Arguments = [Handed; ARGUMENTS];

/// The tags of the arguments that a call hands over, as its record says them
/// ([`Record::begins`](crate::loader::Record::begins)).
pub fn tags(args: &Arguments) -> u32 {
    u32::from_le_bytes(args.map(|(tag, _)| tag))
}

/// Whether the call that `record` is of was made by machine code, and not by the runtime on a
/// record of its own: a body that is called looks before it asks the runtime for anything.
pub fn is_by_a_body(record: *const Frame) -> bool {
    let marks = record.wrapping_byte_add(layout::FRAME_MARKS).cast::<u32>();
    // SAFETY: the record of a call that was made just now.
    unsafe { marks.read() != 0 }
}

/// What a body does that is called: function `func`'s, whose
/// `R(0)` is at `r0`, for the call that `record` is of.
/// `false` where there is no room for the call, and nothing is changed then.
pub fn enters(
    ctx: &mut Context,
    functions: &Functions,
    func: usize,
    r0: *mut u8,
    record: *mut Frame,
) -> bool {
    if record.cast_const() >= ctx.top_end {
        return false;
    }
    // SAFETY: the row of a function the table has, which nobody else is in.
    unsafe {
        let row = functions
            .first()
            .cast_mut()
            .byte_add(func * layout::FUNCTION_SIZE);
        *row.byte_add(layout::FUNCTION_CALLS) += 1;
    }
    (ctx.top, ctx.frame) = (record, r0);
    true
}

/// What the function does with the arguments it was lent, `takes` of them at most:
/// each lies in its register, with a holder of its own. A body that a generator made
/// has them where it likes, and does this only where somebody looks at the frame.
pub fn finds(ctx: &Context, args: &Arguments, takes: usize) {
    for (reg, (tag, word)) in args.iter().enumerate().take(takes) {
        if *tag >= value::OWNS {
            // SAFETY: the word is the address of a block, which whoever called
            // holds, and the count of its holders lies there.
            unsafe {
                let count = (*word as usize as *mut u8).byte_add(block::COUNT);
                *count.cast::<u64>() += 1;
            }
        }
        puts(ctx.frame, reg, (*tag, *word));
    }
}

/// The same of values that lie in no register: what the runtime lends a body.
pub fn lends<T>(args: &[T]) -> Arguments {
    let mut lent = [(value::NULL, 0); ARGUMENTS];
    for (arg, lent) in args.iter().zip(&mut lent) {
        *lent = value::taken_apart(arg);
    }
    lent
}

/// What a call gave becomes a value of the runtime's: `to`, which was null.
pub fn becomes<T>(to: &mut T, (tag, word): Handed) {
    // SAFETY: a function's result, which has a holder for whoever called.
    unsafe { value::put_together(to, tag, word) };
}

/// What the caller hands over: the first arguments, in its registers from `first` on,
/// of `takes` in all. They lie there no more, and it holds them until the call is
/// over ([`holds_again`]).
pub fn hands_over(ctx: &Context, first: usize, takes: usize) -> Arguments {
    let mut args = [(value::NULL, 0); ARGUMENTS];
    for (reg, arg) in (first..).zip(&mut args).take(takes) {
        let at = ctx.frame.wrapping_add(reg * value::SIZE);
        // SAFETY: a register of the frame that the caller has written. Its word is
        // read where the kind says that there is one.
        unsafe {
            let tag = at.byte_add(value::TAG).read();
            let word = match tag {
                value::NULL => 0,
                value::BOOL => u64::from(at.byte_add(value::PAYLOAD).read()),
                _ => at.byte_add(value::PAYLOAD).cast::<u64>().read(),
            };
            *arg = (tag, word);
            at.byte_add(value::TAG).write(value::NULL);
        }
    }
    args
}

/// The call is over, and the arguments lie in the caller's registers again.
pub fn holds_again(ctx: &Context, first: usize, takes: usize, args: &Arguments) {
    for (reg, arg) in (first..).zip(args).take(takes) {
        puts(ctx.frame, reg, *arg);
    }
}

/// None of these registers of the function whose `R(0)` the context says owns
/// anything after this: what a body sees to with those above the arguments of a call
/// it is about to make, and with all of its own before it returns. The host lets go
/// of what they held.
pub fn lets_go<H: Host>(ctx: &mut Context, host: &mut H, regs: core::ops::Range<usize>) {
    for reg in regs {
        if !is_null_now(ctx.frame, reg) {
            asks(ctx, host);
            host.clear(ctx, reg as u32);
        }
    }
}

/// What register `reg` of the function whose `R(0)` is at `r0` holds: its tag, and
/// its word where a value of that tag has one of eight bytes.
pub fn holds(r0: *const u8, reg: usize) -> (u8, u64) {
    let at = r0.wrapping_add(reg * value::SIZE);
    // SAFETY: a register of the frame, which `enters` found room for. Null and a bool
    // write less than a word.
    unsafe {
        let tag = at.byte_add(value::TAG).read();
        match tag {
            value::NULL => (tag, 0),
            value::BOOL => (tag, at.byte_add(value::PAYLOAD).read().into()),
            _ => (tag, at.byte_add(value::PAYLOAD).cast::<u64>().read()),
        }
    }
}

/// Item number `n` of the list that register `reg` of the function whose `R(0)` is at `r0`
/// holds, with a holder of its own: `None` where there are no so many, and where no list is.
pub fn item(r0: *const u8, reg: usize, n: usize) -> Option<Handed> {
    let (value::LIST, block) = holds(r0, reg) else {
        return None;
    };
    let block = block as usize as *const u8;
    // SAFETY: the register holds the list, which lies as `mod@block` says one does. Item `n`
    // is one of its own, and what that says is a block is one with a count.
    unsafe {
        let items = block.byte_add(block::LIST_ITEMS).cast::<*const u8>().read();
        // Numbers and bools that lie as such: at most one of the lengths isn't zero.
        let many = |at: usize| block.byte_add(at).cast::<u32>().read() as usize;
        if n < many(block::LIST_INTS) {
            return Some((value::INT, items.cast::<u64>().add(n).read()));
        }
        if n < many(block::LIST_FLOATS) {
            return Some((value::FLOAT, items.cast::<u64>().add(n).read()));
        }
        if n < many(block::LIST_BOOLS) {
            return Some((value::BOOL, items.add(n).read().into()));
        }
        let len = block.byte_add(block::LIST_LEN).cast::<usize>().read();
        let (tag, word) = (n < len).then(|| holds(items, n))?;
        if tag >= value::OWNS {
            let count = word as usize as *mut u8;
            let count = count.byte_add(block::COUNT).cast::<u64>();
            count.write(count.read() + 1);
        }
        Some((tag, word))
    }
}

/// Null in register `reg` of the function whose `R(0)` is at `r0`, where what
/// it held owns nothing. `false` where it does, and nothing is changed.
pub fn is_null_now(r0: *mut u8, reg: usize) -> bool {
    let at = r0.wrapping_add(reg * value::SIZE + value::TAG);
    // SAFETY: a register of the frame, which `enters` found room for.
    unsafe {
        let is_plain = at.read() < value::OWNS;
        if is_plain {
            at.write(value::NULL);
        }
        is_plain
    }
}

/// What the function's `ret` does: the value of its register `reg` is what the call
/// gives, with the holder that it has there, and the function's record is gone. What
/// any other of its `regs` registers has is let go of: nobody looks for that later.
pub fn returns<H: Host>(ctx: &mut Context, host: &mut H, reg: usize, regs: usize) -> Handed {
    let [gives, ..] = hands_over(ctx, reg, 1);
    lets_go(ctx, host, 0..regs);
    ctx.top = ctx.top.wrapping_byte_sub(layout::FRAME_SIZE);
    gives
}

/// Register `reg` of the caller gets what the call gave. What it held goes first: the
/// function's value, where it was called through one.
pub fn gets<H: Host>(ctx: &mut Context, host: &mut H, reg: usize, gives: Handed) {
    lets_go(ctx, host, reg..reg + 1);
    puts(ctx.frame, reg, gives);
}

/// What machine code finds in a function value about the call of it.
pub struct Function {
    /// The function, by its number.
    pub func: usize,
    /// How many arguments it takes.
    pub arity: u32,
}

/// The function whose value is in register `reg` of the frame at `r0`, where it
/// is one of the program whose rows `functions` has: `None` for a value of any
/// other kind, and of another program's function.
pub fn function(r0: *mut u8, reg: usize, functions: &Functions) -> Option<Function> {
    let at = r0.wrapping_add(reg * value::SIZE);
    // SAFETY: a register of the frame, whose payload is the address of a
    // function's block where the tag says so. It holds the block.
    let row = unsafe {
        if at.byte_add(value::TAG).read() != value::FUNC {
            return None;
        }
        let held = at.byte_add(value::PAYLOAD).cast::<*const u8>().read();
        held.byte_add(block::ROW).cast::<usize>().read()
    };
    let far = row.wrapping_sub(functions.first() as usize);
    let func = far / layout::FUNCTION_SIZE;
    if functions.row(func) != row || row == 0 {
        return None;
    }
    // SAFETY: a row of the table.
    let arity = unsafe {
        let row = functions.first().byte_add(far);
        row.byte_add(layout::FUNCTION_ARITY).cast::<u32>().read()
    };
    Some(Function { func, arity })
}

/// The closure in the register below the function's own, whose `R(0)` the context
/// says: where the call found it.
pub fn closure_below(ctx: &Context) -> *const u8 {
    let below = ctx.frame.wrapping_sub(value::SIZE - value::PAYLOAD);
    // SAFETY: a register of the runtime's, below the one a call of a value begins at.
    unsafe { below.cast::<*const u8>().read() }
}

/// `getup`: register `to` of the function whose `R(0)` the context says takes
/// what its `closure` captured, variable `up` of so many. `false`, with nothing
/// changed, where the value there or the one in `to` owns memory: a share is
/// counted, and what is taken out is let go of, by whoever can.
pub fn getup(ctx: &Context, closure: *const u8, to: usize, (up, ups): (usize, usize)) -> bool {
    let r0 = ctx.frame;
    let captured = closure.wrapping_byte_add(block::CAPTURED);
    // SAFETY: `closure` is the one whose function runs, with so many variables, and
    // `to` is one of the frame's. A shared variable's block lives as long as the
    // closure does.
    unsafe {
        let first = match ups {
            1 => captured,
            _ => captured.cast::<*const u8>().read(),
        };
        let mut at = first.byte_add(up * value::SIZE);
        if at.byte_add(value::TAG).read() >= block::SHARED {
            let shared = at.byte_add(value::PAYLOAD).cast::<*const u8>().read();
            at = shared.byte_add(block::SHARED_VALUE);
        }
        let to = r0.wrapping_add(to * value::SIZE);
        let owns = |at: *const u8| at.byte_add(value::TAG).read() >= value::OWNS;
        if owns(at) || owns(to) {
            return false;
        }
        core::ptr::copy(at, to, value::SIZE);
    }
    true
}

/// What a body does with a block that the runtime made for it just now
/// ([`Helpers::new_map`](crate::Helpers::new_map),
/// [`Helpers::new_list`](crate::Helpers::new_list)): `items` go into it, each a tag
/// and a word, from the first item on, and it says how many there are. Of a map it
/// says the `shape` too. Whoever calls this has counted a holder for each item that
/// owns memory, and asked for as much room.
pub fn fills(block: u64, items: &[(u8, u64)], shape: Option<u32>) {
    let block = block as usize as *mut u8;
    let first = match shape {
        Some(_) => block::MAP_ITEMS,
        None => block::LIST_ITEMS,
    };
    // SAFETY: the block is the caller's alone, and lies as `mod@block` says one of its
    // kind does: its items begin where it says, with room for so many.
    unsafe {
        let first = block.byte_add(first).cast::<*mut u8>().read();
        for (n, (tag, word)) in items.iter().enumerate() {
            let at = first.byte_add(n * value::SIZE);
            at.byte_add(value::TAG).write(*tag);
            at.byte_add(value::PAYLOAD).cast::<u64>().write(*word);
        }
        match shape {
            Some(shape) => {
                let len = block.byte_add(block::MAP_LEN).cast::<u32>();
                len.write(items.len() as u32);
                block.byte_add(block::SHAPE).cast::<u32>().write(shape);
            }
            None => {
                let len = block.byte_add(block::LIST_LEN).cast::<usize>();
                len.write(items.len());
            }
        }
    }
}

/// One item more at the end of the list whose block is at `list`, as a body puts it there. Where
/// there is no room for it, `room` makes some and gives the address where the items lie from then
/// on ([`Helpers::make_room`](crate::Helpers::make_room)). Whether it was asked. The caller has
/// counted a holder for the list and for the item, and nobody has the list open. It's one of
/// values, with one at least.
pub fn pushes(list: u64, (tag, word): (u8, u64), room: impl FnOnce() -> u64) -> bool {
    let list = list as usize as *mut u8;
    // SAFETY: the block lies as `mod@block` says a list's does. There is room for an item
    // behind the last one, or `room` has made it.
    unsafe {
        let len = list.byte_add(block::LIST_LEN).cast::<usize>();
        let n = len.read();
        let is_full = n >= list.byte_add(block::LIST_ROOM).cast::<u32>().read() as usize;
        let first = match is_full {
            true => room() as usize as *mut u8,
            false => list.byte_add(block::LIST_ITEMS).cast::<*mut u8>().read(),
        };
        let at = first.byte_add(n * value::SIZE);
        at.byte_add(value::TAG).write(tag);
        at.byte_add(value::PAYLOAD).cast::<u64>().write(word);
        len.write(n + 1);
        is_full
    }
}

/// Register `reg` of the function whose `R(0)` is at `r0` gets the value of `tag`
/// whose word is `word`, and is its holder. What it held owns nothing.
pub fn puts(r0: *mut u8, reg: usize, (tag, word): (u8, u64)) {
    let to = r0.wrapping_add(reg * value::SIZE);
    // SAFETY: a register of the frame, which nobody else reads just now.
    unsafe {
        to.byte_add(value::TAG).write(tag);
        to.byte_add(value::PAYLOAD).cast::<u64>().write(word);
    }
}

/// The address of the text of the one-byte character `c`, as a body finds it
/// ([`Context::letters`]), or nothing where the context has no row of them.
pub fn letter(ctx: &Context, c: u8) -> Option<u64> {
    assert!(c.is_ascii(), "{c} is no character of one byte");
    // SAFETY: the row has an address for each of the 128.
    (!ctx.letters.is_null()).then(|| unsafe { ctx.letters.add(usize::from(c)).read() })
}

/// Where the site cells of function `func` are, as its body finds them.
pub fn sites(ctx: &Context, func: usize) -> *const u64 {
    let row = ctx
        .functions
        .wrapping_byte_add(func * layout::FUNCTION_SIZE);
    // SAFETY: a row of the table, for a function the program has.
    unsafe {
        row.byte_add(layout::FUNCTION_SITES)
            .cast::<*const u64>()
            .read()
    }
}
