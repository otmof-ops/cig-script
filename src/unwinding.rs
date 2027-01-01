// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! One function of the unwinder, for the static builds on Linux.
//!
//! A release's functions are split by what its training ran
//! (`scripts/build-release.py`), and what one does when it's unwound lies in
//! its other half then. The table that says what that is begins with where the
//! half lies. Rust reads such a table as it's meant. But LLVM's unwinder, as
//! Rust brings it for musl, has its messages for debugging on, and one of them
//! says of each such table that it begins in another way than most: twenty
//! lines around the one that a crash has to say. So the linker wraps the
//! function that says it (`build.rs`), and it's answered here.
//!
//! A binary has it by one line at its root,
//! [`unwinds_quietly!`](crate::unwinds_quietly).

#[cfg(all(target_os = "linux", target_env = "musl", target_pointer_width = "64"))]
mod answered {
    use core::ffi::{c_int, c_void};

    /// What the unwinder knows of a function: `unw_proc_info_t` of its
    /// `libunwind.h`, with the function's table as the third word.
    type Known = [usize; 9];

    extern "C" {
        fn __unw_get_proc_info(at: *mut c_void, known: *mut Known) -> c_int;
    }

    /// What the linker makes of `_Unwind_GetLanguageSpecificData`: where the
    /// table of the function at `context` lies, and 0 where it has none.
    ///
    /// # Safety
    /// `context` is what the unwinder hands to the function that reads the
    /// table.
    #[no_mangle]
    pub unsafe extern "C" fn __wrap__Unwind_GetLanguageSpecificData(context: *mut c_void) -> usize {
        let mut known: Known = [0; 9];
        // SAFETY: a context is the unwinder's own cursor, and the structure is
        // six words, two halves of one and two more.
        match unsafe { __unw_get_proc_info(context, &mut known) } {
            0 => known[2],
            _ => 0,
        }
    }
}

#[cfg(all(target_os = "linux", target_env = "musl", target_pointer_width = "64"))]
#[doc(hidden)]
pub use answered::__wrap__Unwind_GetLanguageSpecificData;

/// The unwinder's one wrapped function ([`mod@crate::unwinding`]) for a static
/// binary on Linux, whose build script has the linker wrap it, and nothing on
/// any other target.
#[macro_export]
macro_rules! unwinds_quietly {
    () => {
        #[cfg(all(target_os = "linux", target_env = "musl", target_pointer_width = "64"))]
        const _: () = {
            #[used]
            static TABLE_OF: unsafe extern "C" fn(*mut core::ffi::c_void) -> usize =
                $crate::unwinding::__wrap__Unwind_GetLanguageSpecificData;
        };
    };
}
