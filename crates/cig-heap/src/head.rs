// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! The heap's first megabytes in small pages (cig-compile#30; carton 0.2.0
//! rows 9 and 10). Left alone, mimalloc 3 reserves a 1 GiB arena at the
//! first allocation and asks for all of it to be backed with 2 MiB pages. A
//! short program touches a few hundred KB spread over its first 6 MB, so on a
//! kernel whose transparent huge pages are `madvise` (Ubuntu) or `always`
//! (Debian, Arch) it zeroed and kept four 2 MiB pages: a compiled hello went
//! from 5.2 MB to 13.9 MB at its peak and started about 0.7 ms later. A long
//! one gains from them (json runs 24% faster than in 4 KiB pages).
//!
//! Before `main` and the first allocation this maps a first arena itself,
//! marks its first 4 MiB `MADV_NOHUGEPAGE` and the rest `MADV_HUGEPAGE`, and
//! only then gives it to mimalloc, so nothing in the head is ever touched as a
//! huge page, even on an `always` kernel.
//!
//! The arena is mimalloc's smallest, 32 MiB (cig-script#388). What mimalloc
//! keeps of an arena is eighty bitmaps with a bit for each 64 KiB, each begins
//! with a head of its own, and all of them are written before the first
//! allocation: 44 pages for 1 GiB, which every start paid for, and 5 for 32
//! MiB. A program that outgrows it gets mimalloc's next arena, which is 1 GiB
//! in huge pages. Larger than 32 MiB was tried: a start gains nothing from 64
//! or 128 any more, and a block of 32 to 128 MB that is let go of there is
//! never used for a larger one (a text doubled to 134 MB took 28% more memory
//! with 128 MiB). The head was 8 MiB. A start has its blocks in the first 2.2,
//! and programs of a few megabytes had theirs in small pages up to there:
//! json takes 5% fewer cycles with 4.
//!
//! Behind the head comes what a program of a few megabytes has begun with one
//! block. mimalloc takes 512 KiB of the arena for each size of block from 8 to
//! 64 KiB, and eight sizes fill the head, however little of them is in use. The
//! ninth had a page of 2 MiB for itself. So mimalloc asks [`piece`] before it
//! uses any piece of the arena, and where such a piece is the first in its 2 MiB
//! those are in small pages too. Four of the ten everyday programs hold 2 to 4 MB
//! less of their 12 to 17, and run no slower. That's so for the first three times
//! 2 MiB that such a piece begins: who has more of those blocks fills them, and
//! huge pages are faster then. Where a program of small objects has filled the
//! head, the piece that comes next is one for those, and has a huge page.
//!
//! Pieces of 4 MiB, for blocks of 64 to 512 KiB, keep their huge pages, though
//! lists that grow leave many of them nearly empty: long texts are read from end
//! to end in them, and `json` took 1.29 of its cycles with the first half of each
//! in small pages. So one of them has no more than its first half a megabyte in
//! such 2 MiB: the 64 KiB in front of that are kept back ([`keep_back`]), and
//! nothing of 4 MiB has room across them. Who uses little of it touches no huge
//! page, and who uses all of it has the rest in huge ones. (Begun right behind the
//! middling blocks it had 1.5 MiB in small pages, and `maps`, whose tables those
//! were, took 1.05 of its cycles.)
//!
//! And where a block grows to 16 KiB or more and lies in small pages, its new ones
//! come in with one call ([`comes_in`]), not with a page fault for each 4 KiB.
//!
//! mimalloc's page map is mapped and first
//! touched while transparent huge pages are off for the process
//! (`PR_SET_THP_DISABLE`, from the first constructor to the end of this one);
//! the switch is put back before `main`, so nothing passes to a hop's
//! processes. Only musl builds link mimalloc; other targets are unchanged.
//! A 32-bit build keeps mimalloc's own arena.
//!
//! mimalloc's options are read here at a cost the environment's size does
//! not move (cig-script#306). mimalloc reads an option the first time it is
//! asked for, from a variable `mimalloc_<option>` in either case, and finds
//! it by comparing that name with every variable there is: 47 options, seven
//! of them under a second name. It keeps an answer of "not set" only once
//! its own constructor has run, which in a build by gcc is after
//! `small_head`, so `small_head` made 67 such walks. Now one walk answers
//! for them (`options_read`): where no variable begins `mimalloc_`, mimalloc
//! reads its options from an empty list while `small_head` runs. Where one
//! does, nothing is hidden. An option mimalloc first comes to after `main`
//! has begun is read from the environment then, as before.

use std::ffi::{c_char, c_int, c_void};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

/// What mimalloc asks before it uses a piece of an arena (`mi_commit_fun_t`): whether it's wanted or
/// let go of, where it is and how long, whether it's zeros (to be said), and what was handed over
/// with the arena.
type Commit = extern "C" fn(bool, *mut c_void, usize, *mut bool, *mut c_void) -> bool;

extern "C" {
    fn mi_manage_memory(
        start: *mut c_void,
        size: usize,
        is_committed: bool,
        is_pinned: bool,
        is_zero: bool,
        numa_node: c_int,
        exclusive: bool,
        commit: Commit,
        commit_arg: *mut c_void,
        arena_id: *mut *mut c_void,
    ) -> bool;
    /// Takes `n` pieces of 64 KiB, from the one with the number `at` on, out of an arena's free ones,
    /// if all of them are free (`src/bitmap.c`).
    fn mi_bbitmap_try_clearNC(free: *mut c_void, at: usize, n: usize) -> bool;
    fn mi_malloc(size: usize) -> *mut c_void;
    fn mi_free(p: *mut c_void);
    /// The C library's list of the environment: pointers to
    /// `NAME=value` strings, a null pointer after the last.
    static mut environ: *const *const c_char;
}

/// The arena's address space: reserved, nothing resident until touched. The
/// least that mimalloc takes for one (`MI_ARENA_MIN_SIZE`).
pub const ARENA_BYTES: usize = 32 << 20;
/// Its head in 4 KiB pages: a hello's heap is in its first 2.2 MiB.
pub const SMALL_HEAD_BYTES: usize = 4 << 20;
/// What a start writes to of what mimalloc keeps of an arena this large in the
/// arena itself: some eighty bitmaps, five pages of them, and behind those a
/// record for each 64 KiB in use. A hello has some thirty, which is a page.
pub const ARENA_BOOKS_BYTES: usize = 6 << 12;
const HUGE: usize = 2 << 20;
/// The least that mimalloc takes of an arena (`MI_ARENA_SLICE_SIZE`).
const SLICE: usize = 64 << 10;
/// What it takes at a time for blocks of 8 to 64 KiB (`MI_MEDIUM_PAGE_SIZE`).
const FOR_MIDDLING_BLOCKS: usize = 512 << 10;
/// So much of a piece for larger blocks may lie in small pages behind the head.
const AS_MUCH_OF_A_LARGE_PIECE: usize = 512 << 10;
/// `MADV_POPULATE_WRITE`, Linux 5.14 and later. A kernel that does not
/// know it says so, and the pages come in as they are touched.
const POPULATE_WRITE: c_int = 23;
/// From this size on the pages of a block that grows come in together ([`comes_in`]): four and more.
pub(crate) const SOME_PAGES: usize = 16 << 10;
const PAGE: usize = 4 << 10;
/// The head's own 2 MiB, a bit each.
const HEAD: u32 = (1 << (SMALL_HEAD_BYTES / HUGE)) - 1;
/// As many 2 MiB behind it may be in small pages.
const MOST_BEHIND_IT: u32 = 3;

/// Where the arena lies. 0 where there is none, or the system can't bring pages in together.
static ARENA: AtomicUsize = AtomicUsize::new(0);
/// Which of its pages [`comes_in`] has asked for, a bit each.
static ASKED_FOR: [AtomicU64; ARENA_BYTES / PAGE / 64] =
    [const { AtomicU64::new(0) }; ARENA_BYTES / PAGE / 64];

/// Whether `before_mimalloc` turned transparent huge pages off, so
/// `small_head` turns them back on (and never one the parent set).
static THP_OFF_HERE: AtomicBool = AtomicBool::new(false);

/// What every variable mimalloc reads an option from begins with,
/// whatever its case (`mi_option_init`, `src/options.c`).
const OPTION_PREFIX: &[u8] = b"mimalloc_";

/// Does a variable of `env` begin as one of mimalloc's does? mimalloc
/// compares names without regard to the case of `a` to `z`
/// (`_mi_prim_getenv`, `src/prim/unix/prim.c`), and so does this.
///
/// # Safety
///
/// `env` is a list as the C library keeps it: pointers to
/// NUL-terminated strings, ended by a null pointer.
unsafe fn names_an_option(mut env: *const *const c_char) -> bool {
    // SAFETY: the caller's list. A variable is read one byte at a
    // time and no further than its first byte that differs from the
    // prefix, which its NUL does.
    unsafe {
        while !(*env).is_null() {
            let variable = (*env).cast::<u8>();
            let mut same = 0;
            while same < OPTION_PREFIX.len()
                && (*variable.add(same)).to_ascii_lowercase() == OPTION_PREFIX[same]
            {
                same += 1;
            }
            if same == OPTION_PREFIX.len() {
                return true;
            }
            env = env.add(1);
        }
    }
    false
}

/// Run `read`, in which mimalloc reads options, with one walk of the
/// environment in place of one for every option read. Where no
/// variable begins `mimalloc_`, each of those reads would find nothing:
/// the C library's list points at an empty one while `read` runs, so
/// each finds nothing at once, and is put back before this returns.
/// Where one does, `read` runs with the environment as it is.
///
/// # Safety
///
/// The process has no second thread, and `read` reads the environment
/// for nothing but mimalloc's options.
unsafe fn options_read(read: impl FnOnce()) {
    // SAFETY: the C library set `environ` before any constructor ran,
    // and with one thread nothing else reads or writes it meanwhile.
    // The empty list outlives `read`, the only code that sees it.
    unsafe {
        let kept = environ;
        if kept.is_null() || names_an_option(kept) {
            return read();
        }
        let none: [*const c_char; 1] = [std::ptr::null()];
        // Declared after `none`, so dropped before it: the list is put
        // back however `read` ends, before the empty one goes away.
        let _put_back = PutBack(kept);
        environ = none.as_ptr();
        read();
    }
}

/// Puts the C library's list of the environment back when dropped.
struct PutBack(*const *const c_char);

impl Drop for PutBack {
    fn drop(&mut self) {
        // SAFETY: as in `options_read`: one thread, and the list put
        // back is the one the C library made.
        unsafe { environ = self.0 }
    }
}

/// The first of the two that run before `main` ([`crate::head!`]): no huge
/// page until [`small_head`] is done.
pub extern "C" fn before_mimalloc() {
    // SAFETY: prctl with documented options and no pointers.
    unsafe {
        if libc::prctl(libc::PR_GET_THP_DISABLE, 0, 0, 0, 0) == 0
            && libc::prctl(libc::PR_SET_THP_DISABLE, 1, 0, 0, 0) == 0
        {
            THP_OFF_HERE.store(true, Ordering::Relaxed);
        }
    }
}

/// The second: the arena, its head in small pages, and mimalloc told of it.
///
/// To be called before `main` alone, where the process has one thread.
pub extern "C" fn small_head() {
    // SAFETY: a constructor, so the process has one thread; what runs
    // is `arena_and_page_map` and mimalloc under it, which read the
    // environment only for mimalloc's options.
    unsafe { options_read(arena_and_page_map) }
}

/// The arena's 2 MiB that anything has been asked for in, a bit each.
static BEGUN: AtomicU32 = AtomicU32::new(HEAD);
/// And the ones in small pages.
static IN_SMALL_PAGES: AtomicU32 = AtomicU32::new(HEAD);
const _: () = assert!(ARENA_BYTES / HUGE <= 32);

/// mimalloc's question about a piece of the arena that begins at `arena`, before it uses that, or
/// when it has let it go for so long that the system can have it back. It asks from any thread.
extern "C" fn piece(
    wanted: bool,
    start: *mut c_void,
    bytes: usize,
    _: *mut bool,
    arena: *mut c_void,
) -> bool {
    if !wanted {
        // As mimalloc does it by itself (`_mi_prim_decommit`, `src/prim/unix/prim.c`): the pages
        // are gone, and can be used again with nobody asked.
        // SAFETY: a piece of the arena that mimalloc uses for nothing. It expects zeros there, or
        // nothing at all.
        unsafe { libc::madvise(start, bytes, libc::MADV_DONTNEED) };
        return false;
    }
    let from = (start as usize).wrapping_sub(arena as usize);
    let its = (from / HUGE)..(from + bytes).min(ARENA_BYTES).div_ceil(HUGE);
    let all = { its }.fold(0, |all, n| all | 1 << n);
    let first = all & !BEGUN.fetch_or(all, Ordering::Relaxed);
    if first != 0 && bytes == FOR_MIDDLING_BLOCKS {
        let behind_it = IN_SMALL_PAGES.load(Ordering::Relaxed) & !HEAD;
        if behind_it.count_ones() < MOST_BEHIND_IT {
            has_small_pages(arena, first.trailing_zeros() as usize);
        }
    }
    // The memory is there. (Whether it's zeros mimalloc knows by itself.)
    true
}

/// The 2 MiB with the number `n` are in small pages from here on. Nothing of them has been used.
#[cold]
fn has_small_pages(arena: *mut c_void, n: usize) {
    IN_SMALL_PAGES.fetch_or(1 << n, Ordering::Relaxed);
    // SAFETY: inside of the arena, which is there for the life of the process. To have the advice
    // refused harms nothing. And the arena is the one that `piece` was handed over with.
    unsafe {
        libc::madvise(arena.byte_add(n * HUGE), HUGE, libc::MADV_NOHUGEPAGE);
        keep_back(
            arena,
            ((n + 1) * HUGE - AS_MUCH_OF_A_LARGE_PIECE) / SLICE - 1,
        );
    }
}

/// What mimalloc has at the beginning of an arena, as far as [`keep_back`] reads it (`mi_arena_t`,
/// `include/mimalloc/types.h`).
#[repr(C)]
struct Books {
    memid: [usize; 3],
    subproc: *mut c_void,
    index: usize,
    slices: usize,
    info_slices: usize,
    numa_node: c_int,
    is_exclusive: bool,
    purge_expire: i64,
    commit: Option<Commit>,
    commit_arg: *mut c_void,
    total_size: usize,
    parent: *mut c_void,
    free: *mut c_void,
}

/// Has mimalloc never use the 64 KiB with the number `slice` of our arena: it takes them for used.
/// Nobody writes to them, so they cost no memory. Another thread may have them already, and that
/// harms nothing either.
///
/// # Safety
/// `arena` is the one that `mi_manage_memory` was given with [`piece`].
unsafe fn keep_back(arena: *mut c_void, slice: usize) {
    // SAFETY: mimalloc has its books there, for the life of the process, and doesn't change the
    // fields that are read. They're held to what it was given: a mimalloc that keeps them in
    // another order is let alone. What is free it changes with atomic instructions only, and so
    // does the function that's called, which is its own.
    unsafe {
        let books = &*arena.cast::<Books>();
        let commit = books.commit.map(|commit| commit as usize);
        if commit == Some(piece as Commit as usize)
            && books.commit_arg == arena
            && books.slices == ARENA_BYTES / SLICE
        {
            mi_bbitmap_try_clearNC(books.free, slice, 1);
        }
    }
}

/// The `bytes` from `block` on will be written to, all of them or nearly. What of them lies in the
/// arena's small pages comes in with one call to the system, each page once in the process.
///
/// A page fault costs some 3,700 cycles of the kernel's, and 1,300 more of the program's own, which
/// has to begin again with nothing at hand. One call for many pages costs 2,000 a page, most of it
/// to clear them, and the program notices nothing.
pub(crate) fn comes_in(block: *mut u8, bytes: usize) {
    let arena = ARENA.load(Ordering::Relaxed);
    let from = (block as usize).wrapping_sub(arena);
    if arena == 0
        || from >= ARENA_BYTES
        || IN_SMALL_PAGES.load(Ordering::Relaxed) & 1 << (from / HUGE) == 0
    {
        return;
    }
    // Not into the next 2 MiB: those may have a huge page.
    let end = (from + bytes).min((from / HUGE + 1) * HUGE).div_ceil(PAGE);
    let first = from / PAGE;
    let mut is_new = false;
    for (n, asked_for) in ASKED_FOR
        .iter()
        .enumerate()
        .take(end.div_ceil(64))
        .skip(first / 64)
    {
        let (from, to) = (first.max(n * 64) - n * 64, end.min(n * 64 + 64) - n * 64);
        let own = (u64::MAX >> (64 - (to - from))) << from;
        if asked_for.load(Ordering::Relaxed) & own != own {
            asked_for.fetch_or(own, Ordering::Relaxed);
            is_new = true;
        }
    }
    if is_new {
        let start = (arena + first * PAGE) as *mut c_void;
        // SAFETY: whole pages of the arena, which is there for the life of the process. They are
        // there afterwards as a write would bring them in, and what they hold stays as it is.
        if unsafe { libc::madvise(start, (end - first) * PAGE, POPULATE_WRITE) } != 0 {
            ARENA.store(0, Ordering::Relaxed);
        }
    }
}

fn arena_and_page_map() {
    // SAFETY: an anonymous private mapping of our own, trimmed to a
    // 2 MiB-aligned arena; `madvise` only changes how it is backed;
    // mimalloc is handed memory nothing else uses, mapped readable and
    // writable and zero, and keeps it for the life of the process. The
    // allocation and free that follow are mimalloc's own pair.
    unsafe {
        let len = ARENA_BYTES + HUGE;
        // A kernel that refuses to overcommit (`vm.overcommit_memory = 2`)
        // charges all of it to the process now, touched or not: an eighth of
        // what it charges for the interpreter's stack.
        let raw = libc::mmap(
            std::ptr::null_mut(),
            len,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE,
            -1,
            0,
        );
        if raw != libc::MAP_FAILED {
            let lead = (HUGE - raw as usize % HUGE) % HUGE;
            if lead > 0 {
                libc::munmap(raw, lead);
            }
            let start = raw.cast::<u8>().add(lead);
            let tail = HUGE - lead;
            if tail > 0 {
                libc::munmap(start.add(ARENA_BYTES).cast(), tail);
            }
            libc::madvise(start.cast(), SMALL_HEAD_BYTES, libc::MADV_NOHUGEPAGE);
            libc::madvise(
                start.add(SMALL_HEAD_BYTES).cast(),
                ARENA_BYTES - SMALL_HEAD_BYTES,
                libc::MADV_HUGEPAGE,
            );
            // Brought in by one call: a page fault each otherwise.
            libc::madvise(start.cast(), ARENA_BOOKS_BYTES, POPULATE_WRITE);
            let mut id: *mut c_void = std::ptr::null_mut();
            // It's said to be memory that isn't there yet, so that mimalloc asks for each piece.
            if !mi_manage_memory(
                start.cast(),
                ARENA_BYTES,
                false,
                false,
                true,
                -1,
                false,
                piece,
                start.cast(),
                &mut id,
            ) {
                libc::munmap(start.cast(), ARENA_BYTES);
            } else {
                ARENA.store(start as usize, Ordering::Relaxed);
            }
        }
        // The page map's first touch, while huge pages are still off.
        mi_free(mi_malloc(16));
        if THP_OFF_HERE.load(Ordering::Relaxed) {
            libc::prctl(libc::PR_SET_THP_DISABLE, 0, 0, 0, 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::{c_long, CString};

    extern "C" {
        /// One of mimalloc's options, by its number in `mi_option_t`; 0,
        /// with nothing read, for a number past the last.
        fn mi_option_get(option: c_int) -> c_long;
    }

    /// mimalloc's options in the order of their numbers (`mi_option_t`,
    /// `include/mimalloc.h`), each with the value it has when the
    /// environment sets none (`mi_options`, `src/options.c`, as this
    /// build's defines leave it; the sizes are in KiB).
    const OPTIONS: [(&str, c_long); 47] = [
        ("show_errors", 0),
        ("show_stats", 0),
        ("verbose", 0),
        ("deprecated_eager_commit", 1),
        ("arena_eager_commit", 2),
        ("purge_decommits", 1),
        ("allow_large_os_pages", 0),
        ("reserve_huge_os_pages", 0),
        ("reserve_huge_os_pages_at", -1),
        ("reserve_os_memory", 0),
        ("deprecated_segment_cache", 0),
        ("deprecated_page_reset", 0),
        ("deprecated_abandoned_page_purge", 0),
        ("deprecated_segment_reset", 0),
        ("deprecated_eager_commit_delay", 1),
        ("purge_delay", 1000),
        ("use_numa_nodes", 0),
        ("disallow_os_alloc", 0),
        ("os_tag", 100),
        ("max_errors", 32),
        ("max_warnings", 32),
        ("deprecated_max_segment_reclaim", 10),
        ("destroy_on_exit", 0),
        ("arena_reserve", 1 << 20),
        ("arena_purge_mult", 1),
        ("deprecated_purge_extend_delay", 1),
        ("disallow_arena_alloc", 0),
        ("retry_on_oom", 400),
        ("visit_abandoned", 0),
        ("guarded_min", 0),
        ("guarded_max", 1 << 30),
        ("guarded_precise", 0),
        ("guarded_sample_rate", 0),
        ("guarded_sample_seed", 0),
        ("generic_collect", 10_000),
        ("page_reclaim_on_free", 0),
        ("page_full_retain", 2),
        ("page_max_candidates", 4),
        ("max_vabits", 0),
        ("pagemap_commit", 0),
        ("page_commit_on_demand", 0),
        ("page_max_reclaim", -1),
        ("page_cross_thread_max_reclaim", 32),
        ("allow_thp", 1),
        ("minimal_purge_size", 0),
        ("arena_max_object_size", 2 << 20),
        ("arena_is_numa_local", 0),
    ];

    /// The child of the test below: a process that has used little of its heap.
    #[test]
    #[ignore = "a helper: the_arenas_books_are_as_long_as_they_are_asked_for runs it"]
    fn helper_arena_books() {
        if !is_child("helper_arena_books") {
            return;
        }
        let page = 1 << 12;
        let arena = ARENA.load(Ordering::Relaxed);
        assert!(arena != 0 && arena % HUGE == 0, "{arena:#x}");
        let mut there = [0u8; 16];
        // SAFETY: 16 pages of the arena, a byte for each.
        let asked = unsafe {
            libc::mincore(
                arena as *mut c_void,
                there.len() * page,
                there.as_mut_ptr().cast(),
            )
        };
        assert_eq!(asked, 0);
        let books = ARENA_BOOKS_BYTES / page;
        for (n, there) in there.iter().enumerate() {
            assert_eq!(there & 1 == 1, n < books, "page {n} of the arena");
        }
        // Each is written to. (The last may be the records' alone, which come
        // with the use of the heap.)
        for n in 0..books - 1 {
            // SAFETY: a page of the arena that is there. Nothing writes to it
            // meanwhile but mimalloc, in other bytes than are compared to zero.
            let books =
                unsafe { std::slice::from_raw_parts((arena + n * page) as *const u8, page) };
            assert!(books.iter().any(|b| *b != 0), "nobody wrote to page {n}");
        }
        held("helper_arena_books");
    }

    /// The pages of mimalloc's books are asked for in one call. One too few
    /// would be a page fault at every start, and one too many a page that
    /// nobody writes to.
    #[test]
    fn the_arenas_books_are_as_long_as_they_are_asked_for() {
        helper_passes("helper_arena_books", &[]).unwrap_or_else(|e| panic!("{e}"));
    }

    /// What kind of pages the system was told to use for the byte at `at`: `Some(true)` for huge
    /// ones. `None` where it has none and takes no advice about them.
    /// How many of `bytes` at `at` are in memory, in pages.
    fn there(at: usize, bytes: usize) -> usize {
        let first = at / PAGE * PAGE;
        let mut there = vec![0u8; (at + bytes).div_ceil(PAGE) - first / PAGE];
        // SAFETY: pages that are mapped, and a byte for each.
        let asked = unsafe {
            libc::mincore(
                first as *mut c_void,
                there.len() * PAGE,
                there.as_mut_ptr().cast(),
            )
        };
        assert_eq!(asked, 0);
        there.iter().filter(|page| **page & 1 == 1).count()
    }

    /// The child of the test below: behind a head full of middling blocks come large ones.
    #[test]
    #[ignore = "a helper: a_piece_for_large_blocks_has_little_in_small_pages runs it"]
    fn helper_large_blocks() {
        if !is_child("helper_large_blocks") {
            return;
        }
        let arena = ARENA.load(Ordering::Relaxed);
        let place = |block: &Vec<u8>| (block.as_ptr() as usize).wrapping_sub(arena);
        // A block of each size that has 512 KiB for itself, until one lies behind the head.
        let sizes = (0..).map(|n| (10 << 10) + n * (2 << 10));
        let mut blocks: Vec<Vec<u8>> = Vec::new();
        for bytes in sizes.take_while(|bytes| *bytes <= 64 << 10) {
            blocks.push(vec![1; bytes]);
            if place(&blocks[blocks.len() - 1]) >= SMALL_HEAD_BYTES {
                break;
            }
        }
        let first = place(&blocks[blocks.len() - 1]);
        let end = SMALL_HEAD_BYTES + HUGE;
        assert!((SMALL_HEAD_BYTES..end).contains(&first), "{first:#x}");
        // And one that has 4 MiB, the first of them in small pages.
        let large = vec![1u8; 100 << 10];
        let (at, begins) = (place(&large), end - AS_MUCH_OF_A_LARGE_PIECE);
        assert!((begins..end).contains(&at), "{at:#x}");
        // The next middling ones have the room between, but for what is kept back.
        let more: Vec<Vec<u8>> = (0..12).map(|_| vec![1; 60 << 10]).collect();
        let lie_in = |room: std::ops::Range<usize>| {
            more.iter()
                .filter(|block| room.contains(&place(block)))
                .count()
        };
        assert!(lie_in(first..begins) > 0);
        assert_eq!(lie_in(begins - SLICE..begins), 0);
        // Behind the large one they begin 2 MiB again, and a third time, and then no more.
        let all: Vec<Vec<u8>> = (0..400).map(|_| vec![1; 60 << 10]).collect();
        assert!(all
            .iter()
            .any(|block| place(block) > ARENA_BYTES - 2 * HUGE));
        let behind = IN_SMALL_PAGES.load(Ordering::Relaxed) & !HEAD;
        assert_eq!(behind.count_ones(), MOST_BEHIND_IT, "{behind:#b}");
    }

    #[test]
    fn a_piece_for_large_blocks_has_little_in_small_pages() {
        held("helper_large_blocks");
    }

    /// The child of the test below: blocks that have grown.
    #[test]
    #[ignore = "a helper: a_block_that_grows_comes_in_whole runs it"]
    fn helper_blocks_that_grow() {
        if !is_child("helper_blocks_that_grow") {
            return;
        }
        let arena = ARENA.load(Ordering::Relaxed);
        let is_small = |block: &Vec<u8>| block.as_ptr() as usize - arena < SMALL_HEAD_BYTES;
        for bytes in [SOME_PAGES, 50_000, 64 << 10] {
            let mut block: Vec<u8> = (0..1000).map(|n| n as u8).collect();
            block.reserve_exact(bytes);
            let at = block.as_ptr() as usize;
            assert!(is_small(&block), "{at:#x} of {arena:#x}");
            // All of it is there, and it has what it had.
            assert!(there(at, bytes) * PAGE >= bytes, "{bytes}");
            assert!(block.iter().enumerate().all(|(n, byte)| *byte == n as u8));
        }
        // One that's made with room for so much may never be filled.
        let made: Vec<u8> = Vec::with_capacity(60_000);
        assert!(is_small(&made));
        assert!(there(made.as_ptr() as usize, 60_000) * PAGE < 30_000);
        // And what lies further on is the system's to bring in, in pages as large as it likes.
        let mut far: Vec<u8> = vec![1; 1000];
        far.reserve_exact(64 << 20);
        assert!(there(far.as_ptr() as usize, far.capacity()) * PAGE < far.capacity() / 2);
    }

    #[test]
    fn a_block_that_grows_comes_in_whole() {
        held("helper_blocks_that_grow");
    }

    /// The bits of a block's pages, wherever it begins and ends.
    #[test]
    fn each_page_is_asked_for_once() {
        // 2 MiB that this binary's blocks don't come to.
        const N: usize = 10;
        let arena = ARENA.load(Ordering::Relaxed);
        let bits = || {
            let words = ASKED_FOR.iter().skip(N * HUGE / PAGE / 64).take(9);
            let words = words.map(|word| word.load(Ordering::Relaxed).count_ones());
            words.sum::<u32>()
        };
        let asks = |from: usize, bytes: usize| {
            comes_in((arena + N * HUGE + from) as *mut u8, bytes);
            bits()
        };
        // Huge pages are the system's.
        assert_eq!(asks(0, 64 * PAGE), 0);
        IN_SMALL_PAGES.fetch_or(1 << N, Ordering::Relaxed);
        // From the last byte of a page to the first of another, over the end of a word.
        assert_eq!(asks(61 * PAGE - 1, 5 * PAGE + 2), 7);
        assert_eq!(asks(61 * PAGE - 1, 5 * PAGE + 2), 7);
        assert_eq!(asks(0, 128 * PAGE), 128);
        // And not into the next 2 MiB.
        assert_eq!(asks(510 * PAGE, 9 * PAGE), 130);
        IN_SMALL_PAGES.fetch_and(!(1 << N), Ordering::Relaxed);
    }

    fn is_huge(at: usize) -> Option<bool> {
        let maps = std::fs::read_to_string("/proc/self/smaps").expect("the system's own");
        let mut is_there = false;
        for line in maps.lines() {
            let word = line.split_whitespace().next().unwrap_or("");
            if let Some((from, to)) = word.split_once('-') {
                let number = |hex| usize::from_str_radix(hex, 16);
                if let (Ok(from), Ok(to)) = (number(from), number(to)) {
                    is_there = (from..to).contains(&at);
                }
            } else if is_there && word == "VmFlags:" {
                let has = |flag| line.split_whitespace().any(|one| one == flag);
                return has("hg").then_some(true).or(has("nh").then_some(false));
            }
        }
        panic!("nothing is at {at:#x}");
    }
    /// What kind of pages four times 2 MiB behind the head have, when blocks of `bytes` have come
    /// to the last of them.
    fn behind_the_head(bytes: usize) -> Vec<Option<bool>> {
        let behind = ARENA.load(Ordering::Relaxed) + SMALL_HEAD_BYTES;
        let unit = |n: usize| behind + n * HUGE;
        for _ in 0..ARENA_BYTES / bytes {
            // SAFETY: a block that is never let go of.
            let block = unsafe { mi_malloc(bytes) } as usize;
            if (unit(3)..unit(4)).contains(&block) {
                assert!(!is_huge(behind - 1).unwrap_or(false));
                return (0..4).map(|n| is_huge(unit(n))).collect();
            }
        }
        panic!("no block of {bytes} bytes lies so far behind the head");
    }

    /// The child of the test below: the head is filled with blocks of 60 KB.
    #[test]
    #[ignore = "a helper: a_program_that_has_just_outgrown_the_head_has_small_pages_behind_it runs it"]
    fn helper_middling_blocks() {
        if is_child("helper_middling_blocks") {
            let kinds = behind_the_head(60_000);
            let (small, huge) = (Some(false), Some(true));
            let is_right = kinds == [small, small, small, huge] || kinds == [None; 4];
            assert!(is_right, "{kinds:?}");
            held("helper_middling_blocks");
        }
    }

    /// The child of the test below: the head is filled with blocks of 4 KB.
    #[test]
    #[ignore = "a helper: a_program_that_has_just_outgrown_the_head_has_small_pages_behind_it runs it"]
    fn helper_small_blocks() {
        if is_child("helper_small_blocks") {
            let kinds = behind_the_head(4_000);
            assert!(kinds == [Some(true); 4] || kinds == [None; 4], "{kinds:?}");
            held("helper_small_blocks");
        }
    }

    /// 2 MiB behind the head are in small pages where the first that comes there is a piece for
    /// blocks of 8 to 64 KiB, which may hold one of them, and that's so three times. A piece for
    /// smaller ones says that the head is full of those, and has a huge page.
    #[test]
    fn a_program_that_has_just_outgrown_the_head_has_small_pages_behind_it() {
        for helper in ["helper_middling_blocks", "helper_small_blocks"] {
            helper_passes(helper, &[]).unwrap_or_else(|e| panic!("{e}"));
        }
    }

    /// The variable that tells a helper below which child it is.
    const CHILD_VAR: &str = "CIG_TEST_MIMALLOC_OPTIONS";

    /// Every option's value, by its number.
    fn values() -> Vec<c_long> {
        (0..OPTIONS.len())
            // SAFETY: `mi_option_get` takes any number.
            .map(|number| unsafe { mi_option_get(number as c_int) })
            .collect()
    }

    /// What a helper prints once its assertions have held. A helper
    /// that returns before them prints nothing, and its parent fails.
    const HELD: &str = "heap-helper-held";

    /// Say that `helper`'s assertions have held.
    fn held(helper: &str) {
        println!("{HELD}: {helper}");
    }

    /// This test binary again, running one helper in an environment
    /// that sets no option of mimalloc's but through `variables`: did
    /// the helper pass, and say that its assertions held?
    fn helper_passes(helper: &str, variables: &[(&str, &str)]) -> Result<(), String> {
        use std::process::{Command, Stdio};
        use wait_timeout::ChildExt;
        let mut command = Command::new(std::env::current_exe().expect("this test binary"));
        for (name, _) in std::env::vars_os() {
            let lower = name.to_string_lossy().to_ascii_lowercase();
            if lower.starts_with("mimalloc_") {
                command.env_remove(name);
            }
        }
        let mut child = command
            .args(["--ignored", "--exact", "--test-threads=1", "--nocapture"])
            .arg(format!("head::tests::{helper}"))
            .env(CHILD_VAR, helper)
            .envs(variables.iter().copied())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start the helper");
        if child
            .wait_timeout(std::time::Duration::from_secs(120))
            .expect("wait")
            .is_none()
        {
            child.kill().ok();
            child.wait().ok();
            return Err(format!("{helper} did not finish in 120 s"));
        }
        let out = child.wait_with_output().expect("the helper's output");
        let said = String::from_utf8_lossy(&out.stdout);
        let held = said.contains(&format!("{HELD}: {helper}\n"));
        if out.status.success() && said.contains("1 passed") && held {
            Ok(())
        } else {
            Err(format!("{said}\n{}", String::from_utf8_lossy(&out.stderr)))
        }
    }

    /// Is this process the child a test started to run `helper`?
    fn is_child(helper: &str) -> bool {
        std::env::var(CHILD_VAR).is_ok_and(|v| v == helper)
    }

    #[test]
    fn a_variable_names_an_option_when_it_begins_mimalloc_in_either_case() {
        let named = |variables: &[&str]| {
            let held: Vec<CString> = variables
                .iter()
                .map(|v| CString::new(*v).expect("no NUL"))
                .collect();
            let mut list: Vec<*const c_char> = held.iter().map(|v| v.as_ptr()).collect();
            list.push(std::ptr::null());
            // SAFETY: NUL-terminated strings that outlive the call,
            // and a null pointer after the last.
            unsafe { names_an_option(list.as_ptr()) }
        };
        assert!(!named(&[]));
        let others = [
            "PATH=/usr/bin:/bin",
            "HOME=/home/a",
            "M=1",
            "",
            "=",
            "mimalloc",
            "MIMALLOC",
            "MIMALLOC=1",
            "MIMALLOCX_VERBOSE=1",
            "MI_MALLOC_VERBOSE=1",
            "XMIMALLOC_VERBOSE=1",
            "CIG_MIMALLOC_VERBOSE=1",
        ];
        assert!(!named(&others));
        for one in [
            "MIMALLOC_VERBOSE=1",
            "mimalloc_verbose=1",
            "MiMaLlOc_Purge_Delay=0",
            "MIMALLOC_RESET_DELAY=5",
            "MIMALLOC_NOT_AN_OPTION=1",
            "MIMALLOC_=",
            "mimalloc_",
        ] {
            assert!(named(&[one]), "{one}");
            let mut first = vec![one];
            first.extend(others);
            assert!(named(&first), "{one} first");
            let mut last = others.to_vec();
            last.push(one);
            assert!(named(&last), "{one} last");
        }
    }

    /// The child of the test below: nothing in its environment sets an
    /// option, so `small_head` read them from an empty list.
    #[test]
    #[ignore = "a helper: every_option_has_its_own_value_when_the_environment_sets_none runs it"]
    fn helper_options_unset() {
        if !is_child("helper_options_unset") {
            return;
        }
        // An option mimalloc has not come to yet is still read from
        // the environment when it does: `os_tag` is read on macOS only.
        // That holds for a build by gcc (`musl-gcc`, as CI and the
        // release build), where mimalloc's constructor runs after
        // `small_head`; built by clang its constructor runs first, reads
        // every option, and this expectation would not hold.
        // SAFETY: only this one test runs in this process, so no
        // other thread reads the environment meanwhile.
        unsafe { std::env::set_var("MIMALLOC_OS_TAG", "77") };
        for (got, (name, value)) in values().iter().zip(OPTIONS) {
            let want = if name == "os_tag" { 77 } else { value };
            assert_eq!(*got, want, "{name}");
        }
        // SAFETY: `mi_option_get` takes any number.
        assert_eq!(unsafe { mi_option_get(OPTIONS.len() as c_int) }, 0);
        held("helper_options_unset");
    }

    #[test]
    fn every_option_has_its_own_value_when_the_environment_sets_none() {
        helper_passes("helper_options_unset", &[]).unwrap_or_else(|e| panic!("{e}"));
    }

    /// The child of the test below: its environment sets three options,
    /// one in lower case and one under its older name.
    #[test]
    #[ignore = "a helper: an_option_set_in_the_environment_is_read_from_it runs it"]
    fn helper_options_set() {
        if !is_child("helper_options_set") {
            return;
        }
        for (got, (name, value)) in values().iter().zip(OPTIONS) {
            let want = match name {
                "purge_delay" => 7,
                "arena_purge_mult" => 3,
                "purge_decommits" => 0,
                _ => value,
            };
            assert_eq!(*got, want, "{name}");
        }
        held("helper_options_set");
    }

    #[test]
    fn an_option_set_in_the_environment_is_read_from_it() {
        let variables = [
            ("MIMALLOC_PURGE_DELAY", "7"),
            ("mimalloc_arena_purge_mult", "3"),
            ("MIMALLOC_RESET_DECOMMITS", "off"),
        ];
        helper_passes("helper_options_set", &variables).unwrap_or_else(|e| panic!("{e}"));
    }

    /// The child of the test below: what `options_read` shows the code
    /// it runs, and what it leaves behind. Its environment sets no
    /// option when it starts.
    #[test]
    #[ignore = "a helper: the_environment_is_hidden_only_when_it_sets_no_option_and_is_always_put_back runs it"]
    fn helper_options_read() {
        if !is_child("helper_options_read") {
            return;
        }
        // One `options_read`: the list its code saw, whether that list
        // was empty, and the list afterwards.
        let look = || {
            let (mut seen, mut empty) = (std::ptr::null(), false);
            // SAFETY: only this one test runs in this process, so no
            // other thread reads or writes the environment meanwhile;
            // the list is read while `options_read` keeps it alive.
            unsafe {
                options_read(|| {
                    seen = environ;
                    empty = (*environ).is_null();
                });
                (seen, empty, environ)
            }
        };
        let check = |what: &str, hidden: bool| {
            // SAFETY: as above. The list is put back by hand before
            // anything is asserted, so a failure is reported by a
            // process whose environment is in place.
            let real = unsafe { environ };
            let (seen, empty, after) = look();
            unsafe { environ = real };
            assert_eq!(after, real, "{what}: the environment was not put back");
            if hidden {
                assert!(seen != real && empty, "{what}: the environment was shown");
            } else {
                assert!(seen == real && !empty, "{what}: the environment was hidden");
            }
        };
        check("no variable of mimalloc's", true);
        for variable in [
            "MIMALLOC_OS_TAG",
            "mimalloc_os_tag",
            "MiMalloc_Not_An_Option",
        ] {
            // SAFETY: as above.
            unsafe { std::env::set_var(variable, "1") };
            check(variable, false);
            // SAFETY: as above.
            unsafe { std::env::remove_var(variable) };
            check("the variable gone again", true);
        }
        // And when the code it runs panics, silently here.
        // SAFETY: as above.
        let real = unsafe { environ };
        let hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        // SAFETY: as above.
        let ended = std::panic::catch_unwind(|| unsafe {
            options_read(|| panic!("a read that panics"));
        });
        // SAFETY: as above.
        let after = unsafe { environ };
        unsafe { environ = real };
        std::panic::set_hook(hook);
        assert!(ended.is_err());
        assert_eq!(after, real, "a panic left the environment hidden");
        held("helper_options_read");
    }

    #[test]
    fn the_environment_is_hidden_only_when_it_sets_no_option_and_is_always_put_back() {
        helper_passes("helper_options_read", &[]).unwrap_or_else(|e| panic!("{e}"));
    }
}
