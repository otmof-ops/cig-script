// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! What native code knows of a value in a frame (since interface 4, where a
//! register is 16 bytes; before it one was 24): a register's size and
//! alignment, where its tag is, where its number or bool payload is, and
//! the tag number of each kind of value a register can carry.
//!
//! The tags are a flat numbering from 0 to [`TAG_COUNT`] minus one, so a
//! tag fits in a `u8` and the set of all tags fits in [`TAG_COUNT`] bits.
//! The first four ([`NULL`], [`BOOL`], [`INT`], [`FLOAT`]) are the
//! values native code writes inline; [`OWNS`] is the first tag of a
//! kind whose payload owns memory, and the owning kinds follow it as
//! [`STR`], [`LIST`], [`MAP`], [`FUNC`], [`BUILTIN`], [`MODULE`] and
//! [`CHAIN`].
//!
//! A runtime's value type agrees with these constants when the tag byte
//! of its `null`, its `true`, an `int(i)` and a `float(f)` are
//! [`NULL`], [`BOOL`], [`INT`] and [`FLOAT`], and the payload at
//! [`PAYLOAD`] is `1`, the int's `i64` and the float's `f64`
//! respectively. [`agrees`] checks that.

/// A register's size: the distance from one register of a frame to the
/// next.
pub const SIZE: usize = 16;

/// Where a value's tag is, in a register: one byte.
pub const TAG: usize = 0;

/// Where an int's `i64`, a float's `f64` and a bool's byte (0 or 1)
/// are, in a register.
pub const PAYLOAD: usize = 8;

/// The tag of `null`. Its payload is not read.
pub const NULL: u8 = 0;

/// The tag of a bool. Its payload is one byte, 0 or 1. The seven bytes
/// behind it are nobody's: native code need not write them, and what reads
/// a bool looks at the first byte alone.
pub const BOOL: u8 = 1;

/// The tag of a 64-bit signed integer. Its payload is the int's `i64`.
pub const INT: u8 = 2;

/// The tag of a 64-bit IEEE 754 float. Its payload is the float's
/// `f64` bits.
pub const FLOAT: u8 = 3;

/// The first tag of a value that owns memory. Native code never writes
/// over a register whose tag is this or more, and never copies such a
/// value. Equal to [`STR`], the first owning kind.
pub const OWNS: u8 = 4;

/// The tag of a string. The first tag whose value owns memory, so it
/// is equal to [`OWNS`].
pub const STR: u8 = OWNS;

/// The tag of a list.
pub const LIST: u8 = 5;

/// The tag of a map.
pub const MAP: u8 = 6;

/// The tag of a script-defined function.
pub const FUNC: u8 = 7;

/// The tag of a built-in function.
pub const BUILTIN: u8 = 8;

/// The tag of a module (a namespace of built-ins and values).
pub const MODULE: u8 = 9;

/// The tag of a chain (an ordered list of named steps).
pub const CHAIN: u8 = 10;

/// How many tags there are: a tag is a number below this one.
pub const TAG_COUNT: u8 = 11;

/// The name of a tag: `null`, `bool`, `int`, `float`,
/// `string`, `list`, `map`, `function`, `builtin`, `module`, `chain`.
/// `None` for a number that is not a tag.
///
/// These are the runtime's own names for the kinds of value, except
/// that the two function tags take two names: a script-defined function
/// is `function` and a built-in function is `builtin`.
pub const fn name(tag: u8) -> Option<&'static str> {
    match tag {
        NULL => Some("null"),
        BOOL => Some("bool"),
        INT => Some("int"),
        FLOAT => Some("float"),
        STR => Some("string"),
        LIST => Some("list"),
        MAP => Some("map"),
        FUNC => Some("function"),
        BUILTIN => Some("builtin"),
        MODULE => Some("module"),
        CHAIN => Some("chain"),
        _ => None,
    }
}

// The eleven tags are 0 to 10 in that order, with no gap, and STR is
// the first owning tag. Native code reads the tag byte by number, and
// the set of all tags fits in a `u16` only while this holds.
const _: () = {
    assert!(NULL == 0);
    assert!(BOOL == 1);
    assert!(INT == 2);
    assert!(FLOAT == 3);
    assert!(OWNS == 4);
    assert!(STR == OWNS);
    assert!(LIST == 5);
    assert!(MAP == 6);
    assert!(FUNC == 7);
    assert!(BUILTIN == 8);
    assert!(MODULE == 9);
    assert!(CHAIN == 10);
    assert!(TAG_COUNT == 11);
};

/// A value type agrees with the constants of this module. Given the
/// type's `null`, its `true`, its `int(i)` and its `float(f)`: it reads
/// the tag byte of each, the payload byte a bool initializes, and the
/// payload words an int and a float initialize, and nothing else (no
/// padding byte is read).
///
/// Call with a type of size [`SIZE`] and alignment `8`: the runtime's
/// own value type, pinned to those by compile-time assertions where
/// pointers are 64 bits. The function returns `false` for a smaller
/// type ([`PAYLOAD`] + 8 bytes at least are read), as the value is on a
/// 32-bit target.
pub fn agrees<T>(null: &T, yes: &T, int: (&T, i64), float: (&T, f64)) -> bool {
    if core::mem::size_of::<T>() < PAYLOAD + 8 {
        return false;
    }
    // SAFETY: each argument is a shared reference to a `T` of at least
    // PAYLOAD + 8 = 16 bytes (checked above). TAG = 0 is in range and
    // reads one byte through `*const u8`, which has no alignment
    // requirement. PAYLOAD = 8 is in range and reads one byte (the
    // bool) or eight bytes (the int and the float), byte by byte
    // through `*const u8`. Every byte read is initialized by the
    // caller's value: the tag byte of the discriminant for the four
    // values, the bool's payload byte, and the int's and the float's
    // eight payload bytes. No padding byte is read, so an
    // uninitialized byte of the type is never read. The reads borrow
    // each value for the length of the read, and the references
    // outlive the call.
    #[allow(unsafe_code)]
    unsafe {
        let tag_of = |v: &T| -> u8 { *(v as *const T as *const u8).add(TAG) };
        let byte_at = |v: &T, at: usize| -> u8 { *(v as *const T as *const u8).add(at) };
        if tag_of(null) != NULL {
            return false;
        }
        if tag_of(yes) != BOOL {
            return false;
        }
        if byte_at(yes, PAYLOAD) != 1 {
            return false;
        }
        let (int_val, int_bits) = int;
        if tag_of(int_val) != INT {
            return false;
        }
        let mut bytes = [0u8; 8];
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = byte_at(int_val, PAYLOAD + i);
        }
        if i64::from_ne_bytes(bytes) != int_bits {
            return false;
        }
        let (float_val, float_bits) = float;
        if tag_of(float_val) != FLOAT {
            return false;
        }
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = byte_at(float_val, PAYLOAD + i);
        }
        if f64::from_ne_bytes(bytes).to_bits() != float_bits.to_bits() {
            return false;
        }
        true
    }
}

/// Whether a value of the runtime's lies in a register as this module says: as
/// large as one, and with its word where a word may lie. It is not so where a
/// pointer has 32 bits, and no machine code is made for such a processor.
///
/// Every door that hands over a value asks this, and the answer is the same for all of a build.
/// So nobody is called for it.
#[inline(always)]
pub(crate) const fn is_laid_out<T>() -> bool {
    core::mem::size_of::<T>() == SIZE && core::mem::align_of::<T>() <= PAYLOAD
}

/// The tag and the word of a value, as a call hands it over. It goes on holding
/// what it holds. A value of another layout ([`is_laid_out`]) is null.
#[inline(always)]
pub fn taken_apart<T>(v: &T) -> (u8, u64) {
    if !is_laid_out::<T>() {
        return (NULL, 0);
    }
    let at = core::ptr::from_ref(v).cast::<u8>();
    // SAFETY: a value of sixteen bytes that is laid out as this module says. Its
    // tag is one that every value has, and says how much of the word is there: of
    // null nothing, of a bool a byte, and of any other kind all of it.
    #[allow(unsafe_code)]
    unsafe {
        let tag = at.add(TAG).read();
        let word = match tag {
            NULL => 0,
            BOOL => u64::from(at.add(PAYLOAD).read()),
            _ => at.add(PAYLOAD).cast::<u64>().read(),
        };
        (tag, word)
    }
}

/// `to` is the value of this tag and this word from here on, and its holder. What it
/// was is not let go of: whoever calls this has made it null.
///
/// # Safety
///
/// The two are of a value that a function gave back, which has a holder that nobody
/// else counts on.
#[allow(unsafe_code)]
pub(crate) unsafe fn put_together<T>(to: &mut T, tag: u8, word: u64) {
    if is_laid_out::<T>() {
        // SAFETY: the caller's own terms, and a place for a `T`. Nothing is let go of there.
        unsafe { core::ptr::from_mut(to).write(made_of(tag, word)) };
    }
}

/// The value of this tag and this word, and its holder.
///
/// # Safety
///
/// The terms of [`put_together`], and a `T` is laid out as this module says
/// ([`is_laid_out`]).
#[allow(unsafe_code)]
#[inline(always)]
pub(crate) unsafe fn made_of<T>(tag: u8, word: u64) -> T {
    debug_assert!(is_laid_out::<T>());
    let mut v = core::mem::MaybeUninit::<T>::uninit();
    let at = v.as_mut_ptr().cast::<u8>();
    // SAFETY: a value of sixteen bytes that is laid out as this module says, and the
    // caller vouches for what it is. A bool's byte is the word's lowest, as on every
    // machine that machine code is made for.
    unsafe {
        at.add(TAG).write(tag);
        at.add(PAYLOAD).cast::<u64>().write(word);
        v.assume_init()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A tag and a word, as cig's own `Value` is.
    #[repr(C, u8)]
    #[derive(Clone)]
    #[allow(dead_code)]
    enum Good {
        Null = 0,
        Bool(bool) = 1,
        Int(i64) = 2,
        Float(f64) = 3,
        Owned(u64) = 4,
    }

    #[test]
    fn the_test_type_has_the_runtimes_shape() {
        assert_eq!(core::mem::size_of::<Good>(), SIZE);
        assert_eq!(core::mem::align_of::<Good>(), 8);
    }

    #[test]
    fn a_value_is_taken_apart_and_put_together() {
        let all = [
            (Good::Null, (NULL, 0)),
            (Good::Bool(true), (BOOL, 1)),
            (Good::Bool(false), (BOOL, 0)),
            (Good::Int(-3), (INT, -3_i64 as u64)),
            (Good::Float(2.5), (FLOAT, 2.5_f64.to_bits())),
            (Good::Owned(1 << 40), (OWNS, 1 << 40)),
        ];
        for (v, (tag, word)) in all {
            assert_eq!(taken_apart(&v), (tag, word));
            let mut to = Good::Null;
            // SAFETY: these values hold nothing.
            #[allow(unsafe_code)]
            unsafe {
                put_together(&mut to, tag, word);
            }
            assert_eq!(taken_apart(&to), (tag, word));
        }
        // One that is laid out otherwise is no value of a register.
        assert_eq!(taken_apart(&7_u32), (NULL, 0));
    }

    #[test]
    fn a_type_that_agrees() {
        assert!(agrees(
            &Good::Null,
            &Good::Bool(true),
            (&Good::Int(123_456_789), 123_456_789),
            (&Good::Float(2.5_f64), 2.5_f64),
        ));
        for &f in &[0.0_f64, -0.0, f64::INFINITY, -f64::INFINITY, f64::NAN] {
            assert!(agrees(
                &Good::Null,
                &Good::Bool(true),
                (&Good::Int(i64::MIN), i64::MIN),
                (&Good::Float(f), f),
            ));
        }
    }

    #[test]
    fn a_type_that_is_too_small_is_refused() {
        #[repr(C, u8)]
        #[derive(Clone)]
        #[allow(dead_code)]
        enum Tiny {
            Null = 0,
            Bool(bool) = 1,
            // Smallest type the discriminants still fit in: 2 bytes.
            Other(u8) = 2,
            Else(u8) = 3,
        }
        // size_of::<Tiny>() is well under PAYLOAD + 8.
        assert!(core::mem::size_of::<Tiny>() < PAYLOAD + 8);
        assert!(!agrees(
            &Tiny::Null,
            &Tiny::Bool(true),
            (&Tiny::Other(0), 0),
            (&Tiny::Else(0), 0.0),
        ));
    }

    #[test]
    fn a_wrong_integer_or_float_is_seen() {
        // The int value's bits say another number than the one passed.
        assert!(!agrees(
            &Good::Null,
            &Good::Bool(true),
            (&Good::Int(1), 2),
            (&Good::Float(0.0), 0.0),
        ));
        assert!(!agrees(
            &Good::Null,
            &Good::Bool(true),
            (&Good::Int(0), 0),
            (&Good::Float(1.0), 2.0),
        ));
    }

    #[test]
    fn name_round_trips_each_tag() {
        let expected = [
            (NULL, "null"),
            (BOOL, "bool"),
            (INT, "int"),
            (FLOAT, "float"),
            (STR, "string"),
            (LIST, "list"),
            (MAP, "map"),
            (FUNC, "function"),
            (BUILTIN, "builtin"),
            (MODULE, "module"),
            (CHAIN, "chain"),
        ];
        assert_eq!(expected.len(), TAG_COUNT as usize);
        for (t, n) in expected {
            assert_eq!(name(t), Some(n));
        }
        assert_eq!(name(TAG_COUNT), None);
        assert_eq!(name(u8::MAX), None);
    }

    #[test]
    fn a_type_whose_tags_differ_is_refused() {
        // Two orders where the tags do not line up.
        #[repr(C, u8)]
        #[derive(Clone)]
        #[allow(dead_code)]
        enum Swapped {
            Null = 0,
            Bool(bool) = 1,
            // Int and Float swapped: `agrees` reads 2 for an Int and
            // finds a Float there.
            Float(f64) = 2,
            Int(i64) = 3,
        }
        assert_eq!(core::mem::size_of::<Swapped>(), SIZE);
        assert!(!agrees(
            &Swapped::Null,
            &Swapped::Bool(true),
            // The int's tag byte will be 3, not INT (2).
            (&Swapped::Int(1), 1),
            // The float's tag byte will be 2, not FLOAT (3).
            (&Swapped::Float(1.0), 1.0),
        ));
    }
}
