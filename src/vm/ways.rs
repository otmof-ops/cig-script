// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Where a field lies in maps of the shapes its instruction met before.
//!
//! A field instruction has a cell of its own, with the shape of the last map it
//! found its field in and where the field lay there. In a loop over things of
//! two kinds the shape is another one in every turn, and the field was looked
//! for by its name each time. So what a cell held is not lost when it is
//! written over: it goes into a table that every instruction of the program
//! shares, in a row that the instruction and the shape choose. A row belongs to
//! whoever wrote it last, and says to whom.
//!
//! Native code reads the table too, by itself ([`cig_native::Context::ways`]):
//! that is a dozen machine instructions, where asking the runtime takes some
//! three hundred.

use std::cell::{Cell, OnceCell};
use std::sync::atomic::AtomicU64;

use cig_native::layout::{way_at, FIELD_OFFSET, WAYS, WAY_SIZE};

use crate::shape;

/// A row: which instruction it is of, by where its cell lies, and what that
/// cell would hold.
#[repr(C)]
struct Row {
    site: Cell<u64>,
    cell: Cell<u64>,
}

const _: () = {
    assert!(std::mem::size_of::<Row>() == WAY_SIZE);
    assert!(std::mem::offset_of!(Row, site) == cig_native::layout::WAY_SITE);
    assert!(std::mem::offset_of!(Row, cell) == cig_native::layout::WAY_CELL);
};

/// The table native code reads while the program has none: no row is anyone's.
static NOBODYS: [AtomicU64; WAYS * 2] = [const { AtomicU64::new(0) }; WAYS * 2];

/// A program's table. It is made when an instruction first meets a second
/// shape, which most programs' never do.
#[derive(Default)]
pub(super) struct Ways {
    rows: OnceCell<Box<[Row]>>,
}

impl Ways {
    /// Where the rows lie, for native code.
    pub(super) fn start(&self) -> *const u64 {
        match self.rows.get() {
            Some(rows) => rows.as_ptr().cast(),
            None => NOBODYS.as_ptr().cast(),
        }
    }

    /// Where the instruction whose cell is `site` found its field in a map of
    /// `shape`, by its place in the row of such a map.
    #[inline]
    pub(super) fn place(&self, site: &Cell<u64>, shape: u32) -> Option<usize> {
        let row = self.row(self.rows.get()?, site, shape)?;
        let cell = row.cell.get();
        let is_it = row.site.get() == of(site) && (cell >> 32) as u32 == shape;
        (is_it && shape != shape::NONE).then(|| place_in(cell))
    }

    /// The shape that a map of `shape` has when it gets the field that the instruction whose
    /// cell is `site` writes, if that is known from another such map.
    #[inline]
    pub(super) fn becomes(&self, site: &Cell<u64>, shape: u32) -> Option<u32> {
        let row = self.row(self.rows.get()?, site, shape)?;
        let cell = row.cell.get();
        let is_it = row.site.get() == of(site) && u32::from(cell as u16) == shape;
        (is_it && shape != shape::NONE).then_some((cell >> 32) as u32)
    }

    /// Keep what the cell `site` holds, which is about to be written over: for maps of its
    /// shape, and for those of the shape that they had before they got the field.
    pub(super) fn keep(&self, site: &Cell<u64>) {
        let cell = site.get();
        let (shape, from) = ((cell >> 32) as u32, u32::from(cell as u16));
        if shape == shape::NONE {
            return;
        }
        let empty = || Row {
            site: Cell::new(0),
            cell: Cell::new(0),
        };
        let rows = (self.rows).get_or_init(|| (0..WAYS).map(|_| empty()).collect());
        for shape in [shape, from] {
            if let Some(row) = self.row(rows, site, shape).filter(|_| shape != shape::NONE) {
                row.site.set(of(site));
                row.cell.set(cell);
            }
        }
    }

    fn row<'r>(&self, rows: &'r [Row], site: &Cell<u64>, shape: u32) -> Option<&'r Row> {
        rows.get(way_at(shape, of(site)) / WAY_SIZE)
    }
}

/// Which of a map's fields a cell is about, counted from its first.
#[inline(always)]
pub(super) fn place_in(cell: u64) -> usize {
    usize::from((cell >> (8 * FIELD_OFFSET)) as u16) / shape::STEP
}

/// Which instruction a cell is of: no two cells of a program lie at one address
/// while it is there, and its table goes with it.
fn of(site: &Cell<u64>) -> u64 {
    std::ptr::from_ref(site) as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    use cig_native::layout::field_cell;

    /// What a cell holds that found its field at `place` in a map of `shape`.
    fn at(shape: u32, place: usize) -> u64 {
        field_cell(shape, (place * shape::STEP) as u16, 0)
    }

    #[test]
    fn a_cell_that_is_written_over_is_found_by_its_shape() {
        let ways = Ways::default();
        let sites = [const { Cell::new(0u64) }; 3];
        // Nothing is anyone's yet, and native code has a table to look into.
        assert_eq!(ways.place(&sites[0], 7), None);
        assert_eq!(ways.start(), NOBODYS.as_ptr().cast());
        // A cell that never held anything leaves nothing behind.
        ways.keep(&sites[0]);
        assert!(ways.rows.get().is_none());
        for (i, site) in sites.iter().enumerate() {
            for shape in 1..=4 {
                site.set(at(shape, i));
                ways.keep(site);
            }
        }
        assert_ne!(ways.start(), NOBODYS.as_ptr().cast());
        for (i, site) in sites.iter().enumerate() {
            for shape in 1..=4 {
                assert_eq!(ways.place(site, shape), Some(i), "{shape}");
            }
            assert_eq!(ways.place(site, 5), None);
            assert_eq!(ways.place(site, shape::NONE), None, "no shape at all");
        }
    }

    /// A place that writes a field knows of each map without it which shape that has afterwards.
    #[test]
    fn a_cell_that_is_written_over_is_found_by_the_shape_before_it() {
        let ways = Ways::default();
        let (site, other) = (Cell::new(0u64), Cell::new(0u64));
        assert_eq!(ways.becomes(&site, 7), None);
        for (from, to, place) in [(7, 20, 1), (8, 21, 2), (9, 22, 0)] {
            site.set(field_cell(to, (place * shape::STEP) as u16, from as u16));
            ways.keep(&site);
        }
        for (from, to, place) in [(7, 20, 1), (8, 21, 2), (9, 22, 0)] {
            assert_eq!(ways.becomes(&site, from), Some(to));
            assert_eq!(ways.place(&site, to), Some(place));
            // Neither is taken for the other, nor for another place's.
            assert_eq!(
                (ways.becomes(&site, to), ways.place(&site, from)),
                (None, None)
            );
            assert_eq!(ways.becomes(&other, from), None);
        }
        // One that isn't the last key has no shape before it, and no map has no shape.
        other.set(at(30, 0));
        ways.keep(&other);
        assert_eq!(ways.place(&other, 30), Some(0));
        for shape in [30, shape::NONE] {
            assert_eq!(ways.becomes(&other, shape), None);
        }
    }

    /// Two instructions whose cells lie as far apart as the table is long have
    /// one row for one shape: it is never taken for the other's.
    #[test]
    fn a_row_says_whose_it_is() {
        let ways = Ways::default();
        let sites: Vec<Cell<u64>> = (0..=WAYS).map(|_| Cell::new(0)).collect();
        let (near, far) = (&sites[0], &sites[WAYS]);
        assert_eq!(way_at(7, of(near)), way_at(7, of(far)), "one row");
        near.set(at(7, 1));
        ways.keep(near);
        assert_eq!(ways.place(near, 7), Some(1));
        assert_eq!(ways.place(far, 7), None);
        far.set(at(7, 2));
        ways.keep(far);
        assert_eq!(ways.place(near, 7), None);
        assert_eq!(ways.place(far, 7), Some(2));
    }

    /// Two that choose one row take it from each other: neither finds the
    /// other's.
    #[test]
    fn a_row_is_the_last_ones_that_wrote_it() {
        let ways = Ways::default();
        let site = Cell::new(0);
        let row = |shape| way_at(shape, of(&site));
        let other = (2..).find(|shape| row(*shape) == row(1)).expect("another");
        site.set(at(1, 0));
        ways.keep(&site);
        site.set(at(other, 1));
        ways.keep(&site);
        assert_eq!(ways.place(&site, 1), None);
        assert_eq!(ways.place(&site, other), Some(1));
    }

    /// What a loop over a few kinds of things needs has rows of its own.
    #[test]
    fn a_functions_instructions_and_a_few_shapes_choose_different_rows() {
        let cells = vec![0u64; 64];
        let sites = (0..64).map(|pc| cells.as_ptr() as u64 + 8 * pc);
        let pairs = sites.flat_map(|site| (1..=4).map(move |shape| (shape, site)));
        let mut rows: Vec<usize> = pairs.map(|(shape, site)| way_at(shape, site)).collect();
        assert!(rows
            .iter()
            .all(|at| at % WAY_SIZE == 0 && at / WAY_SIZE < WAYS));
        rows.sort_unstable();
        rows.dedup();
        assert_eq!(rows.len(), 256, "a row for each pair");
    }
}
