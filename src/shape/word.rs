// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! The word of a map that says its shape, and by two bits above that whether it has none
//! and whether its values lie elsewhere than in its own block.
//!
//! Machine code holds the whole word to a shape it knows, and asks nothing more
//! (`cig_native::block::SHAPE`). Where the two are the same it goes to the values
//! behind the map's head. If the bit were missing from a map whose values have moved, it
//! would read what they left behind there. So the word is a type of its own, whose number
//! nobody outside this file gets at:
//!
//! - **Who asks for the shape gets it without the bits** ([`Word::shape`]).
//! - **That the values moved is said by [`Word::moved`] alone**, and that is called at one
//!   place, where they move (`crate::held`, `Part::moving`). Nothing takes it back while
//!   they lie elsewhere.
//! - **A word is made of the one that was there** ([`Word::with`]), so it says where the
//!   values lie whatever becomes of the map: another shape, none, a table, no key at all.
//!   Only a new block's comes from nothing ([`Word::NEW`]). Where a map gets its next
//!   shape, which every object does that is made, the row is asked where they lie
//!   ([`Word::goes_on_as`]).
//! - **It can't be copied.** Another map's word says where that one's values lie.

use super::{EMPTY, NONE};
use crate::held::write_whole;
use cig_native::block::{ELSEWHERE, SHAPELESS, SHAPE_BITS};

const _: () = assert!(super::MAX_SHAPES <= SHAPE_BITS as usize && NONE == 0);
const _: () = assert!(SHAPE_BITS | ELSEWHERE | SHAPELESS == u32::MAX);
const _: () = assert!(SHAPE_BITS & (ELSEWHERE | SHAPELESS) == 0 && ELSEWHERE & SHAPELESS == 0);

/// See the file.
#[repr(transparent)]
pub struct Word(u32);

impl Word {
    /// A new block's: no key yet, and the values will lie behind the head.
    pub(super) const NEW: Word = Word(EMPTY);

    /// The map's shape, or [`NONE`].
    #[inline(always)]
    pub fn shape(&self) -> u32 {
        self.0 & SHAPE_BITS
    }

    /// Whether the map has this shape, for who keeps the shape of a map it met, and
    /// [`NONE`] as long as it met none. No map has that one: its word says that it has no
    /// shape, and isn't zero.
    #[inline(always)]
    pub fn is(&self, met: u32) -> bool {
        self.0 & !ELSEWHERE == met
    }

    /// Whether the map's values lie elsewhere than in its own block.
    #[inline(always)]
    pub fn is_elsewhere(&self) -> bool {
        self.0 & ELSEWHERE != 0
    }

    /// The word of the same block for this shape, or for none. The values lie where they
    /// lay.
    #[inline(always)]
    pub(super) fn with(&self, shape: u32) -> Word {
        debug_assert!(shape & !SHAPE_BITS == 0);
        let moved = self.0 & ELSEWHERE;
        match shape {
            NONE => Word(moved | SHAPELESS),
            shape => Word(moved | shape),
        }
    }

    /// [`Word::with`] where the word has a shape, and the next one isn't none either.
    /// `behind` says whether the values lie behind the head.
    ///
    /// The word that is there says so too, and isn't asked: a new map's was written a moment
    /// ago. Whoever makes a small map would wait for it to come back, at every one.
    #[inline(always)]
    pub(super) fn goes_on_as(&mut self, shape: u32, behind: bool) {
        debug_assert!(self.shape() != NONE && shape != NONE && shape & !SHAPE_BITS == 0);
        // (The other way round it's no mistake: a block with no room of its own can get
        // memory that begins right behind it. Then the bit goes, and the values are there.)
        debug_assert!(behind || self.is_elsewhere());
        match behind {
            true => self.0 = shape,
            false => write_whole(&mut self.0, shape | ELSEWHERE),
        }
    }

    /// The values lie elsewhere from here on.
    #[inline(always)]
    pub(super) fn moved(&mut self) {
        let word = self.0 | ELSEWHERE;
        write_whole(&mut self.0, word);
    }
}
