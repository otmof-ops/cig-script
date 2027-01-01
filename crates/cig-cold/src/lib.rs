// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2
//! What no run of a release's training came to is packed in its file, and comes out when somebody
//! comes there (cig-script's decision 0059).
//!
//! That's more than half of cig's code, and what the unwinder reads when something panics.
//! `scripts/pack_cold.py` takes it out of the linked file. It keeps its addresses, where nothing may
//! be read, written or run, and the file has it packed, in blocks of 64 KB. Whoever comes to one
//! faults. The handler here unpacks that block, puts it where it belongs, and the instruction that
//! faulted runs again. A binary takes it with one line at the root of its `main.rs`:
//!
//! ```
//! cig_cold::take!();
//! ```
//!
//! That's for the static builds on Linux, and nothing on any other target. Where nothing was
//! packed it costs one look at a number when the program starts.
//!
//! **No page can ever be written and run,** and nobody can say at run time what is unpacked: where the
//! blocks lie stands among the constants. A block is unpacked into new memory that nobody else
//! has. That gets the rights it needs, to be read and run and no more to be written, and is moved to
//! its place. Some systems let nothing run that was written (SELinux for a service, systemd's
//! `MemoryDenyWriteExecute=`). There the block goes into a file that lies in memory and has no name,
//! and that is mapped to be read and run. Where neither is allowed the process says so and ends
//! (`E811`).
//!
//! **The handler may be entered anywhere:** by any thread, by two at once for the same block, and
//! in the child of a `fork`. So it takes nothing from the heap and waits for no lock. Two that
//! unpack the same block put the same bytes at the same place, one after the other. It runs on the
//! stack of whoever came there, which has room wherever a function may be called.
//!
//! What it needs itself can't be packed: the linker is told to keep this crate, the unpacker, the
//! C library, the heap and the unwinder (`KEPT` in `scripts/start_first.py`).
//!
//! **What the system reads for a program can't be packed either.** A call of the system that is
//! given an address in there gets an error, and nobody faults. So constants stay as they are: cig
//! writes them out.

#![no_std]

#[cfg(all(target_os = "linux", target_env = "musl", target_pointer_width = "64"))]
mod met {
    use core::ffi::{c_int, c_long, c_void};
    use core::ptr::{addr_of, addr_of_mut, null_mut, read_volatile};
    use core::sync::atomic::{AtomicBool, AtomicU16, Ordering};

    /// A part of the program that is packed: where it lies, from the program's beginning, how
    /// long it is, whether it's code, and the number of its first block.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Part {
        at: usize,
        len: usize,
        runs: usize,
        first: usize,
    }

    /// What `scripts/pack_cold.py` writes into the linked program, by [`MARK`]: where this lies,
    /// the size of a block, where the packed blocks lie, how many they are, and the parts.
    #[repr(C, align(16))]
    struct Packed {
        mark: [u64; 2],
        own: usize,
        block: usize,
        blocks: usize,
        count: usize,
        parts: [Part; 2],
    }

    const MARK: [u64; 2] = [0x3144_4c4f_4347_4943, 0x9e37_79b9_7f4a_7c15];
    const NO: Part = Part {
        at: 0,
        len: 0,
        runs: 0,
        first: 0,
    };

    /// Among the constants, where nobody can write it once the program runs: whoever could would say
    /// what is brought in to be run.
    #[used]
    #[link_section = ".rodata.cig_cold"]
    static PACKED: Packed = Packed {
        mark: MARK,
        own: 0,
        block: 0,
        blocks: 0,
        count: 0,
        parts: [NO, NO],
    };

    /// The room that the unpacker asks for (`ZSTD_estimateDCtxSize`), and some more.
    const WORK: usize = 192 * 1024;

    /// Room for one at a time. Whoever finds it taken asks the system for its own.
    #[repr(C, align(64))]
    struct Room([u8; WORK]);
    static mut ROOM: Room = Room([0; WORK]);
    static TAKEN: AtomicBool = AtomicBool::new(false);

    /// The most blocks that a program may have (`BLOCKS` in `scripts/pack_cold.py`), how often somebody
    /// came to each, and how often is too often. Threads may come to one together. But who writes
    /// into code faults again when it's there, and would for ever.
    const BLOCKS: usize = 1024;
    const OFTEN: u16 = 2000;
    static COMES: [AtomicU16; BLOCKS] = [const { AtomicU16::new(0) }; BLOCKS];

    /// What the process says where neither way is allowed, and where a block isn't what was packed. It
    /// ends with the code of an error of the environment's.
    const REFUSED: &[u8] = b"error[E811 usage]: a part of this program is packed, and this system lets no memory run that a program has written\n  = hint: allow it for this program, or use a cig that is built from its source: cargo build --release packs nothing\n  = explain: cig explain E811\n";
    const DAMAGED: &[u8] = b"error[E811 usage]: a part of this program is packed, and it doesn't unpack: the file is damaged, or there is no memory left\n  = hint: install it again\n  = explain: cig explain E811\n";
    const ENDS: usize = 3;

    // Its C library is what's wanted. The first of these two it has only for who links it statically, and
    // the crate names it no more than that.
    use zstd_sys as _;
    extern "C" {
        fn ZSTD_initStaticDCtx(room: *mut c_void, len: usize) -> *mut c_void;
        fn ZSTD_decompressDCtx(
            by: *mut c_void,
            to: *mut c_void,
            room: usize,
            from: *const c_void,
            len: usize,
        ) -> usize;
    }

    /// One call of the system. The C library's own would set `errno`, which belongs to whoever
    /// faulted.
    #[inline(always)]
    unsafe fn call(which: c_long, a: [usize; 6]) -> isize {
        let said: isize;
        #[cfg(target_arch = "x86_64")]
        // SAFETY: the system's own way, with every register that it changes named. What the call
        // does to memory is the caller's to answer for.
        unsafe {
            core::arch::asm!(
                "syscall",
                inlateout("rax") which as isize => said,
                in("rdi") a[0], in("rsi") a[1], in("rdx") a[2],
                in("r10") a[3], in("r8") a[4], in("r9") a[5],
                lateout("rcx") _, lateout("r11") _,
                options(nostack),
            );
        }
        #[cfg(target_arch = "aarch64")]
        // SAFETY: as above.
        unsafe {
            core::arch::asm!(
                "svc 0",
                in("x8") which,
                inlateout("x0") a[0] as isize => said,
                in("x1") a[1], in("x2") a[2], in("x3") a[3], in("x4") a[4], in("x5") a[5],
                options(nostack),
            );
        }
        said
    }

    const fn failed(said: isize) -> bool {
        said < 0 && said > -4096
    }

    /// `len` bytes of new memory that can be written, or 0. It comes in at once, and not with a fault
    /// for each page: all of it is written next.
    unsafe fn new_memory(len: usize) -> usize {
        let write = (libc::PROT_READ | libc::PROT_WRITE) as usize;
        let how = (libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_POPULATE) as usize;
        // SAFETY: memory at no place that anybody has.
        let own = unsafe { call(libc::SYS_mmap, [0, len, write, how, usize::MAX, 0]) };
        if failed(own) {
            0
        } else {
            own as usize
        }
    }

    /// The memory at `own` gets its rights and goes to `to`.
    unsafe fn moved(own: usize, len: usize, to: usize, rights: usize) -> bool {
        // SAFETY: memory of the caller's, which is gone from there afterwards, over a block that
        // nobody can have used yet, or has just like this from another thread.
        unsafe {
            let over = (libc::MREMAP_MAYMOVE | libc::MREMAP_FIXED) as usize;
            call(libc::SYS_mprotect, [own, len, rights, 0, 0, 0]) == 0
                && call(libc::SYS_mremap, [own, len, len, over, to, 0]) == to as isize
        }
    }

    /// The memory at `own` goes into a file in memory, and that is mapped at `to`.
    unsafe fn by_a_file(own: usize, len: usize, to: usize, rights: usize) -> bool {
        const CLOEXEC: usize = 1;
        // Since Linux 6.3 such a file says whether it may ever run. Before, nobody knows the word.
        const RUNS: usize = 0x10;
        let name = c"cig".as_ptr() as usize;
        // SAFETY: a name, flags, and then the file that came of it. `own` is the caller's, and
        // what's mapped over is the block that's asked for.
        unsafe {
            let made = |flags| call(libc::SYS_memfd_create, [name, flags, 0, 0, 0, 0]);
            let mut file = made(CLOEXEC | RUNS);
            if failed(file) {
                file = made(CLOEXEC);
            }
            if failed(file) {
                return false;
            }
            let file = file as usize;
            let all = call(libc::SYS_write, [file, own, len, 0, 0, 0]) == len as isize;
            let how = (libc::MAP_PRIVATE | libc::MAP_FIXED) as usize;
            let there = all && call(libc::SYS_mmap, [to, len, rights, how, file, 0]) == to as isize;
            call(libc::SYS_close, [file, 0, 0, 0, 0, 0]);
            there
        }
    }

    /// The bytes from `from` up to `end`, unpacked into the `len` bytes at `to`.
    unsafe fn read(from: *const u8, end: *const u8, to: usize, len: usize) -> bool {
        let everybodys = !TAKEN.swap(true, Ordering::Acquire);
        // SAFETY: the room is this call's alone: the one of everybody where nobody had taken it,
        // or some that the system has just given. The rest is the caller's to answer for.
        unsafe {
            let room = if everybodys {
                addr_of_mut!(ROOM) as usize
            } else {
                new_memory(WORK)
            };
            let by = if room == 0 {
                null_mut()
            } else {
                ZSTD_initStaticDCtx(room as *mut c_void, WORK)
            };
            let size = end as usize - from as usize;
            let whole = !by.is_null()
                && ZSTD_decompressDCtx(by, to as *mut c_void, len, from.cast(), size) == len;
            if everybodys {
                TAKEN.store(false, Ordering::Release);
            } else if room != 0 {
                call(libc::SYS_munmap, [room, WORK, 0, 0, 0, 0]);
            }
            whole
        }
    }

    /// Block `n` of `part`, unpacked and where it belongs, or what there is to say.
    unsafe fn unpack(
        program: usize,
        packed: &Packed,
        part: Part,
        n: usize,
    ) -> Result<(), &'static [u8]> {
        // SAFETY: what the script wrote into this program: the ends of all blocks, one after the
        // other, and then the blocks.
        unsafe {
            let ends = (program + packed.blocks) as *const u32;
            let blocks = ends.add(packed.count + 1).cast::<u8>();
            let from = blocks.add(*ends.add(part.first + n) as usize);
            let end = blocks.add(*ends.add(part.first + n + 1) as usize);
            let at = n * packed.block;
            let (to, len) = (program + part.at + at, (part.len - at).min(packed.block));
            let rights = libc::PROT_READ | if part.runs != 0 { libc::PROT_EXEC } else { 0 };
            let own = new_memory(len);
            if own == 0 || !read(from, end, own, len) {
                return Err(DAMAGED);
            }
            if moved(own, len, to, rights as usize) {
                return Ok(());
            }
            // (Its rights may be changed already, and then it can be read still.)
            let there = by_a_file(own, len, to, rights as usize);
            call(libc::SYS_munmap, [own, len, 0, 0, 0, 0]);
            if there {
                Ok(())
            } else {
                Err(REFUSED)
            }
        }
    }

    /// Somebody came to an address that it may not read, write or run.
    unsafe extern "C" fn met(signal: c_int, info: *mut libc::siginfo_t, _: *mut c_void) {
        // SAFETY: the system hands this handler what it knows of the fault. `read_volatile`: the
        // compiler may know that nobody writes the table, and it's written behind its back, before
        // the program runs.
        unsafe {
            let packed = read_volatile(addr_of!(PACKED));
            let program = addr_of!(PACKED) as usize - packed.own;
            let at = ((*info).si_addr() as usize).wrapping_sub(program);
            for part in packed.parts {
                let within = at.wrapping_sub(part.at);
                let block = part.first + within / packed.block;
                if within < part.len
                    && block < BLOCKS
                    && COMES[block].fetch_add(1, Ordering::Relaxed) < OFTEN
                {
                    if let Err(say) = unpack(program, &packed, part, within / packed.block) {
                        let text = [2, say.as_ptr() as usize, say.len(), 0, 0, 0];
                        call(libc::SYS_write, text);
                        call(libc::SYS_exit_group, [ENDS, 0, 0, 0, 0, 0]);
                    }
                    return;
                }
            }
            // Nobody's, or one that the block doesn't help: the process ends by it as it did before
            // there was this handler, when the instruction runs again.
            let mut plain: libc::sigaction = core::mem::zeroed();
            plain.sa_sigaction = libc::SIG_DFL;
            libc::sigaction(signal, &plain, null_mut());
        }
    }

    /// Before the first function of Rust's runs ([`take!`](crate::take)).
    ///
    /// # Safety
    /// Once, while the program has one thread.
    pub unsafe extern "C" fn first() {
        // SAFETY: one signal's handler, and the table as `met` reads it.
        unsafe {
            if read_volatile(addr_of!(PACKED.count)) == 0 {
                return;
            }
            let mut ours: libc::sigaction = core::mem::zeroed();
            ours.sa_sigaction = met as *const () as usize;
            ours.sa_flags = libc::SA_SIGINFO | libc::SA_NODEFER;
            libc::sigaction(libc::SIGSEGV, &ours, null_mut());
        }
    }
}

#[cfg(all(target_os = "linux", target_env = "musl", target_pointer_width = "64"))]
#[doc(hidden)]
pub use met::first;

/// The handler for a binary, by one line at the root of its `main.rs`.
#[macro_export]
macro_rules! take {
    () => {
        #[cfg(all(target_os = "linux", target_env = "musl", target_pointer_width = "64"))]
        const _: () = {
            // The C library calls what stands here before `main`, in the order of their numbers.
            #[used]
            #[link_section = ".init_array.00099"]
            static FIRST: unsafe extern "C" fn() = $crate::first;
        };
    };
}
