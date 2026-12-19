// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! A profile: what earlier runs of one module found, as bytes.
//!
//! A run samples a script's functions and records what the sites of
//! the warm ones saw (`docs/decisions/0003-feedback-in-the-vm.md` and
//! `docs/decisions/0004-warm-functions-and-the-kept-profile.md`). A
//! **profile** is what is kept of that for one module: for each
//! function it keeps, the most samples a run took in it, and what its
//! recorded sites saw. `cig` writes a profile and exports one, and
//! `cig-cherry` reads one. Both depend on this crate, so the bytes are
//! stated once, here, beside the sets they carry ([`TagSet`]: decision
//! 0005, section 7).
//!
//! This module is the bytes and nothing else: the types, a writer
//! ([`Profile::to_bytes`]), a reader ([`Profile::from_bytes`]) and the
//! merge of two profiles ([`Profile::merge`]). It reads and writes no
//! file and sees no key: the file a profile is kept in, and the MAC
//! over it, are `cig`'s (decision 0004, sections 5 to 11).
//!
//! ```text
//! the header: 64 bytes
//! offset  length  field
//!      0       8  MAGIC      "cigprof\0"
//!      8       2  FORMAT     1
//!     10       2  flags      0: every bit is reserved
//!     12      32  module     the module's own hash
//!     44       4  quantum    the steps between two samples
//!     48       8  window     the steps a recording lasts; 0: the whole run
//!     56       4  warm       the samples that make a function warm
//!     60       4  functions  how many function records follow
//!
//! a function record: 10 bytes, then its sites
//!      0       4  index      the function's index in the module
//!      4       1  bucket     0 to 31, or 0xFF
//!      5       1  state      0 reached, 1 started
//!      6       4  sites      how many site records follow
//!
//! a site record: 5 bytes, then what its kind holds
//!      0       4  pc
//!      4       1  kind       1 operands, 2 field, 3 call, 4 method
//!
//! operands   left u16, right u16    a set's bits each
//! field      count u8 (0, 1 or 2), more u8 (0 or 1), then `count` shapes
//! call       callee u32 (u32::MAX: none), more u8 (0 or 1)
//! method     receiver u16           a set's bits
//!
//! a shape    keys u16, then each key: len u16 (1 to 4,096), UTF-8 bytes
//! ```
//!
//! Every integer is little-endian, and nothing is padded. A set is
//! [`TagSet`]'s own sixteen bits, the five reserved ones zero
//! ([`TagSet::to_le_bytes`]).
//!
//! **The header says which module, and what the numbers were measured
//! with.** A function's index and a site's pc mean nothing for any
//! other module, so the module's hash is always there: a module with
//! no hash has no profile. A bucket counts samples, and a count of
//! samples means something only beside the steps between two samples,
//! the steps a recording lasts and the count that makes a function
//! warm: a reader with other values reads the sites and not the
//! buckets ([`Profile::measured_with`]).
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
//! **A pc that saw nothing has no record,** and neither has a function
//! no recording reached and no run found warm. So a site record that
//! holds nothing is refused, whatever its kind: operands with both
//! sets empty, a field with no shape and no mark, a call with no
//! callee and no mark, a method call with an empty receiver. Each
//! would be a second way to write what no record already says.
//!
//! **A profile has exactly one encoding.** The records lie in
//! ascending order (functions by index, a function's sites by pc, a
//! site's shapes key by key), no two of one index, pc or shape; every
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
//! what format 1 has no bytes for (a third shape, an empty key, two
//! sites of one pc), so [`Profile::to_bytes`] gives back a `Result`,
//! and says of a profile it does not write what the reader would say
//! of its bytes. No profile is written as something else, or as
//! nothing.
//!
//! **A merge is the same either way round.** Two runs that each merge
//! what they found into the kept profile have to agree whichever
//! merges first (decision 0004, section 8), so [`Profile::merge`] is
//! commutative, associative and idempotent on the bytes. A run's own
//! record keeps the first callee it saw and the first two shapes; a
//! merge has no "first" that both orders agree on, so where two
//! profiles differ it chooses by order and not by side:
//!
//! - of two callees, the lower index stays;
//! - of the shapes the two hold between them, when those are more than
//!   [`MAX_SHAPES`], the two smallest in ascending order stay;
//! - of two kinds at one pc (which no two profiles of one module
//!   hold), the lower kind number stays.
//!
//! The first two set the mark, where a run would have set it.
//!
//! **Format 1 grows by its number.** A guess, when a profile keeps
//! one, is new fields under a new [`FORMAT`]; the flags are not a way
//! around that, and a reader refuses a profile with any set.

#![forbid(unsafe_code)]

use crate::tagset::TagSet;
use core::fmt;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

/// A profile's first eight bytes.
pub const MAGIC: [u8; 8] = *b"cigprof\0";

/// The format of the profile this module writes and reads.
pub const FORMAT: u16 = 1;

/// The header's length.
pub const HEADER_LEN: usize = 64;

/// The longest key a shape holds, in bytes.
pub const MAX_KEY: usize = 4096;

/// The most shapes a field site holds. One more is the site's mark, as
/// it is in a run's own record (decision 0003, section 5).
pub const MAX_SHAPES: usize = 2;

/// The most records a reader makes room for before it has read them.
/// A count is held to the bytes left, and past this the room grows
/// with the records read, so bytes that claim many records and hold
/// few are given room for few.
const ROOM: usize = 1024;

/// The least bytes a function record takes: one with no site.
const FUNCTION_LEAST: usize = 10;
/// The least bytes a site record takes: a field site with a mark and no
/// shape, or a method call.
const SITE_LEAST: usize = 7;
/// The least bytes a key takes before it is refused for what it is:
/// its length. (A key the reader takes is one byte more at the least.)
const KEY_LEAST: usize = 2;

/// The `bucket` byte of a function no run sampled warm.
const REACHED: u8 = 0xFF;
/// The `callee` of a call site that saw no function of the program.
const NO_CALLEE: u32 = u32::MAX;

const KIND_OPERANDS: u8 = 1;
const KIND_FIELD: u8 = 2;
const KIND_CALL: u8 = 3;
const KIND_METHOD: u8 = 4;

// What a refusal says ([`Refused::why`]).
const NOT_A_PROFILE: &str = "it does not start as a profile does";
const OTHER_FORMAT: &str = "its format is not the one this reads";
const FLAG_SET: &str = "a reserved flag is set";
const ENDS_IN_HEADER: &str = "it ends inside its header";
const ENDS_IN_FUNCTION: &str = "it ends inside a function record";
const ENDS_IN_SITE: &str = "it ends inside a site record";
const ENDS_IN_KEY: &str = "it ends inside a key";
const TOO_MANY_FUNCTIONS: &str = "its count of functions runs past its end";
const TOO_MANY_SITES: &str = "a function's count of sites runs past the end";
const TOO_MANY_KEYS: &str = "a shape's count of keys runs past the end";
const FUNCTION_ORDER: &str = "a function's index is not above the one before it";
const SITE_ORDER: &str = "a site's pc is not above the one before it";
const BAD_BUCKET: &str = "a bucket is neither 0 to 31 nor 0xFF";
const BAD_STATE: &str = "a state is neither 0 nor 1";
const BAD_KIND: &str = "a site's kind is none of 1 to 4";
const RESERVED_BIT: &str = "a reserved bit of a set is on";
const BAD_MARK: &str = "a mark is neither 0 nor 1";
const THIRD_SHAPE: &str = "a field site holds more than two shapes";
const SAW_NOTHING: &str = "a site holds nothing it saw";
const SHAPE_TWICE: &str = "a site lists a shape twice";
const SHAPE_ORDER: &str = "a site's shapes are not in ascending order";
const KEY_EMPTY: &str = "a key is empty";
const KEY_LONG: &str = "a key is longer than 4,096 bytes";
const KEY_NOT_UTF8: &str = "a key is not UTF-8";
const KEY_TWICE: &str = "a shape holds a key twice";
const TRAILING: &str = "bytes follow its last record";
// The two only a writer meets: a reader's bytes cannot say them.
const CALLEE_IS_NONE: &str = "a callee is the number that says there is none";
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
    /// A recording was started on this function (decision 0003,
    /// section 3), so a later run starts no other on it. `false` for a
    /// function a recording only passed through. It goes with either
    /// bucket: a run that records from its first instruction starts
    /// its recording on the top level and takes no sample, so that
    /// function is `started` and [`Bucket::Reached`].
    pub started: bool,
    /// What its recorded sites saw. [`Profile::to_bytes`] writes them
    /// by ascending pc, whatever their order here; no two may have one
    /// pc.
    pub sites: Vec<Site>,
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
        /// The function of the program that was called, by its index
        /// in the module; `None` when the site saw none, and then the
        /// mark is set. Never `u32::MAX`, which is the number the
        /// bytes say `None` with.
        callee: Option<u32>,
        /// The site saw more than it keeps: a second callee, or one
        /// that is no function of the program.
        more: bool,
    },
    /// A method call.
    Method {
        /// Every tag the receiver had: one at the least.
        receiver: TagSet,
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
    /// not. From the writer, the same offset in the bytes it was
    /// writing: how many it had written when it stopped.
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
        })
    }
}

impl std::error::Error for Mismatch {}

/// What is left of a profile's bytes, and where it starts in them.
struct Reader<'a> {
    rest: &'a [u8],
    at: usize,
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

    /// A 32-bit count of records that take `least` bytes each at the
    /// least: refused when the bytes left could not hold that many, so
    /// nothing is allocated that the input's own length does not bound.
    fn count(
        &mut self,
        least: usize,
        ends: &'static str,
        too_many: &'static str,
    ) -> Result<usize, Refused> {
        let at = self.at;
        let count = self.u32(ends)?;
        // In 64 bits the product cannot overflow.
        if u64::from(count) * least as u64 > self.rest.len() as u64 {
            return Err(Refused { at, why: too_many });
        }
        Ok(count as usize)
    }

    /// One key of a shape.
    fn key(&mut self) -> Result<&'a str, Refused> {
        let at = self.at;
        let len = usize::from(self.u16(ENDS_IN_SITE)?);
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
        let count = usize::from(self.u16(ENDS_IN_SITE)?);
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

    /// What a site of `kind` saw.
    fn seen(&mut self, kind: u8, at_kind: usize) -> Result<Seen, Refused> {
        match kind {
            KIND_OPERANDS => Ok(Seen::Operands {
                left: self.set(ENDS_IN_SITE)?,
                right: self.set(ENDS_IN_SITE)?,
            }),
            KIND_FIELD => {
                let at = self.at;
                let count = usize::from(self.u8(ENDS_IN_SITE)?);
                if count > MAX_SHAPES {
                    return Err(Refused {
                        at,
                        why: THIRD_SHAPE,
                    });
                }
                let more = self.mark(ENDS_IN_SITE)?;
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
                let callee = self.u32(ENDS_IN_SITE)?;
                Ok(Seen::Call {
                    callee: (callee != NO_CALLEE).then_some(callee),
                    more: self.mark(ENDS_IN_SITE)?,
                })
            }
            KIND_METHOD => Ok(Seen::Method {
                receiver: self.set(ENDS_IN_SITE)?,
            }),
            _ => Err(Refused {
                at: at_kind,
                why: BAD_KIND,
            }),
        }
    }

    /// One site record; `after` is the pc of the one before it.
    fn site(&mut self, after: Option<u32>) -> Result<Site, Refused> {
        let at = self.at;
        let pc = self.u32(ENDS_IN_SITE)?;
        if after.is_some_and(|before| pc <= before) {
            return Err(Refused {
                at,
                why: SITE_ORDER,
            });
        }
        let at_kind = self.at;
        let kind = self.u8(ENDS_IN_SITE)?;
        let at = self.at;
        let seen = self.seen(kind, at_kind)?;
        if seen.nothing() {
            // A pc that saw nothing has no record: this would be one
            // more way to write that.
            return Err(Refused {
                at,
                why: SAW_NOTHING,
            });
        }
        Ok(Site { pc, seen })
    }

    /// One function record and its sites; `after` is the index of the
    /// one before it.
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
        let started = match self.u8(ENDS_IN_FUNCTION)? {
            0 => false,
            1 => true,
            _ => return Err(Refused { at, why: BAD_STATE }),
        };
        let count = self.count(SITE_LEAST, ENDS_IN_FUNCTION, TOO_MANY_SITES)?;
        let mut sites: Vec<Site> = Vec::with_capacity(count.min(ROOM));
        for _ in 0..count {
            let site = self.site(sites.last().map(|before| before.pc))?;
            sites.push(site);
        }
        Ok(Function {
            index,
            bucket,
            started,
            sites,
        })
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
            Seen::Operands { left, right } => left.is_empty() && right.is_empty(),
            Seen::Field { shapes, more } => shapes.is_empty() && !*more,
            Seen::Call { callee, more } => callee.is_none() && !*more,
            Seen::Method { receiver } => receiver.is_empty(),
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
            (Seen::Operands { left, right }, Seen::Operands { left: l, right: r }) => {
                *left = left.join(*l);
                *right = right.join(*r);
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
                Seen::Call { callee, more },
                Seen::Call {
                    callee: theirs,
                    more: m,
                },
            ) => {
                match (*callee, *theirs) {
                    (Some(mine), Some(other)) if mine != other => {
                        *callee = Some(mine.min(other));
                        *more = true;
                    }
                    (None, Some(_)) => *callee = *theirs,
                    _ => {}
                }
                *more |= *m;
            }
            (Seen::Method { receiver }, Seen::Method { receiver: theirs }) => {
                *receiver = receiver.join(*theirs);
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

impl Function {
    /// This function's record and `other`'s, of the same function, as
    /// one. See [`Profile::merge`].
    fn join(&mut self, other: &Function) {
        self.bucket = self.bucket.max(other.bucket);
        self.started |= other.started;
        let mine = core::mem::take(&mut self.sites);
        self.sites = joined(
            mine,
            &other.sites,
            |site| site.pc,
            |site, with| site.seen.join(&with.seen),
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

fn put_seen(out: &mut Vec<u8>, seen: &Seen) -> Result<(), Refused> {
    out.push(seen.kind());
    let at = out.len();
    if seen.nothing() {
        return Err(Refused {
            at,
            why: SAW_NOTHING,
        });
    }
    match seen {
        Seen::Operands { left, right } => {
            out.extend_from_slice(&left.to_le_bytes());
            out.extend_from_slice(&right.to_le_bytes());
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
        Seen::Call { callee, more } => {
            if *callee == Some(NO_CALLEE) {
                return Err(Refused {
                    at,
                    why: CALLEE_IS_NONE,
                });
            }
            out.extend_from_slice(&callee.unwrap_or(NO_CALLEE).to_le_bytes());
            out.push(u8::from(*more));
        }
        Seen::Method { receiver } => out.extend_from_slice(&receiver.to_le_bytes()),
    }
    Ok(())
}

impl Profile {
    /// The profile's one encoding: its functions by ascending index,
    /// each one's sites by ascending pc, each field site's shapes in
    /// ascending order, whatever order they have here. Nothing in
    /// `self` is changed, and what is written
    /// [`Profile::from_bytes`] reads back.
    ///
    /// Refused, with nothing written, is a profile format 1 has no
    /// bytes for. These types can hold what the format cannot:
    ///
    /// - two functions of one index, two sites of one pc, a shape
    ///   twice in a site;
    /// - more than [`MAX_SHAPES`] shapes in a field site;
    /// - a site that holds nothing it saw: operands with both sets
    ///   empty, a field with no shape and no mark, a call with no
    ///   callee and no mark, a method call with an empty receiver;
    /// - a key that is empty or longer than [`MAX_KEY`], and a key
    ///   twice in a shape;
    /// - a bucket above [`Bucket::MOST`];
    /// - a callee of `Some(u32::MAX)`, the number the bytes say
    ///   `None` with;
    /// - more functions or sites than a 32-bit count holds, and more
    ///   keys in a shape than a 16-bit one.
    ///
    /// The refusal is the reader's own ([`Refused`]): `why` is what
    /// the reader would say of such bytes, and `at` is a byte offset
    /// in the encoding, not an index into `self`: how many bytes had
    /// been written when the writer stopped, which is where the
    /// refused field would have started. The records are written in
    /// their sorted order, so that is the offset a reader would name.
    ///
    /// A script can write an empty key, and one longer than
    /// [`MAX_KEY`], so those two are not a caller's mistake: whoever
    /// makes a profile from a run's records decides what such a site
    /// keeps (its mark, and no such shape).
    pub fn to_bytes(&self) -> Result<Vec<u8>, Refused> {
        let mut out = Vec::with_capacity(HEADER_LEN + self.functions.len() * FUNCTION_LEAST);
        out.extend_from_slice(&MAGIC);
        out.extend_from_slice(&FORMAT.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&self.module);
        out.extend_from_slice(&self.quantum.to_le_bytes());
        out.extend_from_slice(&self.window.to_le_bytes());
        out.extend_from_slice(&self.warm.to_le_bytes());
        put_count(&mut out, self.functions.len())?;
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
            out.push(u8::from(function.started));
            put_count(&mut out, function.sites.len())?;
            let mut sites: Vec<&Site> = function.sites.iter().collect();
            sites.sort_by_key(|site| site.pc);
            let mut before: Option<u32> = None;
            for site in sites {
                if before.is_some_and(|before| site.pc <= before) {
                    return Err(Refused {
                        at: out.len(),
                        why: SITE_ORDER,
                    });
                }
                before = Some(site.pc);
                out.extend_from_slice(&site.pc.to_le_bytes());
                put_seen(&mut out, &site.seen)?;
            }
        }
        Ok(out)
    }

    /// Whether format 1 has bytes for this profile:
    /// [`Profile::to_bytes`]'s answer without its bytes, for a caller
    /// that wants to know before it has anywhere to put them.
    pub fn check(&self) -> Result<(), Refused> {
        self.to_bytes().map(|_| ())
    }

    /// A profile, from its bytes, all of them. Refuses bytes that are
    /// not exactly what [`Profile::to_bytes`] writes for some profile:
    ///
    /// - another start, another format, a flag set: nothing after them
    ///   means what this reader would take it to mean;
    /// - a count that the bytes left could not hold, and bytes that
    ///   end inside a record: nothing is allocated, and nothing read,
    ///   past the input;
    /// - functions, sites or shapes that are out of order or listed
    ///   twice: one profile would have several encodings, and a merge
    ///   would have two records to choose between;
    /// - a bucket, state, kind or mark that is no value of its field,
    ///   and a set with a reserved bit on: a later format may give
    ///   them a meaning, and this reader has none for them;
    /// - a field site with more than [`MAX_SHAPES`] shapes;
    /// - a site that holds nothing it saw (operands with both sets
    ///   empty, a field with no shape and no mark, a call with no
    ///   callee and no mark, a method call with an empty receiver): a
    ///   pc that saw nothing has no record, and one meaning has one
    ///   encoding;
    /// - a key that is empty, longer than [`MAX_KEY`], not UTF-8, or
    ///   twice in its shape: no map has such keys, so no run's shape
    ///   could match;
    /// - bytes after the last record.
    ///
    /// What it cannot check is what only the module knows: that a
    /// function of that index exists, that a pc is an instruction of
    /// it, and that the instruction there is of the site's kind.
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
        let count = reader.count(FUNCTION_LEAST, ENDS_IN_HEADER, TOO_MANY_FUNCTIONS)?;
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
        Ok(Profile {
            module,
            quantum,
            window,
            warm,
            functions,
        })
    }

    /// Whether the profile's buckets were counted with these values:
    /// the steps between two samples, the steps a recording lasts and
    /// the samples that make a function warm. A reader whose own
    /// values are others reads the profile for its sites and not for
    /// its buckets.
    pub fn measured_with(&self, quantum: u32, window: u64, warm: u32) -> bool {
        (self.quantum, self.window, self.warm) == (quantum, window, warm)
    }

    /// Take in what `other` holds, so that this profile holds what
    /// both held.
    ///
    /// Refused, with nothing changed: a profile of another module, and
    /// one whose buckets were counted with other values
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
    /// A function only one of the two holds is kept as it is. For a
    /// function both hold, the bucket is the higher of the two
    /// ([`Bucket::Reached`] below every count), `started` is set when
    /// either's is, and a site only one holds is kept. For a site both
    /// hold:
    ///
    /// - **operands** and a **method**'s receiver join by set;
    /// - a **field** keeps the shapes of both, at most
    ///   [`MAX_SHAPES`]: when the two hold more between them, the
    ///   first in ascending order stay and the mark is set, as a third
    ///   shape sets it in a run;
    /// - a **call** keeps the callee both saw; two different callees
    ///   keep the one of the lower index and set the mark, as a second
    ///   callee sets it in a run; a side that saw no function of the
    ///   program takes the other's;
    /// - a mark that either has set stays set;
    /// - **two kinds at one pc** cannot come from one module, where a
    ///   pc is one instruction. The site of the lower kind number
    ///   stays, so the result is still the same either way round.
    ///
    /// Which shapes and which callee stay is decided by their order
    /// and not by which profile was merged into which, so merging is
    /// commutative, associative and idempotent on the bytes
    /// [`Profile::to_bytes`] writes: two runs that merge in either
    /// order agree (decision 0004, section 8), and merging a profile a
    /// second time changes nothing.
    ///
    /// The functions are left by ascending index, and the sites of a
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
