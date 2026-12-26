// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: MIT
//
// Storage, from Are We Fast Yet, in Rust.
//
// Ported from benchmarks/Java/src/Storage.java of https://github.com/smarr/are-we-fast-yet at commit
// 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream license: MIT. This file is changed from those sources: it
// is a port to another language.
//
// The notices of those sources follow as they stand there, each under the files that carry it.
//
// In Storage.java:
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
use crate::som::Random;

// The suite's tree is of arrays that hold arrays (`Object[]`). Here an array's slot is the array below it,
// or nothing in a leaf: one allocation an array, as in the suite.
struct Tree(Box<[Option<Tree>]>);

pub struct Storage {
    count: i32,
    leaf_sum: usize,
}

impl Storage {
    pub fn new() -> Storage {
        Storage {
            count: 0,
            leaf_sum: 0,
        }
    }

    fn build_tree_depth(&mut self, depth: i32, random: &mut Random) -> Tree {
        self.count += 1;
        if depth == 1 {
            let leaf: Box<[Option<Tree>]> = (0..(random.next() % 10 + 1)).map(|_| None).collect();
            self.leaf_sum += leaf.len();
            Tree(leaf)
        } else {
            let mut arr: Box<[Option<Tree>]> = (0..4).map(|_| None).collect();
            for slot in arr.iter_mut() {
                *slot = Some(self.build_tree_depth(depth - 1, random));
            }
            Tree(arr)
        }
    }
}

impl Benchmark for Storage {
    fn benchmark(&mut self) -> Outcome {
        let mut random = Random::new();
        self.count = 0;
        self.leaf_sum = 0;
        self.build_tree_depth(7, &mut random);
        Box::new(self.leaf_sum as i32)
    }

    fn verify_result(&mut self, result: Outcome) -> bool {
        int_of(&result) == 22420 && self.count == 5461
    }
}
