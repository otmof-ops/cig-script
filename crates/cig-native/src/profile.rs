// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! A profile: what earlier runs of one module found, as bytes.
//!
//! A run samples a script's functions and records what the sites of
//! the warm ones saw (`docs/decisions/0003-feedback-in-the-vm.md` and
//! `docs/decisions/0004-warm-functions-and-the-kept-profile.md`), and a
//! run on native code learns which of the compiler's guesses did not
//! hold (`docs/decisions/0008-exits-for-guesses.md`, section 7). A
//! **profile** is what is kept of that for one module: for each
//! function it keeps, the most samples a run took in it, what its
//! recorded sites saw, where its samples fell, and the marks its native
//! code left. `cig` writes a profile and exports one, and `cig-cherry`
//! reads one. Both depend on this crate, so the bytes are stated once,
//! here, beside the sets they carry ([`TagSet`]: decision 0005,
//! section 7).
//!
//! This module is the bytes and nothing else: the types, a writer
//! ([`Profile::to_bytes`]), a reader ([`Profile::from_bytes`]) and the
//! merge of two profiles ([`Profile::merge`]). It reads and writes no
//! file and sees no key: the file a profile is kept in, and the MAC
//! over it, are `cig`'s (decision 0004, sections 5 to 11).
//!
//! ```text
//! the header: 128 bytes
//! offset  length  field
//!      0       8  MAGIC      "cigprof\0"
//!      8       2  FORMAT     5
//!     10       2  flags      0: every bit is reserved
//!     12      32  module     the module's own hash
//!     44       4  quantum    the steps between two samples
//!     48       8  window     the steps a recording lasts; 0: the whole run
//!     56       4  warm       the samples that make a function warm
//!     60       4  functions  how many function records follow
//!     64      32  judged     the word of whoever last judged it; zeros:
//!                            never
//!     96      32  maker      the compiler its marks are of; zeros: none
//!
//! a function record: 10 bytes, then its records
//!      0       4  index      the function's index in the module
//!      4       1  bucket     0 to 31, or 0xFF
//!      5       1  state      bit 0 settled, bits 1 and 2 lost (0 to 3),
//!                            bits 3 to 5 tried (0 to 5)
//!      6       4  records    how many records follow
//!
//! a record: 5 bytes, then what its kind holds
//!      0       4  pc
//!      4       1  kind       a site: 1 operands, 2 field, 3 call, 4 method
//!                            beside one, or alone: 5 loop, 6 left, 7 closed
//!
//! operands   left u16, right u16    a set's bits each
//!            lists u8               how the lists on the left lay, a bit each
//! field      count u8 (0, 1 or 2), more u8 (0 or 1), then `count` shapes
//! call       count u8 (0 to 4), more u8 (0 or 1), then `count` callees u32
//! method     receiver u16           a set's bits
//!            lists u8               how the lists among them lay, a bit each
//! loop       bucket u8 (0 to 31)
//! left       count u8 (1 to 255)
//! closed     nothing
//!
//! a shape    keys u16, then each key: len u16 (1 to 4,096), UTF-8 bytes
//! ```
//!
//! Every integer is little-endian, and nothing is padded. A set is
//! [`TagSet`]'s own sixteen bits, the five reserved ones zero
//! ([`TagSet::to_le_bytes`]).
//!
//! **How a list lay is a byte of its own** ([`Lists`]), with a bit for each way that lists have their
//! items: as values, or as whole numbers, floats or bools as such. It's of the operand that an
//! instruction looks into, the one on the left: the list of an index, of a method, and of a `for`.
//! Only where that operand was a list can it have a bit on, and else it is refused. A list with no
//! memory yet says nothing, so a set with a list in it may stand beside a byte of zero.
//!
//! **The header says which module, and what the numbers were measured
//! with.** A function's index and a record's pc mean nothing for any
//! other module, so the module's hash is always there: a module with
//! no hash has no profile. A bucket counts samples, and a count of
//! samples means something only beside the steps between two samples,
//! the steps a recording lasts and the count that makes a function
//! warm: a reader with other values reads the sites and not the
//! buckets ([`Profile::measured_with`]).
//!
//! **The header says what was last judged.** `judged` is one word of
//! whoever decides what to compile, left when it last looked at the
//! profile, and zeros before any look. The word is the judge's own: it
//! is made from the hash of the bytes a compiler was handed of the
//! profile ([`Profile::for_compiler`]) and from whatever else the judge
//! holds a judging to, and only the judge can make it again to compare.
//! So "changed since it was judged" is a comparison of two words, and
//! cannot be true of one content and false of another that two writers
//! made at once: a count of changes, which this field was first, could
//! not say which content it counted. It says nothing of the module, so
//! it is not among what a compiler is handed.
//!
//! **A shape is its keys, in order.** A shape's number is one run's
//! own, so the profile keeps what the number stands for: the keys the
//! script wrote, first to last. They are names in the script's text,
//! not values it computed. A reader finds the shape its own run gives
//! those keys; a shape that run never makes is a site with no guess.
//!
//! **A method call keeps the receiver's set alone.** The method a run
//! found is a row of the standard library's tables, which another
//! build numbers otherwise, and the method's name is the site's own
//! constant in the module.
//!
//! **A function's state is three things.** Bit 0, *settled*: a recording
//! of the function added nothing to what the profile held, so a later
//! run records it no more. Bits 1 and 2, *lost*: how many builds of
//! the function lost, 0 to 3, each a build that was made from the
//! profile as it stood and still had a resume point closed under it
//! (decision 0008, section 7). Bits 3 to 5, *tried* ([`Tried`]): how a
//! trial of native code the compiler's rule had refused the function
//! stands (decision 0023). 0 is never; 1, 2 and 3 count the runs that
//! began a trial and ended before it had an answer; 4 is no, its native
//! code was no faster; 5 is yes, it was. 6 and 7 are no stage and are
//! refused. Each goes with either bucket. The other two bits are
//! reserved.
//!
//! **A pc holds one site at the most, and one of each other kind.** A
//! pc is one instruction, so it has one of the four kinds of site or
//! none. Three more kinds of record can stand at a pc, beside its site
//! or with none:
//!
//! - a **loop** ([`Loop`]): the samples that fell at this `steps`
//!   instruction, as a bucket, which says where in a function its
//!   samples were taken. At any other instruction it is how often the
//!   bytecode ran that one, as a bucket too: a call that went into
//!   machine code, or the first instruction of a function that counts
//!   no step and that builtins call;
//! - a **left** ([`Left`]): how often native code left on a guess at
//!   this pc in one run, counted in windows of [`LEFT_WINDOW`] leaves.
//!   Fewer than one window is no record;
//! - a **closed**: the runtime closed the resume point at this pc in a
//!   run. It holds nothing but its pc.
//!
//! **The marks are a compiler's.** `lost`, `tried`, a left and a closed
//! say what the native code of one compiler did, and another compiler
//! may compile what that one could not. So the header names the compiler
//! they are of (`maker`, as decision 0007's point 12 names a
//! compiler), and whoever trusts another drops them
//! ([`Profile::drop_marks`]). Sets, shapes, callees, both kinds of
//! bucket and `settled` are of the bytecode, and stay. A profile with
//! no mark names no maker: its `maker` is zeros, and a maker over no
//! mark is refused, as a second way to say that. Marks under zeros are
//! taken: they are marks handed on without their compiler's name,
//! which is what a compiler is handed ([`Profile::for_compiler`]).
//!
//! **A pc that saw nothing has no record,** and neither has a function
//! no recording reached and no run found warm. So a record that holds
//! nothing is refused, whatever its kind: operands with both sets
//! empty, a field with no shape and no mark, a call with no callee and
//! no mark, a method call with an empty receiver, a count of leaves of
//! zero. Each would be a second way to write what no record already
//! says.
//!
//! **A profile has exactly one encoding.** The records lie in
//! ascending order (functions by index, a function's records by pc and
//! then by kind, a site's shapes key by key, its callees by index), no two
//! of one index, of one pc and kind, or of one shape, no callee of a site
//! twice, and no two sites of one pc; every
//! byte that says one of two things is 0 or 1; every reserved bit is
//! zero; and nothing follows the last record. The writer sorts, and
//! the reader refuses whatever is not exactly so. So `from_bytes` of
//! what `to_bytes` wrote gives the profile back, `to_bytes` of what
//! `from_bytes` read gives the same bytes, and two profiles that hold
//! the same things are the same bytes, whatever order they were built
//! in: a MAC or a digest over a profile is over its meaning.
//!
//! **The reader takes nothing in the bytes on trust:** it never panics, never
//! reads out of bounds, and holds every count to the bytes left before
//! it allocates for it. Every refusal says what was refused and at
//! which byte ([`Refused`]).
//!
//! **The writer refuses what the reader would.** These types can hold
//! what format 5 has no bytes for (a third shape, a fifth callee, an empty
//! key, two sites of one pc, a fourth lost build, a fourth try with no
//! answer, a maker over no mark), so
//! [`Profile::to_bytes`] gives back a `Result`, and says of a profile
//! it does not write what the reader would say of its bytes. No
//! profile is written as something else, or as nothing.
//!
//! **A merge is the same either way round.** Two runs that each merge
//! what they found into the kept profile have to agree whichever
//! merges first (decision 0004, section 8), so [`Profile::merge`] is
//! commutative, associative and idempotent on the bytes. Every count
//! joins by its maximum (a bucket, a loop's bucket, a count of leaves,
//! `lost`), `tried` by its later stage (the order [`Tried`] has), every
//! set by union (the closed points among them),
//! `settled` stays set, and `judged` stays where both say the same and
//! is zeros where they differ: two profiles judged otherwise are, as
//! one, a profile nobody has judged. (`settled` is a claim about the
//! record it was made of. A merge carries the claim; whoever keeps the
//! merged record decides whether it still holds, as `cig`'s kept file
//! does.) A run's own record keeps the
//! first four callees it saw and the first two shapes; a merge has no
//! "first" that both orders agree on, so where two profiles differ it
//! chooses by order and not by side:
//!
//! - of the callees the two hold between them, when those are more than
//!   [`MAX_CALLEES`], the ones of the lowest index stay;
//! - of the shapes the two hold between them, when those are more than
//!   [`MAX_SHAPES`], the two smallest in ascending order stay;
//! - of two kinds of site at one pc (which no two profiles of one
//!   module hold), the lower kind number stays.
//!
//! The first two set the mark, where a run would have set it.
//!
//! **Formats 1 to 4 are refused by their numbers.** Format 1 had a
//! header of 64 bytes, a state that was 0 or 1 and the four kinds of site.
//! In format 2 a call kept one callee. In format 3 a function's state had
//! no `tried`, and its bits 3 to 5 were reserved. In format 4 nothing said
//! how a list lay, since all lay alike. Their bytes are
//! not read as this one's with the new fields left empty: a reader
//! refuses them at the format's two bytes, as it refuses any number
//! but its own, and the flags are not a way around that. So nobody can
//! take what a record of format 4 doesn't say for "as values". What the
//! format gains next, it gains under a new [`FORMAT`].

#![forbid(unsafe_code)]

use crate::tagset::{Lists, TagSet};
use crate::value;
use core::fmt;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

/// A profile's first eight bytes.
pub const MAGIC: [u8; 8] = *b"cigprof\0";

/// The format of the profile this module writes and reads.
pub const FORMAT: u16 = 5;

/// The header's length.
pub const HEADER_LEN: usize = 128;

/// The longest key a shape holds, in bytes.
pub const MAX_KEY: usize = 4096;

/// The most shapes a field site holds. One more is the site's mark, as
/// it is in a run's own record (decision 0003, section 5).
pub const MAX_SHAPES: usize = 2;

/// The most callees a call site holds. One more is the site's mark, and so is
/// a callee that is no function of the program.
pub const MAX_CALLEES: usize = 4;

/// The `maker` of a profile that names no compiler: one with no mark,
/// and one handed to a compiler ([`Profile::for_compiler`]).
pub const NO_MAKER: [u8; 32] = [0; 32];

/// The `judged` of a profile nobody has judged, and of one handed to a
/// compiler.
pub const NOT_JUDGED: [u8; 32] = [0; 32];

/// The most builds of one function a profile counts as lost.
pub const LOST_MOST: u8 = 3;

/// The most runs a profile counts that began a trial of one function and
/// ended before it had an answer: at this many the function has its
/// answer, which is no ([`Tried::answer`]).
pub const TRIES_MOST: u8 = 3;

/// The leaves one count of a [`Left`] stands for: fewer at a pc in a
/// run are no record.
pub const LEFT_WINDOW: u64 = 64;

/// The most records a reader makes room for before it has read them.
/// A count is held to the bytes left, and past this the room grows
/// with the records read, so bytes that claim many records and hold
/// few are given room for few.
const ROOM: usize = 1024;

/// The least bytes a function record takes: one with no record of its
/// own.
const FUNCTION_LEAST: usize = 10;
/// The least bytes a record takes: a closed point, which is its pc and
/// its kind.
const RECORD_LEAST: usize = 5;
/// The least bytes a key takes before it is refused for what it is:
/// its length. (A key the reader takes is one byte more at the least.)
const KEY_LEAST: usize = 2;

/// The `bucket` byte of a function no run sampled warm.
const REACHED: u8 = 0xFF;
/// The bit of a function's state that says it is settled.
const STATE_SETTLED: u8 = 1;
/// Where `lost` lies in a function's state: bits 1 and 2.
const STATE_LOST_SHIFT: u8 = 1;
/// Where `tried` lies in a function's state: bits 3 to 5.
const STATE_TRIED_SHIFT: u8 = 3;
/// The bits `tried` takes there.
const STATE_TRIED_BITS: u8 = 0b111;
/// Every bit of a function's state that says something.
const STATE_KNOWN: u8 =
    STATE_SETTLED | (LOST_MOST << STATE_LOST_SHIFT) | (STATE_TRIED_BITS << STATE_TRIED_SHIFT);

const KIND_OPERANDS: u8 = 1;
const KIND_FIELD: u8 = 2;
const KIND_CALL: u8 = 3;
const KIND_METHOD: u8 = 4;
const KIND_LOOP: u8 = 5;
const KIND_LEFT: u8 = 6;
const KIND_CLOSED: u8 = 7;
/// The highest kind that is a site's: at most one of them a pc.
const KIND_LAST_SITE: u8 = KIND_METHOD;

// What a refusal says ([`Refused::why`]).
const NOT_A_PROFILE: &str = "it does not start as a profile does";
const OTHER_FORMAT: &str = "its format is not the one this reads";
const FLAG_SET: &str = "a reserved flag is set";
const ENDS_IN_HEADER: &str = "it ends inside its header";
const ENDS_IN_FUNCTION: &str = "it ends inside a function record";
const ENDS_IN_RECORD: &str = "it ends inside a record";
const ENDS_IN_KEY: &str = "it ends inside a key";
const TOO_MANY_FUNCTIONS: &str = "its count of functions runs past its end";
const TOO_MANY_RECORDS: &str = "a function's count of records runs past the end";
const TOO_MANY_KEYS: &str = "a shape's count of keys runs past the end";
const FUNCTION_ORDER: &str = "a function's index is not above the one before it";
const RECORD_ORDER: &str = "a record is not above the one before it, by pc and then by kind";
const TWO_SITES: &str = "a pc holds two sites";
const BAD_BUCKET: &str = "a bucket is neither 0 to 31 nor 0xFF";
const BAD_STATE: &str = "a reserved bit of a state is on";
const BAD_TRIED: &str = "a state's trial is at no stage";
const BAD_KIND: &str = "a record's kind is none of 1 to 7";
const RESERVED_BIT: &str = "a reserved bit of a set is on";
const RESERVED_WAY: &str = "a bit is on that names no way a list lies";
const NO_LIST: &str = "a site says how a list lay and saw none";
const BAD_MARK: &str = "a mark is neither 0 nor 1";
const THIRD_SHAPE: &str = "a field site holds more than two shapes";
const SAW_NOTHING: &str = "a site holds nothing it saw";
const SHAPE_TWICE: &str = "a site lists a shape twice";
const SHAPE_ORDER: &str = "a site's shapes are not in ascending order";
const KEY_EMPTY: &str = "a key is empty";
const KEY_LONG: &str = "a key is longer than 4,096 bytes";
const KEY_NOT_UTF8: &str = "a key is not UTF-8";
const KEY_TWICE: &str = "a shape holds a key twice";
const BAD_LOOP: &str = "a loop's bucket is not 0 to 31";
const LEFT_NOTHING: &str = "a count of leaves is zero";
const TRAILING: &str = "bytes follow its last record";
const MAKER_OF_NOTHING: &str = "it names a maker and holds no mark";
const FIFTH_CALLEE: &str = "a call site holds more than four callees";
const CALLEE_TWICE: &str = "a site lists a callee twice";
const CALLEE_ORDER: &str = "a site's callees are not in ascending order";
// The one only a writer meets: a reader's bytes cannot say it.
const COUNT_TOO_LARGE: &str = "more records than a count holds";

/// A module's profile, whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    /// The module's own hash: the BLAKE3 in the bytecode module's
    /// header. Every index and pc below is that module's.
    pub module: [u8; 32],
    /// The steps between two samples, in the runs the buckets were
    /// counted in.
    pub quantum: u32,
    /// The steps a recording lasted in those runs (decision 0003's
    /// W). 0 says a recording lasted the whole run, however many steps
    /// that was: what a run that records from its first instruction to
    /// its last writes here.
    pub window: u64,
    /// The samples that made a function warm in those runs.
    pub warm: u32,
    /// The word of whoever decides what to compile, left when it last
    /// looked at the profile. It is the judge's word and no reader's:
    /// 32 bytes the judge makes from what it looked at (in `cig`, the
    /// hash of what a compiler was handed of the profile, that
    /// compiler's path and its file's mark) and makes again to learn
    /// whether the profile is still as it was judged. A reader of a
    /// profile carries it and reads nothing in it. [`NOT_JUDGED`] before
    /// any look, and in a profile no kept file gave (a run's own, an
    /// export, what a compiler is handed). This module computes no hash
    /// and holds the field to nothing.
    pub judged: [u8; 32],
    /// The compiler the marks are of (`lost`, [`Function::left`],
    /// [`Function::closed`]): its maker, as an entry of the native
    /// cache names it (decision 0007, point 12). [`NO_MAKER`] where no
    /// function holds a mark, and where the marks are handed on
    /// without a name ([`Profile::for_compiler`]).
    pub maker: [u8; 32],
    /// The functions the profile keeps. [`Profile::to_bytes`] writes
    /// them by ascending index, whatever their order here; no two may
    /// have one index.
    pub functions: Vec<Function>,
}

/// What a profile keeps of one function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Function {
    /// The function's index in the module.
    pub index: u32,
    /// The most samples one run took in it.
    pub bucket: Bucket,
    /// A recording of this function added nothing to what the profile
    /// held of it, so a later run records it no more. It goes with
    /// either bucket.
    pub settled: bool,
    /// How many builds of this function lost: each was made from the
    /// profile as it stood, and a resume point of the function was
    /// still closed under it. At most [`LOST_MOST`]. A mark.
    pub lost: u8,
    /// How a trial of native code the compiler's rule had refused this
    /// function stands. A mark.
    pub tried: Tried,
    /// What its recorded sites saw. [`Profile::to_bytes`] writes them
    /// by ascending pc, whatever their order here; no two may have one
    /// pc.
    pub sites: Vec<Site>,
    /// Where its samples fell: a record for each `steps` instruction
    /// one fell at, and for each other instruction that was counted
    /// ([`Loop`]). Written by ascending pc; no two may have one pc.
    pub loops: Vec<Loop>,
    /// The pcs at which its native code left on a guess, a window of
    /// leaves or more in one run. Written by ascending pc; no two may
    /// have one pc. Marks.
    pub left: Vec<Left>,
    /// The pcs of the resume points the runtime closed in a run.
    /// Written ascending; none may be there twice. Marks.
    pub closed: Vec<u32>,
}

/// How a trial of one function stands: of native code that the
/// compiler's rule had refused it, built all the same and timed against
/// the function's bytecode inside a run (cig-script's decision 0023).
///
/// It is a mark, so it is one compiler's ([`Profile::maker`]): another
/// compiler, and another cig, start from [`Tried::Never`].
///
/// The order is the one a merge takes the later stage in: never, then
/// each count of runs with no answer, then no, then yes. Two runs that
/// tried one build at once and came to two answers leave yes: the
/// function is then compiled, and the checks every compiled function is
/// under hold it (decisions 0012 and 0017).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub enum Tried {
    /// No trial began.
    #[default]
    Never,
    /// So many runs began a trial and ended before it had an answer: 1
    /// to [`TRIES_MOST`], and at [`TRIES_MOST`] that is the answer.
    Unanswered(u8),
    /// Its native code was no faster than its bytecode.
    No,
    /// Its native code was faster.
    Yes,
}

impl Tried {
    /// What the trials came to, where they came to something: `true`
    /// for [`Tried::Yes`], `false` for [`Tried::No`] and for
    /// [`TRIES_MOST`] runs with no answer. `None` while a run may still
    /// try.
    pub const fn answer(self) -> Option<bool> {
        match self {
            Tried::Yes => Some(true),
            Tried::No => Some(false),
            Tried::Unanswered(runs) if runs >= TRIES_MOST => Some(false),
            Tried::Never | Tried::Unanswered(_) => None,
        }
    }

    /// The stage after one more run that began a trial and ended before
    /// it had an answer. An answer stays what it is.
    pub const fn unanswered_once_more(self) -> Tried {
        match self {
            Tried::Never => Tried::Unanswered(1),
            Tried::Unanswered(runs) if runs < TRIES_MOST => Tried::Unanswered(runs + 1),
            other => other,
        }
    }

    /// The three bits of a function's state it is kept in; `None` for a
    /// count of runs the format has no bits for (none, or more than
    /// [`TRIES_MOST`]).
    const fn bits(self) -> Option<u8> {
        match self {
            Tried::Never => Some(0),
            Tried::Unanswered(runs) if runs >= 1 && runs <= TRIES_MOST => Some(runs),
            Tried::Unanswered(_) => None,
            Tried::No => Some(TRIES_MOST + 1),
            Tried::Yes => Some(TRIES_MOST + 2),
        }
    }

    /// The stage three bits of a state stand for; `None` for the two
    /// values that are none.
    const fn of_bits(bits: u8) -> Option<Tried> {
        match bits {
            0 => Some(Tried::Never),
            runs if runs <= TRIES_MOST => Some(Tried::Unanswered(runs)),
            no if no == TRIES_MOST + 1 => Some(Tried::No),
            yes if yes == TRIES_MOST + 2 => Some(Tried::Yes),
            _ => None,
        }
    }
}

/// The most samples one run took in a function, to a power of two.
///
/// The order is the one a merge takes its maximum in: [`Bucket::Reached`]
/// is below every [`Bucket::Samples`], and a `Samples` of a higher
/// exponent is above one of a lower.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Bucket {
    /// A recording passed through the function and no run sampled it
    /// warm (decision 0003, section 4). The byte `0xFF`.
    Reached,
    /// At least `2^k` samples and fewer than `2^(k+1)`, for the `k`
    /// held: 0 is one sample, 1 is two or three. At most
    /// [`Bucket::MOST`].
    Samples(u8),
}

impl Bucket {
    /// The highest exponent a bucket holds: a count of samples is 32
    /// bits.
    pub const MOST: u8 = 31;

    /// The bucket a count of samples falls in; `None` for no sample,
    /// which is no bucket.
    pub const fn of(samples: u32) -> Option<Bucket> {
        if samples == 0 {
            None
        } else {
            Some(Bucket::Samples(samples.ilog2() as u8))
        }
    }

    /// The least count of samples the bucket stands for; `None` for
    /// [`Bucket::Reached`], and for an exponent above [`Bucket::MOST`].
    pub const fn least(self) -> Option<u32> {
        match self {
            Bucket::Samples(k) if k <= Bucket::MOST => Some(1 << k),
            _ => None,
        }
    }
}

/// What a profile keeps of one pc of a function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Site {
    /// The instruction's pc in the function.
    pub pc: u32,
    /// What it saw.
    pub seen: Seen,
}

/// How hot one place of a function is: the samples that fell at a `steps`
/// instruction, or how often a run's bytecode ran another one, whose count
/// the steps don't have.
///
/// - **A call that went into machine code.** A loop that only calls what is
///   hot counts two steps a turn and has hardly a sample. While it is bytecode
///   each turn goes into machine code and comes out again.
/// - **The first instruction of a function that counts no step**
///   (`pack(p) => p.name`), called by a builtin as often as this says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Loop {
    /// The instruction's pc in the function.
    pub pc: u32,
    /// The most samples one run took there, or the most times one run's
    /// bytecode ran the instruction where it is no `steps`: as the
    /// exponent a [`Bucket::Samples`] holds, so at least `2^bucket` and
    /// fewer than twice that. At most [`Bucket::MOST`]. A pc no sample
    /// fell at, and an instruction that was run too seldom to matter, has
    /// no record.
    pub bucket: u8,
}

/// How often native code left on a guess at one pc of a function.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Left {
    /// The pc the leave carried: a landing's pc, or the pc after a
    /// guarded instruction (decision 0008, section 7).
    pub pc: u32,
    /// The most leaves one run took there, in windows of
    /// [`LEFT_WINDOW`]: 1 is 64 to 127 leaves, and 255 is 16,320 or
    /// more. Never 0, which is no record ([`Left::count_of`]).
    pub count: u8,
}

impl Left {
    /// The count a number of leaves at one pc in one run is kept as;
    /// `None` for fewer than [`LEFT_WINDOW`], which is no record.
    pub const fn count_of(leaves: u64) -> Option<u8> {
        let windows = leaves / LEFT_WINDOW;
        if windows == 0 {
            None
        } else if windows > u8::MAX as u64 {
            Some(u8::MAX)
        } else {
            Some(windows as u8)
        }
    }
}

/// What one pc saw, by the kind of instruction there. It is a run's own
/// record of a site (decision 0003, section 5) with two things changed
/// for another run to read: a shape is its keys, and a method call
/// keeps no slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Seen {
    /// An arithmetic, comparison or index instruction: one set an
    /// operand, so a site that saw `int + float` is told from one that
    /// saw `int + int` and `float + float`. A negation's right set is
    /// empty; both are never empty, which would be a site that saw
    /// nothing.
    Operands {
        /// Every tag the left operand had.
        left: TagSet,
        /// Every tag the right operand had.
        right: TagSet,
        /// How the lists lay that the left one was, where the instruction looks into it: an index,
        /// and the list of a `for`, which has no right operand. Nothing for any other.
        lists: Lists,
    },
    /// A field read or write.
    Field {
        /// The shapes the receiver had, at most [`MAX_SHAPES`], each as
        /// its keys, first to last. A key is at least one byte and at
        /// most [`MAX_KEY`], and no shape holds one twice. The shape of
        /// a map with no key is the empty list.
        /// [`Profile::to_bytes`] writes the shapes in ascending order,
        /// whatever their order here; no two may be the same.
        shapes: Vec<Vec<String>>,
        /// The site saw more than it keeps: a third shape, or a
        /// receiver with no shape.
        more: bool,
    },
    /// A call.
    Call {
        /// The functions of the program that were called, each by its
        /// index in the module, at most [`MAX_CALLEES`]. None when the
        /// site saw none, and then the mark is set.
        /// [`Profile::to_bytes`] writes them in ascending order, whatever
        /// their order here; no two may be the same.
        callees: Vec<u32>,
        /// The site saw more than it keeps: a fifth callee, or one
        /// that is no function of the program.
        more: bool,
    },
    /// A method call.
    Method {
        /// Every tag the receiver had: one at the least.
        receiver: TagSet,
        /// How the lists among them lay.
        lists: Lists,
    },
}

/// Why bytes are not a profile ([`Profile::from_bytes`]), or a
/// [`Profile`] has no bytes ([`Profile::to_bytes`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refused {
    /// The offset of the byte the refused field starts at. For bytes
    /// that end too soon, where the field that is cut short starts;
    /// for bytes that go on too long, the first byte past the last
    /// record; for a key that is not UTF-8, its first byte that is
    /// not; for a maker over no mark, where the maker starts. From the
    /// writer, the same offset in the bytes it was writing.
    pub at: usize,
    /// What was refused.
    pub why: &'static str,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}, at byte {}", self.why, self.at)
    }
}

impl std::error::Error for Refused {}

/// Why two profiles do not merge: the first thing of the other's that
/// is not this one's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mismatch {
    /// It is another module's.
    Module,
    /// Its samples were taken another count of steps apart.
    Quantum,
    /// Its recordings lasted another count of steps.
    Window,
    /// Another count of samples made its functions warm.
    Warm,
    /// Both hold marks, and its marks are another compiler's.
    Maker,
}

impl fmt::Display for Mismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Mismatch::Module => "the other profile is another module's",
            Mismatch::Quantum => {
                "the other profile's samples were taken another count of steps apart"
            }
            Mismatch::Window => "the other profile's recordings lasted another count of steps",
            Mismatch::Warm => {
                "the other profile's functions turned warm at another count of samples"
            }
            Mismatch::Maker => "the other profile's marks are another compiler's",
        })
    }
}

impl std::error::Error for Mismatch {}

/// What is left of a profile's bytes, and where it starts in them.
struct Reader<'a> {
    rest: &'a [u8],
    at: usize,
}

/// One record of a function, as the reader takes it and the writer
/// lays it down.
enum Record {
    Site(Seen),
    Loop(u8),
    Left(u8),
    Closed,
}

impl<'a> Reader<'a> {
    /// The next `N` bytes; `ends` when fewer are left.
    fn array<const N: usize>(&mut self, ends: &'static str) -> Result<[u8; N], Refused> {
        let Some((head, rest)) = self.rest.split_first_chunk::<N>() else {
            return Err(Refused {
                at: self.at,
                why: ends,
            });
        };
        self.rest = rest;
        self.at += N;
        Ok(*head)
    }

    /// The next `len` bytes; `ends` when fewer are left.
    fn bytes(&mut self, len: usize, ends: &'static str) -> Result<&'a [u8], Refused> {
        let Some((head, rest)) = self.rest.split_at_checked(len) else {
            return Err(Refused {
                at: self.at,
                why: ends,
            });
        };
        self.rest = rest;
        self.at += len;
        Ok(head)
    }

    fn u8(&mut self, ends: &'static str) -> Result<u8, Refused> {
        self.array::<1>(ends).map(|[byte]| byte)
    }

    fn u16(&mut self, ends: &'static str) -> Result<u16, Refused> {
        self.array(ends).map(u16::from_le_bytes)
    }

    fn u32(&mut self, ends: &'static str) -> Result<u32, Refused> {
        self.array(ends).map(u32::from_le_bytes)
    }

    /// A set: refused with a reserved bit on, so every reader of a
    /// profile holds a set to the lattice's own bits.
    fn set(&mut self, ends: &'static str) -> Result<TagSet, Refused> {
        let at = self.at;
        let bits = self.array(ends)?;
        TagSet::from_le_bytes(bits).ok_or(Refused {
            at,
            why: RESERVED_BIT,
        })
    }

    /// How the lists lay among what a site has seen as `of`: refused with a bit on that names no
    /// way, and with any on where there was no list.
    fn lists(&mut self, of: TagSet, ends: &'static str) -> Result<Lists, Refused> {
        let at = self.at;
        let lists = Lists::from_bits(self.u8(ends)?).ok_or(Refused {
            at,
            why: RESERVED_WAY,
        })?;
        match lay_a_list(of, lists) {
            true => Ok(lists),
            false => Err(Refused { at, why: NO_LIST }),
        }
    }

    /// A byte that says one of two things: refused when it is neither,
    /// so that one meaning has one byte.
    fn mark(&mut self, ends: &'static str) -> Result<bool, Refused> {
        let at = self.at;
        match self.u8(ends)? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(Refused { at, why: BAD_MARK }),
        }
    }

    /// A 32-bit count, read at `at`, of records that take `least` bytes
    /// each at the least: refused when the bytes left could not hold
    /// that many, so nothing is allocated that the input's own length
    /// does not bound.
    fn held(
        &self,
        count: u32,
        least: usize,
        at: usize,
        too_many: &'static str,
    ) -> Result<usize, Refused> {
        // In 64 bits the product cannot overflow.
        if u64::from(count) * least as u64 > self.rest.len() as u64 {
            return Err(Refused { at, why: too_many });
        }
        Ok(count as usize)
    }

    /// One key of a shape.
    fn key(&mut self) -> Result<&'a str, Refused> {
        let at = self.at;
        let len = usize::from(self.u16(ENDS_IN_RECORD)?);
        if len == 0 {
            return Err(Refused { at, why: KEY_EMPTY });
        }
        if len > MAX_KEY {
            return Err(Refused { at, why: KEY_LONG });
        }
        let from = self.at;
        let bytes = self.bytes(len, ENDS_IN_KEY)?;
        core::str::from_utf8(bytes).map_err(|e| Refused {
            at: from + e.valid_up_to(),
            why: KEY_NOT_UTF8,
        })
    }

    /// One shape: its keys, first to last.
    fn shape(&mut self) -> Result<Vec<String>, Refused> {
        let at = self.at;
        let count = usize::from(self.u16(ENDS_IN_RECORD)?);
        if count * KEY_LEAST > self.rest.len() {
            return Err(Refused {
                at,
                why: TOO_MANY_KEYS,
            });
        }
        let mut keys = Vec::with_capacity(count.min(ROOM));
        let mut held = BTreeSet::new();
        for _ in 0..count {
            let at = self.at;
            let key = self.key()?;
            if !held.insert(key) {
                return Err(Refused { at, why: KEY_TWICE });
            }
            keys.push(key.to_owned());
        }
        Ok(keys)
    }

    /// What a site of `kind` saw: `kind` is one of the four.
    fn seen(&mut self, kind: u8) -> Result<Seen, Refused> {
        match kind {
            KIND_OPERANDS => {
                let left = self.set(ENDS_IN_RECORD)?;
                Ok(Seen::Operands {
                    left,
                    right: self.set(ENDS_IN_RECORD)?,
                    lists: self.lists(left, ENDS_IN_RECORD)?,
                })
            }
            KIND_FIELD => {
                let at = self.at;
                let count = usize::from(self.u8(ENDS_IN_RECORD)?);
                if count > MAX_SHAPES {
                    return Err(Refused {
                        at,
                        why: THIRD_SHAPE,
                    });
                }
                let more = self.mark(ENDS_IN_RECORD)?;
                let mut shapes: Vec<Vec<String>> = Vec::with_capacity(count);
                for _ in 0..count {
                    let at = self.at;
                    let shape = self.shape()?;
                    match shapes.last().map(|before| before.cmp(&shape)) {
                        None | Some(core::cmp::Ordering::Less) => {}
                        Some(core::cmp::Ordering::Equal) => {
                            return Err(Refused {
                                at,
                                why: SHAPE_TWICE,
                            });
                        }
                        Some(core::cmp::Ordering::Greater) => {
                            return Err(Refused {
                                at,
                                why: SHAPE_ORDER,
                            });
                        }
                    }
                    shapes.push(shape);
                }
                Ok(Seen::Field { shapes, more })
            }
            KIND_CALL => {
                let at = self.at;
                let count = usize::from(self.u8(ENDS_IN_RECORD)?);
                if count > MAX_CALLEES {
                    return Err(Refused {
                        at,
                        why: FIFTH_CALLEE,
                    });
                }
                let more = self.mark(ENDS_IN_RECORD)?;
                let mut callees: Vec<u32> = Vec::with_capacity(count);
                for _ in 0..count {
                    let at = self.at;
                    let callee = self.u32(ENDS_IN_RECORD)?;
                    if let Some(before) = callees.last().filter(|before| **before >= callee) {
                        let why = match *before == callee {
                            true => CALLEE_TWICE,
                            false => CALLEE_ORDER,
                        };
                        return Err(Refused { at, why });
                    }
                    callees.push(callee);
                }
                Ok(Seen::Call { callees, more })
            }
            _ => {
                let receiver = self.set(ENDS_IN_RECORD)?;
                Ok(Seen::Method {
                    receiver,
                    lists: self.lists(receiver, ENDS_IN_RECORD)?,
                })
            }
        }
    }

    /// One record of a function, with its pc; `after` is the pc and
    /// the kind of the one before it.
    fn record(&mut self, after: Option<(u32, u8)>) -> Result<(u32, u8, Record), Refused> {
        let at = self.at;
        let pc = self.u32(ENDS_IN_RECORD)?;
        if after.is_some_and(|(before, _)| pc < before) {
            return Err(Refused {
                at,
                why: RECORD_ORDER,
            });
        }
        let at_kind = self.at;
        let kind = self.u8(ENDS_IN_RECORD)?;
        if !(KIND_OPERANDS..=KIND_CLOSED).contains(&kind) {
            return Err(Refused {
                at: at_kind,
                why: BAD_KIND,
            });
        }
        if let Some((_, before)) = after.filter(|(before, _)| *before == pc) {
            if kind <= before {
                return Err(Refused {
                    at,
                    why: RECORD_ORDER,
                });
            }
            if kind <= KIND_LAST_SITE {
                // The one before it is of a lower kind, so a site too.
                return Err(Refused {
                    at: at_kind,
                    why: TWO_SITES,
                });
            }
        }
        let at = self.at;
        let record = match kind {
            KIND_LOOP => match self.u8(ENDS_IN_RECORD)? {
                bucket if bucket <= Bucket::MOST => Record::Loop(bucket),
                _ => return Err(Refused { at, why: BAD_LOOP }),
            },
            KIND_LEFT => match self.u8(ENDS_IN_RECORD)? {
                // A pc that left less than a window has no record:
                // this would be one more way to write that.
                0 => {
                    return Err(Refused {
                        at,
                        why: LEFT_NOTHING,
                    })
                }
                count => Record::Left(count),
            },
            KIND_CLOSED => Record::Closed,
            _ => {
                let seen = self.seen(kind)?;
                if seen.nothing() {
                    // A pc that saw nothing has no record: this would
                    // be one more way to write that.
                    return Err(Refused {
                        at,
                        why: SAW_NOTHING,
                    });
                }
                Record::Site(seen)
            }
        };
        Ok((pc, kind, record))
    }

    /// One function record and its records; `after` is the index of
    /// the one before it.
    fn function(&mut self, after: Option<u32>) -> Result<Function, Refused> {
        let at = self.at;
        let index = self.u32(ENDS_IN_FUNCTION)?;
        if after.is_some_and(|before| index <= before) {
            return Err(Refused {
                at,
                why: FUNCTION_ORDER,
            });
        }
        let at = self.at;
        let bucket = match self.u8(ENDS_IN_FUNCTION)? {
            REACHED => Bucket::Reached,
            k if k <= Bucket::MOST => Bucket::Samples(k),
            _ => {
                return Err(Refused {
                    at,
                    why: BAD_BUCKET,
                })
            }
        };
        let at = self.at;
        let state = self.u8(ENDS_IN_FUNCTION)?;
        if state & !STATE_KNOWN != 0 {
            return Err(Refused { at, why: BAD_STATE });
        }
        let Some(tried) = Tried::of_bits((state >> STATE_TRIED_SHIFT) & STATE_TRIED_BITS) else {
            return Err(Refused { at, why: BAD_TRIED });
        };
        let at = self.at;
        let count = self.u32(ENDS_IN_FUNCTION)?;
        let count = self.held(count, RECORD_LEAST, at, TOO_MANY_RECORDS)?;
        let mut function = Function {
            settled: state & STATE_SETTLED != 0,
            lost: (state >> STATE_LOST_SHIFT) & LOST_MOST,
            tried,
            ..Function::new(index, bucket)
        };
        let mut after = None;
        for _ in 0..count {
            let (pc, kind, record) = self.record(after)?;
            after = Some((pc, kind));
            match record {
                Record::Site(seen) => function.sites.push(Site { pc, seen }),
                Record::Loop(bucket) => function.loops.push(Loop { pc, bucket }),
                Record::Left(count) => function.left.push(Left { pc, count }),
                Record::Closed => function.closed.push(pc),
            }
        }
        Ok(function)
    }
}

impl Seen {
    /// The site's `kind` byte.
    const fn kind(&self) -> u8 {
        match self {
            Seen::Operands { .. } => KIND_OPERANDS,
            Seen::Field { .. } => KIND_FIELD,
            Seen::Call { .. } => KIND_CALL,
            Seen::Method { .. } => KIND_METHOD,
        }
    }

    /// The site holds nothing it saw: no tag, no shape, no callee and
    /// no mark. Such a site is no record, for the reader and for the
    /// writer.
    fn nothing(&self) -> bool {
        match self {
            Seen::Operands { left, right, .. } => left.is_empty() && right.is_empty(),
            Seen::Field { shapes, more } => shapes.is_empty() && !*more,
            Seen::Call { callees, more } => callees.is_empty() && !*more,
            Seen::Method { receiver, .. } => receiver.is_empty(),
        }
    }

    /// The bytes the site's record takes after its pc and its kind.
    fn encoded_len(&self) -> usize {
        match self {
            Seen::Operands { .. } => 5,
            Seen::Field { shapes, .. } => {
                let keys = |shape: &Vec<String>| -> usize {
                    shape.iter().map(|key| KEY_LEAST + key.len()).sum()
                };
                2 + shapes.iter().map(|shape| 2 + keys(shape)).sum::<usize>()
            }
            Seen::Call { callees, .. } => 2 + 4 * callees.len(),
            Seen::Method { .. } => 3,
        }
    }

    /// This site and `other`, of the same pc, as one. See
    /// [`Profile::merge`].
    fn join(&mut self, other: &Seen) {
        if self.kind() != other.kind() {
            if other.kind() < self.kind() {
                *self = other.clone();
            }
            return;
        }
        match (self, other) {
            (
                Seen::Operands { left, right, lists },
                Seen::Operands {
                    left: l,
                    right: r,
                    lists: theirs,
                },
            ) => {
                *left = left.join(*l);
                *right = right.join(*r);
                *lists = lists.join(*theirs);
            }
            (
                Seen::Field { shapes, more },
                Seen::Field {
                    shapes: theirs,
                    more: m,
                },
            ) => {
                for shape in theirs {
                    if !shapes.contains(shape) {
                        shapes.push(shape.clone());
                    }
                }
                shapes.sort();
                shapes.dedup();
                if shapes.len() > MAX_SHAPES {
                    shapes.truncate(MAX_SHAPES);
                    *more = true;
                }
                *more |= *m;
            }
            (
                Seen::Call { callees, more },
                Seen::Call {
                    callees: theirs,
                    more: m,
                },
            ) => {
                callees.extend(theirs);
                callees.sort_unstable();
                callees.dedup();
                if callees.len() > MAX_CALLEES {
                    callees.truncate(MAX_CALLEES);
                    *more = true;
                }
                *more |= *m;
            }
            (
                Seen::Method { receiver, lists },
                Seen::Method {
                    receiver: theirs,
                    lists: l,
                },
            ) => {
                *receiver = receiver.join(*theirs);
                *lists = lists.join(*l);
            }
            // Two kinds were settled above.
            _ => {}
        }
    }
}

/// `mine` and `theirs` as one list, by ascending key: a record only one
/// side has is kept as it is, and two of one key are joined.
fn joined<T: Clone>(
    mine: Vec<T>,
    theirs: &[T],
    key: impl Fn(&T) -> u32,
    join: impl Fn(&mut T, &T),
) -> Vec<T> {
    let mut by_key: BTreeMap<u32, T> = BTreeMap::new();
    for one in mine {
        match by_key.entry(key(&one)) {
            Entry::Vacant(free) => {
                free.insert(one);
            }
            Entry::Occupied(mut held) => join(held.get_mut(), &one),
        }
    }
    for one in theirs {
        match by_key.entry(key(one)) {
            Entry::Vacant(free) => {
                free.insert(one.clone());
            }
            Entry::Occupied(mut held) => join(held.get_mut(), one),
        }
    }
    by_key.into_values().collect()
}

impl Site {
    /// The bytes the site's record takes, where the writer takes it:
    /// its pc, its kind and what it holds. What dropping the site takes
    /// off its function's length ([`Function::encoded_len`]).
    pub fn encoded_len(&self) -> usize {
        RECORD_LEAST + self.seen.encoded_len()
    }
}

impl Function {
    /// A function's record with nothing in it but its bucket: not
    /// settled, no lost build, never tried, no site, no loop and no mark.
    pub const fn new(index: u32, bucket: Bucket) -> Function {
        Function {
            index,
            bucket,
            settled: false,
            lost: 0,
            tried: Tried::Never,
            sites: Vec::new(),
            loops: Vec::new(),
            left: Vec::new(),
            closed: Vec::new(),
        }
    }

    /// Whether the function holds a mark: a lost build, a trial at any
    /// stage, a pc that left, or a closed point. Marks are one
    /// compiler's ([`Profile::maker`]).
    pub fn marked(&self) -> bool {
        self.lost != 0
            || self.tried != Tried::Never
            || !self.left.is_empty()
            || !self.closed.is_empty()
    }

    /// The bytes the function's record takes with every record of its
    /// own, where the writer takes it: what it adds to a profile's
    /// length.
    pub fn encoded_len(&self) -> usize {
        let sites: usize = self.sites.iter().map(Site::encoded_len).sum();
        FUNCTION_LEAST
            + sites
            + (self.loops.len() + self.left.len()) * (RECORD_LEAST + 1)
            + self.closed.len() * RECORD_LEAST
    }

    /// This function's record and `other`'s, of the same function, as
    /// one. See [`Profile::merge`].
    fn join(&mut self, other: &Function) {
        self.bucket = self.bucket.max(other.bucket);
        self.settled |= other.settled;
        self.lost = self.lost.max(other.lost);
        self.tried = self.tried.max(other.tried);
        self.sites = joined(
            core::mem::take(&mut self.sites),
            &other.sites,
            |site| site.pc,
            |site, with| site.seen.join(&with.seen),
        );
        self.loops = joined(
            core::mem::take(&mut self.loops),
            &other.loops,
            |at| at.pc,
            |at, with| at.bucket = at.bucket.max(with.bucket),
        );
        self.left = joined(
            core::mem::take(&mut self.left),
            &other.left,
            |at| at.pc,
            |at, with| at.count = at.count.max(with.count),
        );
        self.closed = joined(
            core::mem::take(&mut self.closed),
            &other.closed,
            |pc| *pc,
            |_, _| {},
        );
    }
}

fn put_count(out: &mut Vec<u8>, count: usize) -> Result<(), Refused> {
    let Ok(count) = u32::try_from(count) else {
        return Err(Refused {
            at: out.len(),
            why: COUNT_TOO_LARGE,
        });
    };
    out.extend_from_slice(&count.to_le_bytes());
    Ok(())
}

fn put_shape(out: &mut Vec<u8>, shape: &[String]) -> Result<(), Refused> {
    let Ok(count) = u16::try_from(shape.len()) else {
        return Err(Refused {
            at: out.len(),
            why: COUNT_TOO_LARGE,
        });
    };
    out.extend_from_slice(&count.to_le_bytes());
    let mut held = BTreeSet::new();
    for key in shape {
        let at = out.len();
        let len = match u16::try_from(key.len()) {
            Ok(0) => return Err(Refused { at, why: KEY_EMPTY }),
            Ok(len) if usize::from(len) <= MAX_KEY => len,
            _ => return Err(Refused { at, why: KEY_LONG }),
        };
        if !held.insert(key.as_str()) {
            return Err(Refused { at, why: KEY_TWICE });
        }
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(key.as_bytes());
    }
    Ok(())
}

/// What a site holds, after its pc and its kind.
fn put_seen(out: &mut Vec<u8>, seen: &Seen) -> Result<(), Refused> {
    let at = out.len();
    if seen.nothing() {
        return Err(Refused {
            at,
            why: SAW_NOTHING,
        });
    }
    match seen {
        Seen::Operands { left, right, lists } => {
            out.extend_from_slice(&left.to_le_bytes());
            out.extend_from_slice(&right.to_le_bytes());
            put_lists(out, *left, *lists)?;
        }
        Seen::Field { shapes, more } => {
            let mut shapes: Vec<&Vec<String>> = shapes.iter().collect();
            shapes.sort();
            let count = match u8::try_from(shapes.len()) {
                Ok(count) if usize::from(count) <= MAX_SHAPES => count,
                _ => {
                    return Err(Refused {
                        at,
                        why: THIRD_SHAPE,
                    })
                }
            };
            out.push(count);
            out.push(u8::from(*more));
            let mut before: Option<&Vec<String>> = None;
            for shape in shapes {
                if before == Some(shape) {
                    return Err(Refused {
                        at: out.len(),
                        why: SHAPE_TWICE,
                    });
                }
                before = Some(shape);
                put_shape(out, shape)?;
            }
        }
        Seen::Call { callees, more } => {
            let mut callees = callees.clone();
            callees.sort_unstable();
            if callees.len() > MAX_CALLEES {
                return Err(Refused {
                    at,
                    why: FIFTH_CALLEE,
                });
            }
            out.push(callees.len() as u8);
            out.push(u8::from(*more));
            for (n, callee) in callees.iter().enumerate() {
                if n > 0 && callees.get(n - 1) == Some(callee) {
                    return Err(Refused {
                        at: out.len(),
                        why: CALLEE_TWICE,
                    });
                }
                out.extend_from_slice(&callee.to_le_bytes());
            }
        }
        Seen::Method { receiver, lists } => {
            out.extend_from_slice(&receiver.to_le_bytes());
            put_lists(out, *receiver, *lists)?;
        }
    }
    Ok(())
}

/// Whether a site that saw `of` can say of its lists that they lay as `lists` has it.
const fn lay_a_list(of: TagSet, lists: Lists) -> bool {
    lists.is_empty() || of.has(value::LIST)
}

/// How the lists lay among what a site has seen as `of`.
fn put_lists(out: &mut Vec<u8>, of: TagSet, lists: Lists) -> Result<(), Refused> {
    if !lay_a_list(of, lists) {
        return Err(Refused {
            at: out.len(),
            why: NO_LIST,
        });
    }
    out.push(lists.bits());
    Ok(())
}

/// One record of a function for the writer: its pc, its kind and what
/// it holds, borrowed from the function.
struct Laid<'a> {
    pc: u32,
    kind: u8,
    holds: Holds<'a>,
}

enum Holds<'a> {
    Site(&'a Seen),
    Byte(u8),
    Nothing,
}

/// A function's records, in the order they are written: by pc, and a
/// pc's by kind.
fn laid(function: &Function) -> Vec<Laid<'_>> {
    let sites = function.sites.iter().map(|site| Laid {
        pc: site.pc,
        kind: site.seen.kind(),
        holds: Holds::Site(&site.seen),
    });
    let loops = function.loops.iter().map(|at| Laid {
        pc: at.pc,
        kind: KIND_LOOP,
        holds: Holds::Byte(at.bucket),
    });
    let left = function.left.iter().map(|at| Laid {
        pc: at.pc,
        kind: KIND_LEFT,
        holds: Holds::Byte(at.count),
    });
    let closed = function.closed.iter().map(|pc| Laid {
        pc: *pc,
        kind: KIND_CLOSED,
        holds: Holds::Nothing,
    });
    let mut records: Vec<Laid<'_>> = sites.chain(loops).chain(left).chain(closed).collect();
    records.sort_by_key(|record| (record.pc, record.kind));
    records
}

/// A function's records, after its own ten bytes.
fn put_records(out: &mut Vec<u8>, function: &Function) -> Result<(), Refused> {
    let records = laid(function);
    put_count(out, records.len())?;
    let mut before: Option<(u32, u8)> = None;
    for record in records {
        let at = out.len();
        let beside = before.filter(|(pc, _)| *pc == record.pc);
        if beside.is_some_and(|(_, kind)| record.kind <= kind) {
            return Err(Refused {
                at,
                why: RECORD_ORDER,
            });
        }
        out.extend_from_slice(&record.pc.to_le_bytes());
        if beside.is_some() && record.kind <= KIND_LAST_SITE {
            // The one before it is of a lower kind, so a site too.
            return Err(Refused {
                at: out.len(),
                why: TWO_SITES,
            });
        }
        before = Some((record.pc, record.kind));
        out.push(record.kind);
        let at = out.len();
        match record.holds {
            Holds::Site(seen) => put_seen(out, seen)?,
            Holds::Byte(bucket) if record.kind == KIND_LOOP => {
                if bucket > Bucket::MOST {
                    return Err(Refused { at, why: BAD_LOOP });
                }
                out.push(bucket);
            }
            Holds::Byte(count) => {
                if count == 0 {
                    return Err(Refused {
                        at,
                        why: LEFT_NOTHING,
                    });
                }
                out.push(count);
            }
            Holds::Nothing => {}
        }
    }
    Ok(())
}

impl Profile {
    /// A profile of `module` that holds nothing yet, measured with
    /// these values: no function, never judged, no maker.
    pub const fn new(module: [u8; 32], quantum: u32, window: u64, warm: u32) -> Profile {
        Profile {
            module,
            quantum,
            window,
            warm,
            judged: NOT_JUDGED,
            maker: NO_MAKER,
            functions: Vec::new(),
        }
    }

    /// The profile's one encoding: its functions by ascending index,
    /// each one's records by ascending pc and a pc's by kind, each
    /// field site's shapes in ascending order, whatever order they
    /// have here. Nothing in `self` is changed, and what is written
    /// [`Profile::from_bytes`] reads back.
    ///
    /// Refused, with nothing written, is a profile format 4 has no
    /// bytes for. These types can hold what the format cannot:
    ///
    /// - two functions of one index, two sites of one pc, two loops,
    ///   two counts of leaves or two closed points of one pc, a shape
    ///   or a callee twice in a site;
    /// - more than [`MAX_SHAPES`] shapes in a field site, and more than
    ///   [`MAX_CALLEES`] callees in a call's;
    /// - a site that holds nothing it saw: operands with both sets
    ///   empty, a field with no shape and no mark, a call with no
    ///   callee and no mark, a method call with an empty receiver;
    /// - a key that is empty or longer than [`MAX_KEY`], and a key
    ///   twice in a shape;
    /// - a bucket above [`Bucket::MOST`], a function's or a loop's;
    /// - more lost builds than [`LOST_MOST`], a count of leaves of
    ///   zero, and a count of tries with no answer that is zero or more
    ///   than [`TRIES_MOST`];
    /// - more functions or records than a 32-bit count holds, and more
    ///   keys in a shape than a 16-bit one;
    /// - a maker and no mark of its.
    ///
    /// The refusal is the reader's own ([`Refused`]): `why` is what
    /// the reader would say of such bytes, and `at` is a byte offset
    /// in the encoding, not an index into `self`: how many bytes had
    /// been written when the writer stopped, which is where the
    /// refused field would have started. The records are written in
    /// their sorted order, so that is the offset a reader would name.
    /// A maker over no mark is known when the last record is written,
    /// to the reader too, and is refused where the maker lies.
    ///
    /// A script can write an empty key, and one longer than
    /// [`MAX_KEY`], so those two are not a caller's mistake: whoever
    /// makes a profile from a run's records decides what such a site
    /// keeps (its mark, and no such shape).
    pub fn to_bytes(&self) -> Result<Vec<u8>, Refused> {
        let mut out = Vec::with_capacity(self.encoded_len());
        out.extend_from_slice(&MAGIC);
        out.extend_from_slice(&FORMAT.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&self.module);
        out.extend_from_slice(&self.quantum.to_le_bytes());
        out.extend_from_slice(&self.window.to_le_bytes());
        out.extend_from_slice(&self.warm.to_le_bytes());
        put_count(&mut out, self.functions.len())?;
        out.extend_from_slice(&self.judged);
        let at_maker = out.len();
        out.extend_from_slice(&self.maker);
        let mut functions: Vec<&Function> = self.functions.iter().collect();
        functions.sort_by_key(|function| function.index);
        let mut before: Option<u32> = None;
        for function in functions {
            let at = out.len();
            if before.is_some_and(|before| function.index <= before) {
                return Err(Refused {
                    at,
                    why: FUNCTION_ORDER,
                });
            }
            before = Some(function.index);
            out.extend_from_slice(&function.index.to_le_bytes());
            out.push(match function.bucket {
                Bucket::Reached => REACHED,
                Bucket::Samples(k) if k <= Bucket::MOST => k,
                Bucket::Samples(_) => {
                    return Err(Refused {
                        at: out.len(),
                        why: BAD_BUCKET,
                    })
                }
            });
            if function.lost > LOST_MOST {
                // The bits a fourth lost build would take are the
                // state's reserved ones.
                return Err(Refused {
                    at: out.len(),
                    why: BAD_STATE,
                });
            }
            let Some(tried) = function.tried.bits() else {
                return Err(Refused {
                    at: out.len(),
                    why: BAD_TRIED,
                });
            };
            out.push(
                u8::from(function.settled)
                    | (function.lost << STATE_LOST_SHIFT)
                    | (tried << STATE_TRIED_SHIFT),
            );
            put_records(&mut out, function)?;
        }
        if self.maker != NO_MAKER && !self.marked() {
            return Err(Refused {
                at: at_maker,
                why: MAKER_OF_NOTHING,
            });
        }
        Ok(out)
    }

    /// Whether the format has bytes for this profile:
    /// [`Profile::to_bytes`]'s answer without its bytes, for a caller
    /// that wants to know before it has anywhere to put them.
    pub fn check(&self) -> Result<(), Refused> {
        self.to_bytes().map(|_| ())
    }

    /// How long the profile's bytes are, where the writer takes it:
    /// the header and every function's record
    /// ([`Function::encoded_len`]). For a writer that holds a profile
    /// to a length before it writes it.
    pub fn encoded_len(&self) -> usize {
        HEADER_LEN
            + self
                .functions
                .iter()
                .map(Function::encoded_len)
                .sum::<usize>()
    }

    /// A profile, from its bytes, all of them. Refuses bytes that are
    /// not exactly what [`Profile::to_bytes`] writes for some profile:
    ///
    /// - another start, another format (formats 1, 2 and 3 among them), a
    ///   flag set: nothing after them means what this reader would take it
    ///   to mean;
    /// - a count that the bytes left could not hold, and bytes that
    ///   end inside a record: nothing is allocated, and nothing read,
    ///   past the input;
    /// - functions, records, shapes or callees that are out of order or
    ///   listed twice, and two sites at one pc: one profile would have
    ///   several encodings, and a merge would have two records to
    ///   choose between;
    /// - a bucket, kind or mark that is no value of its field, a
    ///   state or a set with a reserved bit on, a state whose trial is
    ///   at no stage: a later format may give them a meaning, and this
    ///   reader has none for them;
    /// - a field site with more than [`MAX_SHAPES`] shapes, and a call's
    ///   with more than [`MAX_CALLEES`] callees;
    /// - a record that holds nothing (operands with both sets empty,
    ///   a field with no shape and no mark, a call with no callee and
    ///   no mark, a method call with an empty receiver, a count of
    ///   leaves of zero): a pc that saw nothing has no record, and one
    ///   meaning has one encoding;
    /// - a key that is empty, longer than [`MAX_KEY`], not UTF-8, or
    ///   twice in its shape: no map has such keys, so no run's shape
    ///   could match;
    /// - bytes after the last record;
    /// - a maker over no mark: zeros say that, and nothing else does.
    ///
    /// What it cannot check is what only the module knows: that a
    /// function of that index exists, that a pc is an instruction of
    /// it, that the instruction there is of the site's kind, a
    /// `steps` under a loop's record, or a resume point under a closed
    /// one. Nor can it check the maker: that is whatever compiler
    /// `cig` trusted when the marks were made.
    pub fn from_bytes(bytes: &[u8]) -> Result<Profile, Refused> {
        let mut reader = Reader { rest: bytes, at: 0 };
        if reader.array(ENDS_IN_HEADER)? != MAGIC {
            return Err(Refused {
                at: 0,
                why: NOT_A_PROFILE,
            });
        }
        let at = reader.at;
        if reader.u16(ENDS_IN_HEADER)? != FORMAT {
            return Err(Refused {
                at,
                why: OTHER_FORMAT,
            });
        }
        let at = reader.at;
        if reader.u16(ENDS_IN_HEADER)? != 0 {
            return Err(Refused { at, why: FLAG_SET });
        }
        let module = reader.array(ENDS_IN_HEADER)?;
        let quantum = reader.u32(ENDS_IN_HEADER)?;
        let window = u64::from_le_bytes(reader.array(ENDS_IN_HEADER)?);
        let warm = reader.u32(ENDS_IN_HEADER)?;
        let at_count = reader.at;
        let count = reader.u32(ENDS_IN_HEADER)?;
        let judged = reader.array(ENDS_IN_HEADER)?;
        let at_maker = reader.at;
        let maker = reader.array(ENDS_IN_HEADER)?;
        // The count is held to the bytes after the header: the
        // records' own.
        let count = reader.held(count, FUNCTION_LEAST, at_count, TOO_MANY_FUNCTIONS)?;
        let mut functions: Vec<Function> = Vec::with_capacity(count.min(ROOM));
        for _ in 0..count {
            let function = reader.function(functions.last().map(|before| before.index))?;
            functions.push(function);
        }
        if !reader.rest.is_empty() {
            return Err(Refused {
                at: reader.at,
                why: TRAILING,
            });
        }
        let profile = Profile {
            module,
            quantum,
            window,
            warm,
            judged,
            maker,
            functions,
        };
        if profile.maker != NO_MAKER && !profile.marked() {
            return Err(Refused {
                at: at_maker,
                why: MAKER_OF_NOTHING,
            });
        }
        Ok(profile)
    }

    /// Whether the profile's buckets were counted with these values:
    /// the steps between two samples, the steps a recording lasts and
    /// the samples that make a function warm. A reader whose own
    /// values are others reads the profile for its sites and not for
    /// its buckets.
    pub fn measured_with(&self, quantum: u32, window: u64, warm: u32) -> bool {
        (self.quantum, self.window, self.warm) == (quantum, window, warm)
    }

    /// Whether any function holds a mark ([`Function::marked`]): a
    /// lost build, a trial, a pc that left, a closed point.
    pub fn marked(&self) -> bool {
        self.functions.iter().any(Function::marked)
    }

    /// Drop every mark, and the maker with them: each function's
    /// `lost` is 0, it was never tried, and it holds no left and no
    /// closed. What is of the
    /// bytecode stays: the sites, both kinds of bucket, `settled`.
    /// Returns whether anything went.
    ///
    /// For whoever trusts another compiler than the one the marks are
    /// of: a compiler's marks say what its code did, and another's
    /// code has yet to do anything.
    pub fn drop_marks(&mut self) -> bool {
        let mut dropped = self.maker != NO_MAKER;
        self.maker = NO_MAKER;
        for function in &mut self.functions {
            dropped |= function.marked();
            function.lost = 0;
            function.tried = Tried::Never;
            function.left.clear();
            function.closed.clear();
        }
        dropped
    }

    /// The profile as a compiler is handed it: the same, never judged
    /// and with no maker named. Those two say what was last looked at
    /// and by whose code the marks were made, and nothing of the
    /// module; without them the bytes are what a compiler reads and
    /// nothing else, so a hash over them is the same for two profiles
    /// a compiler could not tell apart (decision 0008, section 8).
    /// That hash is part of what `judged` is made of, so it cannot be
    /// of bytes that hold it.
    ///
    /// The marks stay, under no name, but one: a count of runs that
    /// began a trial and had no answer, below [`TRIES_MOST`], is handed
    /// on as never tried. Such a count says nothing a compiler could
    /// compile from, and the build that is being tried is still the
    /// build of this profile: with the count in these bytes, the first
    /// run that ended too soon would have the profile judged again and
    /// the trial's build replaced before any run could finish it. An
    /// answer is handed on, since an answer is what another build is
    /// due for. What [`Profile::to_bytes`] takes of a profile it takes
    /// of this one.
    pub fn for_compiler(&self) -> Profile {
        let mut handed = Profile {
            judged: NOT_JUDGED,
            maker: NO_MAKER,
            ..self.clone()
        };
        for function in &mut handed.functions {
            if function.tried.answer().is_none() {
                function.tried = Tried::Never;
            }
        }
        handed
    }

    /// Take in what `other` holds, so that this profile holds what
    /// both held.
    ///
    /// Refused, with nothing changed: a profile of another module, one
    /// whose buckets were counted with other values, and one whose
    /// marks are another compiler's where both hold marks
    /// ([`Mismatch`]).
    ///
    /// Both profiles are to pass [`Profile::check`] first. A merge
    /// joins what it is handed and refuses nothing but a mismatch: a
    /// profile the writer refuses (a script can write an empty key, or
    /// one over [`MAX_KEY`], and a profile made from its run may hold
    /// it) is not made writable by a merge, and what it is merged into
    /// is then refused too. Two functions of one index in this
    /// profile are joined as two profiles' would be.
    ///
    /// `judged` stays where the two say the same, and is
    /// [`NOT_JUDGED`] where they differ. The maker is the one both
    /// name; where they name two, the side with no
    /// mark takes the other's, since a maker is of marks and of
    /// nothing else. Marks under two makers are not joined: whoever
    /// merges drops the ones it does not trust first
    /// ([`Profile::drop_marks`]).
    ///
    /// A function only one of the two holds is kept as it is. For a
    /// function both hold, the bucket is the higher of the two
    /// ([`Bucket::Reached`] below every count), `settled` is set when
    /// either's is, `lost` is the higher of the two, `tried` is the
    /// later stage of the two ([`Tried`]'s order), and a record only
    /// one holds is kept. For a record both hold:
    ///
    /// - **operands** and a **method**'s receiver join by set;
    /// - a **field** keeps the shapes of both, at most
    ///   [`MAX_SHAPES`]: when the two hold more between them, the
    ///   first in ascending order stay and the mark is set, as a third
    ///   shape sets it in a run;
    /// - a **call** keeps the callees of both, at most [`MAX_CALLEES`]:
    ///   when the two hold more between them, the ones of the lowest
    ///   index stay and the mark is set, as a fifth callee sets it in a
    ///   run;
    /// - a mark that either has set stays set;
    /// - **two kinds of site at one pc** cannot come from one module,
    ///   where a pc is one instruction. The site of the lower kind
    ///   number stays, so the result is still the same either way
    ///   round;
    /// - a **loop** keeps the higher bucket, and a **left** the higher
    ///   count;
    /// - a **closed** point is closed.
    ///
    /// Which shapes and which callees stay is decided by their order
    /// and not by which profile was merged into which, and every other
    /// join is a maximum or a union, so merging is commutative,
    /// associative and idempotent on the bytes [`Profile::to_bytes`]
    /// writes: two runs that merge in either order agree (decision
    /// 0004, section 8), and merging a profile a second time changes
    /// nothing.
    ///
    /// The functions are left by ascending index, and the records of a
    /// function both hold by ascending pc.
    pub fn merge(&mut self, other: &Profile) -> Result<(), Mismatch> {
        if self.module != other.module {
            return Err(Mismatch::Module);
        }
        if self.quantum != other.quantum {
            return Err(Mismatch::Quantum);
        }
        if self.window != other.window {
            return Err(Mismatch::Window);
        }
        if self.warm != other.warm {
            return Err(Mismatch::Warm);
        }
        if self.maker != other.maker {
            self.maker = match (self.marked(), other.marked()) {
                (true, true) => return Err(Mismatch::Maker),
                (true, false) => self.maker,
                (false, true) => other.maker,
                // Neither holds a mark, so neither's maker is of
                // anything.
                (false, false) => NO_MAKER,
            };
        }
        if self.judged != other.judged {
            self.judged = NOT_JUDGED;
        }
        let mine = core::mem::take(&mut self.functions);
        self.functions = joined(
            mine,
            &other.functions,
            |function| function.index,
            Function::join,
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests;
