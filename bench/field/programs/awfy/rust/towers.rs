// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: MIT
//
// Towers, from Are We Fast Yet, in Rust.
//
// Ported from benchmarks/Java/src/Towers.java of https://github.com/smarr/are-we-fast-yet at commit
// 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream license: MIT. This file is changed from those sources: it
// is a port to another language.
//
// The notices of those sources follow as they stand there, each under the files that carry it.
//
// In Towers.java:
//
// This code is based on the SOM class library.
//
// Copyright (c) 2001-2016 see AUTHORS.md file
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the 'Software'), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in
// all copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED 'AS IS', WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
// THE SOFTWARE.

use crate::benchmark::{int_of, Benchmark, Outcome};

struct TowersDisk {
    size: i32,
    next: Option<Box<TowersDisk>>,
}

impl TowersDisk {
    fn new(size: i32) -> Box<TowersDisk> {
        Box::new(TowersDisk { size, next: None })
    }

    fn pile_size(&self) -> i32 {
        match &self.next {
            None => 1,
            Some(next) => 1 + next.pile_size(),
        }
    }
}

// A pile owns its top disk, and a disk the one below it.
pub struct Towers {
    piles: Vec<Option<Box<TowersDisk>>>,
    moves_done: i32,
}

impl Towers {
    pub fn new() -> Towers {
        Towers {
            piles: Vec::new(),
            moves_done: 0,
        }
    }

    fn push_disk(&mut self, mut disk: Box<TowersDisk>, pile: usize) {
        let top = self.piles[pile].take();
        if let Some(top) = &top {
            if disk.size >= top.size {
                panic!("Cannot put a big disk on a smaller one");
            }
        }

        disk.next = top;
        self.piles[pile] = Some(disk);
    }

    fn pop_disk_from(&mut self, pile: usize) -> Box<TowersDisk> {
        let mut top = match self.piles[pile].take() {
            Some(top) => top,
            None => panic!("Attempting to remove a disk from an empty pile"),
        };

        self.piles[pile] = top.next.take();
        top
    }

    fn move_top_disk(&mut self, from_pile: usize, to_pile: usize) {
        let disk = self.pop_disk_from(from_pile);
        self.push_disk(disk, to_pile);
        self.moves_done += 1;
    }

    fn build_tower_at(&mut self, pile: usize, disks: i32) {
        for i in (1..=disks).rev() {
            self.push_disk(TowersDisk::new(i), pile);
        }
    }

    fn move_disks(&mut self, disks: i32, from_pile: usize, to_pile: usize) {
        if disks == 1 {
            self.move_top_disk(from_pile, to_pile);
        } else {
            let other_pile = (3 - from_pile) - to_pile;
            self.move_disks(disks - 1, from_pile, other_pile);
            self.move_top_disk(from_pile, to_pile);
            self.move_disks(disks - 1, other_pile, to_pile);
        }
    }
}

impl Benchmark for Towers {
    fn benchmark(&mut self) -> Outcome {
        self.piles = vec![None, None, None];
        self.build_tower_at(0, 13);
        self.moves_done = 0;
        self.move_disks(13, 0, 1);
        Box::new(self.moves_done)
    }

    fn verify_result(&mut self, result: Outcome) -> bool {
        int_of(&result) == 8191
            && self.piles[0].is_none()
            && match &self.piles[1] {
                Some(disk) => disk.pile_size() == 13,
                None => false,
            }
            && self.piles[2].is_none()
    }
}
