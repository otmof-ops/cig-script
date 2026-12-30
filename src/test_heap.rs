// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! The heap of the library's tests: it counts, and it looks after each block.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::io::Write;

thread_local! {
    pub static ALLOCS: Cell<u64> = const { Cell::new(0) };
    /// How many blocks this thread took and didn't give back.
    static LIVING: Cell<i64> = const { Cell::new(0) };
}

pub fn living() -> i64 {
    LIVING.with(Cell::get)
}

fn lives(by: i64) {
    let _ = LIVING.try_with(|n| n.set(n.get() + by));
}

/// The system's allocator, which counts what is taken from it and looks after each
/// block. One is given back with the layout it was taken with, or the run ends: the
/// system's own takes any. It ends as well where somebody wrote in front of a block or
/// behind it. And what was given back is spoiled, so that whoever still reads it
/// doesn't find what was there.
struct LookedAfter;

#[global_allocator]
static HEAP: LookedAfter = LookedAfter;

/// What stands in front of a block and behind it: its size, and a pattern.
const FENCE: usize = 16;
const PATTERN: [u8; 8] = [0xa7; 8];
const SPOILED: u8 = 0xdb;

/// The block that is taken for one of `l`, and how far into it that lies.
fn fenced(l: Layout) -> Option<(Layout, usize)> {
    let front = l.align().max(FENCE);
    let size = l.size().checked_add(front + FENCE)?;
    let whole = Layout::from_size_align(size, l.align().max(FENCE)).ok()?;
    Some((whole, front))
}

#[cold]
fn wrong(what: &str) -> ! {
    let _ = writeln!(std::io::stderr(), "a block of the tests: {what}");
    std::process::abort()
}

// SAFETY: the memory is the system allocator's, and the part of it that is handed
// out is as large as was asked for and as aligned. What is written around it lies in
// the same block of the system's.
unsafe impl GlobalAlloc for LookedAfter {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let _ = ALLOCS.try_with(|c| c.set(c.get() + 1));
        lives(1);
        if cfg!(miri) {
            return System.alloc(l);
        }
        let Some((whole, front)) = fenced(l) else {
            return std::ptr::null_mut();
        };
        let start = System.alloc(whole);
        if start.is_null() {
            return start;
        }
        let at = start.add(front);
        at.sub(FENCE).cast::<usize>().write_unaligned(l.size());
        at.sub(8).cast::<[u8; 8]>().write_unaligned(PATTERN);
        at.add(l.size()).cast::<[u8; 8]>().write_unaligned(PATTERN);
        at
    }
    unsafe fn dealloc(&self, at: *mut u8, l: Layout) {
        lives(-1);
        if cfg!(miri) {
            return System.dealloc(at, l);
        }
        let Some((whole, front)) = fenced(l) else {
            wrong("given back with a layout that there is none of");
        };
        if at.sub(8).cast::<[u8; 8]>().read_unaligned() != PATTERN {
            wrong("written to in front of its start, or given back twice");
        }
        if at.sub(FENCE).cast::<usize>().read_unaligned() != l.size() {
            wrong("given back with another size than it was taken with");
        }
        if at.add(l.size()).cast::<[u8; 8]>().read_unaligned() != PATTERN {
            wrong("written to behind its end");
        }
        let start = at.sub(front);
        start.write_bytes(SPOILED, whole.size());
        System.dealloc(start, whole);
    }
    unsafe fn realloc(&self, at: *mut u8, l: Layout, n: usize) -> *mut u8 {
        if cfg!(miri) {
            let _ = ALLOCS.try_with(|c| c.set(c.get() + 1));
            return System.realloc(at, l, n);
        }
        let Ok(new) = Layout::from_size_align(n, l.align()) else {
            return std::ptr::null_mut();
        };
        let to = self.alloc(new);
        if !to.is_null() {
            std::ptr::copy_nonoverlapping(at, to, l.size().min(n));
            self.dealloc(at, l);
        }
        to
    }
}
