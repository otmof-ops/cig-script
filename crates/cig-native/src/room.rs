// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Memory that never moves and is as long as it can ever have to be, of
//! which a page costs nothing before somebody writes to it (since interface
//! 21).
//!
//! A body has the address of its registers, and the one of its call's record,
//! in a register of the processor's. It calls other bodies, and it has the
//! runtime do things, and behind either it goes on with the addresses it had.
//! So the registers and the records of a machine whose functions have machine
//! code lie where they lie for as long as the machine is there. A `Vec` that
//! grows would take them somewhere else.
//!
//! How much there can be of either is known: so many calls can nest, and a
//! body has no more than [`REGISTERS`](crate::layout::REGISTERS) registers
//! with those of its calls in place. So there is no question for room either,
//! but for the one how deep the calls nest, which a script sees the answer of.
//!
//! That is a lot of addresses and hardly any memory. The system gives a page
//! when it is first touched, all zeros, and here zeros are a value: a register
//! that holds null, a record of nothing. But some systems count what a process
//! could touch, as if it had it. So only the first part of a room is [open](Room::opens)
//! at the start, and twice as much each time that is not enough.

use core::mem::ManuallyDrop;
use core::ptr::NonNull;

/// A type of which a value is all zeros, that owns nothing.
///
/// # Safety
///
/// So many bytes of zero as the type is long are a value of it, which is
/// [`Zero::ZERO`], and to drop that one does nothing. The type is not without a
/// size.
pub unsafe trait Zero: Sized {
    /// That value.
    const ZERO: Self;
}

/// How many bytes of addresses one room may take at the most.
///
/// Where the process has a limit on those (`ulimit -v`), all else that it needs is counted
/// against that too, and nobody who set one has heard of rooms. So there it's a 64th of the
/// limit, or 16 MiB if that is more.
pub fn most() -> usize {
    static MOST: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *MOST.get_or_init(|| sys::limit().map_or(usize::MAX, |limit| (limit / 64).max(16 << 20)))
}

/// Memory for so many `T`, each of which is zeros until somebody writes
/// there. It stays where it is until this goes, which drops none of them.
#[derive(Debug)]
pub struct Room<T: Zero> {
    at: NonNull<T>,
    many: usize,
    /// So many of them can be used, from the first one on.
    open: usize,
}

impl<T: Zero> Room<T> {
    /// Room for `many` of them, of which the first `open` can be used. `None`
    /// where the system has not so many addresses for this process, or no
    /// memory for the first ones, for none at all, and for more than there can be.
    pub fn of(many: usize, open: usize) -> Option<Room<T>> {
        const { assert!(size_of::<T>() != 0 && align_of::<T>() <= 4096) };
        let bytes = many.checked_mul(size_of::<T>());
        let bytes = bytes.filter(|bytes| *bytes != 0 && isize::try_from(*bytes).is_ok())?;
        let at = sys::addresses(bytes, align_of::<T>())?;
        let mut room = Room {
            at: at.cast(),
            many,
            open: 0,
        };
        room.opens(open).then_some(room)
    }

    /// The first `len` of them can be used from here on. `false`, with nothing changed,
    /// where there is no room for so many, or the system has no memory for them.
    pub fn opens(&mut self, len: usize) -> bool {
        if len > self.many {
            return false;
        }
        if len > self.open {
            let one = size_of::<T>();
            // SAFETY: `addresses` gave this many bytes from there on, and those behind
            // the ones that are open are nobody's.
            let is_open = unsafe { sys::open(self.at.cast(), self.open * one, len * one) };
            if !is_open {
                return false;
            }
            self.open = len;
        }
        true
    }

    /// Where the first one is.
    #[inline(always)]
    pub fn first(&self) -> NonNull<T> {
        self.at
    }

    /// How many there is room for.
    #[inline(always)]
    pub fn many(&self) -> usize {
        self.many
    }

    /// How many of those can be used.
    #[inline(always)]
    pub fn open(&self) -> usize {
        self.open
    }
}

impl<T: Zero> Drop for Room<T> {
    fn drop(&mut self) {
        // SAFETY: this is what `addresses` gave for so many bytes, and it goes once.
        unsafe { sys::goes(self.at.cast(), self.many * size_of::<T>(), align_of::<T>()) };
    }
}

/// Values one behind the other, the last one on top: a `Vec` of them, until
/// somebody needs them to stay where they are ([`Pile::settle`]).
///
/// The VM's bytecode has its registers and its frames in two of these, whether anybody needs that
/// or not. So one is as long as a `Vec` but for one word, and does what a `Vec` does by the same
/// steps.
#[derive(Debug)]
#[repr(C)]
pub struct Pile<T: Zero> {
    /// How many there is memory for. In a room, how many of it are open.
    capacity: usize,
    first: NonNull<T>,
    len: usize,
    /// How many the [`Room`] is for whose memory it is, where they stay. Zero where it's a
    /// `Vec`'s.
    ///
    /// In a room there is a value behind the last one too, wherever one can lie:
    /// zeros, as the system gave them, or what machine code left there.
    many: usize,
}

impl<T: Zero> Default for Pile<T> {
    #[inline(always)]
    fn default() -> Pile<T> {
        Pile {
            capacity: 0,
            first: NonNull::dangling(),
            len: 0,
            many: 0,
        }
    }
}

impl<T: Zero> core::ops::Deref for Pile<T> {
    type Target = [T];

    #[inline(always)]
    fn deref(&self) -> &[T] {
        // SAFETY: `len` values lie from `first` on, in a `Vec`'s memory or in a
        // room's, and they are this one's own.
        unsafe { core::slice::from_raw_parts(self.first.as_ptr(), self.len) }
    }
}

impl<T: Zero> core::ops::DerefMut for Pile<T> {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut [T] {
        // SAFETY: as in `deref`, and nobody else has this one now.
        unsafe { core::slice::from_raw_parts_mut(self.first.as_ptr(), self.len) }
    }
}

impl<T: Zero> Pile<T> {
    /// Do something with the `Vec` that they are. Not where they stay.
    fn as_vec(&mut self, does: impl FnOnce(&mut Vec<T>)) {
        debug_assert!(!self.stay(), "these stay where they are");
        let was = ManuallyDrop::new(core::mem::take(self));
        // SAFETY: the three are those of a `Vec` that nobody has any more, or of
        // one that never had memory. `was` is not dropped, so it is one `Vec`.
        let mut all = unsafe { Vec::from_raw_parts(was.first.as_ptr(), was.len, was.capacity) };
        does(&mut all);
        let mut all = ManuallyDrop::new(all);
        self.first = NonNull::new(all.as_mut_ptr()).unwrap_or(NonNull::dangling());
        (self.len, self.capacity) = (all.len(), all.capacity());
    }

    /// The room that they lie in, where they stay. It's this one's own, and goes with it.
    fn room(&self) -> ManuallyDrop<Room<T>> {
        debug_assert!(self.stay(), "these lie in no room");
        ManuallyDrop::new(Room {
            at: self.first,
            many: self.many,
            open: self.capacity,
        })
    }

    /// How many there is memory for now.
    #[inline(always)]
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// They stay where they are, however many there will be ([`Pile::settle`]).
    #[inline(always)]
    pub fn stay(&self) -> bool {
        self.many != 0
    }

    /// One more, on top. Where they stay there is room for it: that many was
    /// asked for.
    #[inline(always)]
    pub fn push(&mut self, one: T) {
        // (It's read once. Behind the write nobody could say that it's the same.)
        let len = self.len;
        if len == self.capacity {
            self.has_no_more();
        }
        // SAFETY: there is memory for one behind the last. What lies there owns
        // nothing that this one doesn't know of.
        unsafe { self.first.as_ptr().add(len).write(one) };
        self.len = len + 1;
    }

    #[cold]
    #[inline(never)]
    fn has_no_more(&mut self) {
        if self.stay() {
            self.opens(self.len + 1);
            assert!(self.len < self.capacity, "more than there can ever be");
        } else {
            self.as_vec(|all| all.reserve(1));
        }
    }

    /// Where they stay there is memory for `len` of them from here on, or for as many as there is
    /// room for ([`Pile::capacity`] says it), and for twice as many as there was at the least:
    /// whoever needs more may need any number. Nothing changes where the system has no memory.
    #[cold]
    #[inline(never)]
    pub fn opens(&mut self, len: usize) {
        if self.stay() {
            let mut room = self.room();
            let twice = len.max(2 * self.capacity);
            let _ = room.opens(twice.min(self.many)) || room.opens(len.min(self.many));
            self.capacity = room.open();
        }
    }

    /// There are `len` of them from here on, if there were fewer. The new ones are
    /// zeros in a `Vec`. In a room they are what lies there: whoever has them wants
    /// just that, or writes to each of them first.
    ///
    /// `false` with nothing done where they stay and there is no memory for so many.
    #[inline(always)]
    pub fn grow_to(&mut self, len: usize) -> bool {
        if len > self.len {
            if !self.stay() {
                self.as_vec(|all| all.resize_with(len, || T::ZERO));
                return true;
            }
            if len > self.capacity {
                self.opens(len);
                if len > self.capacity {
                    return false;
                }
            }
            // Each of them in a room is a value.
            self.len = len;
        }
        true
    }

    /// The first `len` of them are left.
    #[inline(always)]
    pub fn truncate(&mut self, len: usize) {
        for one in self.iter_mut().skip(len) {
            *one = T::ZERO;
        }
        self.len = self.len.min(len);
    }

    /// None is left. The memory is kept.
    pub fn clear(&mut self) {
        self.truncate(0);
    }

    /// From here on they stay where they are, and there is room for `most` of them, with
    /// memory for the `first`. `false`, with nothing changed, where the system hasn't that.
    #[inline(always)]
    pub fn settle(&mut self, most: usize, first: usize) -> bool {
        self.stay() || self.move_in(most, first)
    }

    #[cold]
    #[inline(never)]
    fn move_in(&mut self, most: usize, first: usize) -> bool {
        let most = most.max(self.len);
        let Some(room) = Room::of(most, first.clamp(self.len, most)) else {
            return false;
        };
        let len = self.len;
        self.as_vec(|all| {
            // SAFETY: the room is new and has place for that many. They are moved: the
            // `Vec` has none of them behind this.
            unsafe {
                core::ptr::copy_nonoverlapping(all.as_ptr(), room.first().as_ptr(), len);
                all.set_len(0);
            }
            *all = Vec::new();
        });
        let room = ManuallyDrop::new(room);
        *self = Pile {
            capacity: room.open(),
            first: room.first(),
            len,
            many: room.many(),
        };
        true
    }
}

/// Of what owns nothing whatever it is, what goes can be left lying.
impl<T: Zero + Copy> Pile<T> {
    /// The one on top goes.
    #[inline(always)]
    pub fn pop(&mut self) -> Option<T> {
        let len = self.len.checked_sub(1)?;
        self.len = len;
        // SAFETY: there was one more than these, and it was a value. It owns nothing.
        Some(unsafe { self.first.as_ptr().add(len).read() })
    }

    /// The first `len` of them are left.
    #[inline(always)]
    pub fn cut(&mut self, len: usize) {
        self.len = self.len.min(len);
    }
}

impl<T: Zero> Drop for Pile<T> {
    fn drop(&mut self) {
        // A room drops none of what's in it.
        self.clear();
        match self.stay() {
            true => drop(ManuallyDrop::into_inner(self.room())),
            false => self.as_vec(|all| *all = Vec::new()),
        }
    }
}

/// The first byte of the page that byte `at` lies in.
#[cfg(any(
    windows,
    all(
        target_pointer_width = "64",
        any(target_os = "linux", target_os = "macos", target_os = "freebsd")
    )
))]
fn page_of(at: usize) -> usize {
    /// As long as a page is on any system that has these at the most.
    const PAGE: usize = 1 << 16;
    at / PAGE * PAGE
}

#[cfg(all(
    target_pointer_width = "64",
    any(target_os = "linux", target_os = "macos", target_os = "freebsd")
))]
mod sys {
    //! Pages of the system's own.

    use super::page_of;
    use core::ptr::NonNull;

    /// Linux counts what a process could write to, unless it's told that this is not meant.
    #[cfg(target_os = "linux")]
    const UNCOUNTED: libc::c_int = libc::MAP_NORESERVE;
    /// The others count what it can write to now.
    #[cfg(not(target_os = "linux"))]
    const UNCOUNTED: libc::c_int = 0;

    /// How many bytes of addresses this process may have, if somebody has set a limit.
    pub(super) fn limit() -> Option<usize> {
        if cfg!(target_os = "macos") {
            // It can be set there, and nobody is held to it.
            return None;
        }
        let mut limit = libc::rlimit {
            rlim_cur: libc::RLIM_INFINITY,
            rlim_max: libc::RLIM_INFINITY,
        };
        // SAFETY: the one that is written to is there. A failure leaves it as it was.
        unsafe { libc::getrlimit(libc::RLIMIT_AS, &mut limit) };
        let is_set = limit.rlim_cur != libc::RLIM_INFINITY;
        is_set.then(|| usize::try_from(limit.rlim_cur).unwrap_or(usize::MAX))
    }

    /// So many bytes of addresses, from the beginning of a page on, with nothing behind them.
    pub(super) fn addresses(bytes: usize, _: usize) -> Option<NonNull<u8>> {
        // SAFETY: a new mapping of no file at an address the system picks, which
        // nothing knows of. Failure is `MAP_FAILED`, tested before the pointer is
        // used. The advice is about how large the pages are, and to have it refused
        // harms nothing.
        unsafe {
            let at = libc::mmap(
                core::ptr::null_mut(),
                bytes,
                libc::PROT_NONE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | UNCOUNTED,
                -1,
                0,
            );
            if at == libc::MAP_FAILED {
                return None;
            }
            // Linux may give two megabytes for the first byte that is written, and
            // makes them zeros first: longer than a small script takes in all.
            #[cfg(target_os = "linux")]
            libc::madvise(at, bytes, libc::MADV_NOHUGEPAGE);
            NonNull::new(at.cast())
        }
    }

    /// The bytes from `from` up to `to` can be read and written from here on, and are zeros.
    ///
    /// # Safety
    ///
    /// `at` is what [`addresses`] gave for `to` bytes or more, and nobody uses those behind
    /// `from`.
    pub(super) unsafe fn open(at: NonNull<u8>, from: usize, to: usize) -> bool {
        let from = page_of(from);
        // SAFETY: the caller's word. A page that is open already is what it was.
        unsafe {
            let first = at.as_ptr().add(from).cast();
            libc::mprotect(first, to - from, libc::PROT_READ | libc::PROT_WRITE) == 0
        }
    }

    /// # Safety
    ///
    /// `at` is what [`addresses`] gave for so many bytes, and nobody uses it any more.
    pub(super) unsafe fn goes(at: NonNull<u8>, bytes: usize, _: usize) {
        // SAFETY: the caller's word. A failure leaves the pages there, which harms
        // nothing.
        unsafe { libc::munmap(at.as_ptr().cast(), bytes) };
    }
}

#[cfg(windows)]
mod sys {
    //! Pages of the system's own. It counts all that a process could write to, so they are
    //! asked for as they are needed.

    use super::page_of;
    use core::ffi::c_void;
    use core::ptr::NonNull;

    const MEM_COMMIT: u32 = 0x1000;
    const MEM_RESERVE: u32 = 0x2000;
    const MEM_RELEASE: u32 = 0x8000;
    const PAGE_NOACCESS: u32 = 0x01;
    const PAGE_READWRITE: u32 = 0x04;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn VirtualAlloc(at: *const c_void, size: usize, kind: u32, protect: u32) -> *mut c_void;
        fn VirtualFree(at: *mut c_void, size: usize, kind: u32) -> i32;
    }

    /// Nobody sets one on addresses here.
    pub(super) fn limit() -> Option<usize> {
        None
    }

    /// So many bytes of addresses, from the beginning of a page on, with nothing behind them.
    pub(super) fn addresses(bytes: usize, _: usize) -> Option<NonNull<u8>> {
        // SAFETY: new addresses that the system picks, which nothing knows of. Null is
        // failure, which `NonNull` tells.
        let at = unsafe { VirtualAlloc(core::ptr::null(), bytes, MEM_RESERVE, PAGE_NOACCESS) };
        NonNull::new(at.cast())
    }

    /// The bytes from `from` up to `to` can be read and written from here on, and are zeros.
    ///
    /// # Safety
    ///
    /// `at` is what [`addresses`] gave for `to` bytes or more, and nobody uses those behind
    /// `from`.
    pub(super) unsafe fn open(at: NonNull<u8>, from: usize, to: usize) -> bool {
        let from = page_of(from);
        // SAFETY: the caller's word. A page that is open already is what it was.
        unsafe {
            let first = at.as_ptr().add(from).cast_const().cast();
            !VirtualAlloc(first, to - from, MEM_COMMIT, PAGE_READWRITE).is_null()
        }
    }

    /// # Safety
    ///
    /// `at` is what [`addresses`] gave, and nobody uses it any more.
    pub(super) unsafe fn goes(at: NonNull<u8>, _: usize, _: usize) {
        // SAFETY: the caller's word. A failure leaves the pages there, which harms
        // nothing.
        unsafe { VirtualFree(at.as_ptr().cast(), 0, MEM_RELEASE) };
    }
}

#[cfg(not(any(
    windows,
    all(
        target_pointer_width = "64",
        any(target_os = "linux", target_os = "macos", target_os = "freebsd")
    )
)))]
mod sys {
    //! The heap's. No machine code of cig's runs on any of these, so only tests have a room
    //! there. Whoever gives one of them machine code gives it pages of its own first: a heap
    //! keeps a piece that was let go of, and makes zeros of it by hand when it's asked for again.
    //! macOS and FreeBSD had theirs from here, and each machine of a test wrote 171 MiB of zeros.

    use core::ptr::NonNull;
    use std::alloc::{alloc_zeroed, dealloc, Layout};

    /// Nobody can set one on addresses here, or the system doesn't hold a process to it.
    pub(super) fn limit() -> Option<usize> {
        None
    }

    /// So many bytes of zero. All of them can be used.
    pub(super) fn addresses(bytes: usize, align: usize) -> Option<NonNull<u8>> {
        let layout = Layout::from_size_align(bytes, align).ok()?;
        // SAFETY: a layout that isn't without a size: `Room::of` looked at that.
        NonNull::new(unsafe { alloc_zeroed(layout) })
    }

    /// # Safety
    ///
    /// None is asked for: they are open.
    pub(super) unsafe fn open(_: NonNull<u8>, _: usize, _: usize) -> bool {
        true
    }

    /// # Safety
    ///
    /// `at` is what [`addresses`] gave for this many bytes and this alignment, and
    /// nobody uses it any more.
    pub(super) unsafe fn goes(at: NonNull<u8>, bytes: usize, align: usize) {
        if let Ok(layout) = Layout::from_size_align(bytes, align) {
            // SAFETY: the caller's word, and the layout is the same.
            unsafe { dealloc(at.as_ptr(), layout) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Frame;
    use std::rc::Rc;

    /// Something that a pile holds: nothing, or a holder more of something.
    struct Held(Option<Rc<()>>);

    // SAFETY: an `Option` of an `Rc` that is `None` is a null pointer: looked at below.
    unsafe impl Zero for Held {
        const ZERO: Held = Held(None);
    }

    #[test]
    fn a_room_is_zeros_and_stays_where_it_is() {
        let (many, first) = (1 << 20, 1000);
        let mut room: Room<Frame> = Room::of(many, first).expect("64 megabytes of addresses");
        assert!(room.many() == many && room.open() >= first);
        let at = room.first();
        // SAFETY: inside of the room, which this test alone knows of, and open.
        unsafe { at.add(first - 1).write(Frame::new(9, 8, 7, 6, 5, 4)) };
        assert!(!room.opens(many + 1) && room.opens(5) && room.opens(many / 2));
        assert!(room.opens(many) && room.opens(many));
        assert_eq!((room.open(), room.first()), (many, at));
        // SAFETY: as above. What is there stays there.
        let was = unsafe { at.add(first - 1).read() };
        assert_eq!(was, Frame::new(9, 8, 7, 6, 5, 4));
        for n in [0, 1, first, many / 2, many - 1] {
            // SAFETY: inside of the room, which this test alone knows of.
            unsafe {
                let one = room.first().add(n);
                assert_eq!(one.read(), Frame::ZERO, "{n}");
                one.write(Frame::new(n, 1, 2, 3, 4, 5));
                assert_eq!(one.read(), Frame::new(n, 1, 2, 3, 4, 5));
            }
        }
    }

    #[test]
    fn there_is_no_room_for_nothing_and_none_for_too_much() {
        assert!(Room::<Frame>::of(0, 0).is_none());
        assert!(Room::<Frame>::of(usize::MAX, 0).is_none());
        assert!(Room::<Frame>::of(usize::MAX / size_of::<Frame>(), 0).is_none());
        assert!(Room::<Frame>::of(9, 10).is_none());
        // Fewer than there can be, and more than anybody has addresses for.
        #[cfg(target_pointer_width = "64")]
        assert!(Room::<Frame>::of(1 << 56, 0).is_none());
        // Whoever has no room keeps what they have.
        let mut all = Pile::default();
        all.push(Frame::new(1, 2, 3, 4, 5, 6));
        assert!(!all.settle(usize::MAX, 1) && !all.stay());
        assert_eq!(all[..], [Frame::new(1, 2, 3, 4, 5, 6)]);
    }

    #[test]
    fn a_pile_moves_until_it_is_settled_and_lets_go_of_each_once() {
        assert_eq!(size_of::<Held>(), size_of::<usize>());
        let one = Rc::new(());
        let held = || Held(Some(Rc::clone(&one)));
        let mut all = Pile::default();
        assert!(all.is_empty() && all.capacity() == 0);
        for n in 0..100 {
            all.push(held());
            assert_eq!((all.len(), Rc::strong_count(&one)), (n + 1, n + 2));
        }
        assert!(all.grow_to(120) && all[100..].iter().all(|held| held.0.is_none()));
        all.truncate(90);
        assert_eq!((all.len(), Rc::strong_count(&one)), (90, 91));

        // They are moved, and none is there twice.
        assert!(all.settle(1000, 0) && all.stay());
        assert_eq!((all.len(), all.capacity()), (90, 90));
        assert_eq!(Rc::strong_count(&one), 91);
        let first = all.as_ptr();
        for _ in 90..1000 {
            all.push(held());
        }
        assert_eq!((all.as_ptr(), Rc::strong_count(&one)), (first, 1001));
        assert_eq!((all.len(), all.capacity()), (1000, 1000));
        all.opens(1001);
        assert!(!all.grow_to(1001) && all.len() == 1000 && all.capacity() == 1000);
        // What goes leaves zeros there, and they are found again.
        all.truncate(10);
        assert_eq!(Rc::strong_count(&one), 11);
        assert!(all.grow_to(1000) && all[10..].iter().all(|held| held.0.is_none()));
        all[500] = held();
        assert_eq!(Rc::strong_count(&one), 12);
        assert!(all.settle(5, 5), "it's settled already");
        all.clear();
        assert_eq!(Rc::strong_count(&one), 1);
        all.push(held());
        drop(all);
        assert_eq!(Rc::strong_count(&one), 1);
    }

    #[test]
    fn the_one_on_top_goes_first() {
        let frame = |n| Frame::new(n, 0, 0, 0, 0, 0);
        for settles in [false, true] {
            let mut all = Pile::default();
            assert_eq!(all.pop(), None::<Frame>);
            (0..9).for_each(|n| all.push(frame(n)));
            assert!(!settles || all.settle(9, 9));
            assert_eq!((all.pop(), all.pop()), (Some(frame(8)), Some(frame(7))));
            all.cut(3);
            all.cut(5);
            assert_eq!(all[..], [frame(0), frame(1), frame(2)]);
        }
    }
}
