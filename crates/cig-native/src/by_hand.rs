// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! What two bodies do about a call that one makes of the other by itself
//! ([`mod@crate::frames`]), written out in Rust.
//!
//! It is for the runtime's own tests, whose bodies are plain Rust: they have no
//! code generator at hand. A body that a generator made does the same with the
//! same words, and calls no function here. The context a test gives has to be
//! one its host keeps records for ([`Context::top`]).

use crate::frames::{Functions, HERE, IN_PLACE, NEW};
use crate::layout::{self, CALLED};
use crate::{block, value, Context, Host};

/// What every helper does before it asks its host for anything: the host is
/// made to stand at the record on top.
pub fn asks<H: Host>(ctx: &mut Context, host: &mut H) {
    // SAFETY: the record of a call, as the loader's helpers find it.
    if unsafe { (*ctx.top).marks } & HERE == 0 {
        host.stand(ctx);
    }
}

/// What the caller says before it enters the other body: how many loops it is
/// in, in its own record, where its function `has_loops`. It gets the number
/// back, and puts it into the context again when the call has returned.
pub fn calls(ctx: &mut Context, has_loops: bool) -> u32 {
    let nest = core::mem::take(&mut ctx.nest);
    if has_loops {
        // SAFETY: the caller's own record.
        unsafe { (*ctx.top).nest = nest };
    }
    nest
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

/// What a body does that is entered with [`CALLED`]: function `func`'s, whose
/// `R(0)` is at `r0` and which has `regs` registers, called where `marks` says.
/// `false` where there is no room for the call, and nothing is changed then.
pub fn enters(
    ctx: &mut Context,
    functions: &Functions,
    func: usize,
    (r0, regs): (*mut u8, usize),
    marks: u32,
) -> bool {
    const { assert!(CALLED == u32::MAX) };
    let new = ctx.top.wrapping_byte_add(layout::FRAME_SIZE);
    let end = r0.wrapping_add(regs * value::SIZE).cast_const();
    if new.cast_const() >= ctx.top_end || end > ctx.regs_end {
        return false;
    }
    // SAFETY: a record below the end of the room, and the row of a function the
    // table has, which nobody else is in.
    unsafe {
        new.byte_add(layout::FRAME_MARKS).cast::<u32>().write(marks);
        let entered = new.byte_add(layout::FRAME_ENTERED).cast::<i64>();
        entered.write(ctx.steps_left);
        let row = functions
            .first()
            .cast_mut()
            .byte_add(func * layout::FUNCTION_SIZE);
        *row.byte_add(layout::FUNCTION_CALLS) += 1;
    }
    (ctx.top, ctx.frame) = (new, r0);
    true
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

/// What the function's `ret` does: the value of its register `reg` goes to the
/// one below its `R(0)`, and its record is gone. What that one held is let go of
/// first, by the host in `reg`, and so is what any other of its `regs` registers
/// has: nobody looks for that later.
///
/// The host stands at the record before the two change places: which function
/// was called is what the one below holds.
pub fn returns<H: Host>(ctx: &mut Context, host: &mut H, reg: usize, regs: usize) {
    let owns = |reg: usize| {
        let at = ctx.frame.wrapping_add(reg * value::SIZE);
        // SAFETY: the tag of a register of the stack, counted from the one below.
        unsafe { at.wrapping_sub(value::SIZE - value::TAG).read() >= value::OWNS }
    };
    if (0..=regs).any(owns) {
        asks(ctx, host);
    }
    // The registers may lie elsewhere since.
    let r0 = ctx.frame;
    let from = r0.wrapping_add(reg * value::SIZE).cast::<[u64; 2]>();
    let to = r0.wrapping_sub(value::SIZE).cast::<[u64; 2]>();
    // SAFETY: two registers of the stack, of 16 bytes each, which are laid out
    // for two words. Both hold what the other held after it: no value is made or
    // lost.
    unsafe { core::ptr::swap(from, to) };
    lets_go(ctx, host, 0..regs);
    ctx.top = ctx.top.wrapping_byte_sub(layout::FRAME_SIZE);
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

/// `getup`: register `to` of the function whose `R(0)` the context says takes
/// what its closure captured, variable `up` of so many. The closure is in the
/// register below, where the call found it. `false`, with nothing changed,
/// where the value there or the one in `to` owns memory: a share is counted,
/// and what is taken out is let go of, by whoever can.
pub fn getup(ctx: &Context, to: usize, (up, ups): (usize, usize)) -> bool {
    let r0 = ctx.frame;
    let below = r0.wrapping_sub(value::SIZE - value::PAYLOAD);
    // SAFETY: the register below the frame holds the closure whose function
    // runs, with so many variables, and `to` is one of the frame's. A shared
    // variable's block lives as long as the closure does.
    unsafe {
        let held = below.cast::<*const u8>().read();
        let captured = held.byte_add(block::CAPTURED);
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
