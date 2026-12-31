// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! A text that is being written, with bytes behind it that are nobody's yet.
//!
//! Nearly all that goes into a JSON text is short: a key, a number, a word. To put such a piece
//! behind a `Vec` asks for room, copies as many bytes as it has, which is a call of `memcpy`, and
//! says the new length. Here the bytes behind the text are there already. So a piece is written as
//! so many bytes at once, however many of them it has, with one look for room, and only the place
//! where the text ends says how many they were ([`Out::room`], [`Out::wrote`]).

/// So many bytes at the most are made ready beyond those that are asked for. A long text has no
/// more than that behind it, whatever room its buffer has.
const READY: usize = 1 << 16;

pub(super) struct Out<'a> {
    bytes: &'a mut Vec<u8>,
    /// So many of them are the text.
    end: usize,
}

impl<'a> Out<'a> {
    /// What is written goes behind what `bytes` has.
    pub(super) fn behind(bytes: &'a mut Vec<u8>) -> Out<'a> {
        let end = bytes.len();
        Out { bytes, end }
    }

    /// How long the text is, with what stood there before.
    #[inline(always)]
    pub(super) fn len(&self) -> usize {
        self.end
    }

    /// The next `N` bytes, to be written to. None of them is part of the text before somebody says
    /// so ([`Out::wrote`]).
    #[inline(always)]
    pub(super) fn room<const N: usize>(&mut self) -> &mut [u8; N] {
        self.next(N)
            .first_chunk_mut()
            .unwrap_or_else(|| unreachable!("there is room for {N} bytes"))
    }

    /// So many of the next bytes are the text's.
    #[inline(always)]
    pub(super) fn wrote(&mut self, many: usize) {
        self.end += many;
        debug_assert!(self.end <= self.bytes.len());
    }

    #[inline(always)]
    pub(super) fn push(&mut self, byte: u8) {
        *self.room() = [byte];
        self.wrote(1);
    }

    /// The bytes that are ready behind the text, however many those are. As in [`Out::room`],
    /// none is part of the text yet.
    #[inline(always)]
    pub(super) fn rest(&mut self) -> &mut [u8] {
        self.bytes.get_mut(self.end..).unwrap_or_default()
    }

    /// The last `many` bytes of the text aren't part of it any more. They still stand there.
    #[inline(always)]
    pub(super) fn back(&mut self, many: usize) {
        debug_assert!(many <= self.end);
        self.end = self.end.saturating_sub(many);
    }

    /// So many blanks.
    pub(super) fn blanks(&mut self, many: usize) {
        self.next(many).fill(b' ');
        self.wrote(many);
    }

    /// The next `many` bytes.
    #[inline(always)]
    fn next(&mut self, many: usize) -> &mut [u8] {
        let to = self.end + many;
        if to > self.bytes.len() {
            self.more(to);
        }
        &mut self.bytes[self.end..to]
    }

    /// There are bytes up to `to`, and some beyond.
    #[cold]
    #[inline(never)]
    fn more(&mut self, to: usize) {
        let beyond = self.bytes.len().clamp(64, READY);
        self.bytes.resize(to + beyond, 0);
    }
}

/// What is nobody's goes with whoever wrote, whether the text is whole or not.
impl Drop for Out<'_> {
    fn drop(&mut self) {
        self.bytes.truncate(self.end);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_was_written_is_the_text() {
        for before in ["", "before"] {
            let mut bytes = before.as_bytes().to_vec();
            let mut want = before.to_string();
            let mut out = Out::behind(&mut bytes);
            for n in 0..3_000_usize {
                let piece = format!("{n},");
                *out.room() = [b'x'; 24];
                out.room::<8>()[..piece.len()].copy_from_slice(piece.as_bytes());
                out.wrote(piece.len());
                want.push_str(&piece);
                match n % 500 {
                    0 => out.push(b'!'),
                    1 => out.blanks(n),
                    _ => continue,
                }
                want += &match n % 500 {
                    0 => "!".to_string(),
                    _ => " ".repeat(n),
                };
            }
            // A piece that is longer than what is made ready at a time.
            out.blanks(3 * READY);
            want += &" ".repeat(3 * READY);
            // However long it gets, there isn't much behind it.
            assert!(out.bytes.len() - out.end <= READY + 24);
            drop(out);
            assert_eq!(String::from_utf8(bytes).expect("a text"), want);
        }
    }
}
