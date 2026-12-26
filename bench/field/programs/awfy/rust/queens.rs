// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: MIT
//
// Queens, from Are We Fast Yet, in Rust.
//
// Ported from benchmarks/Java/src/Queens.java of https://github.com/smarr/are-we-fast-yet at commit
// 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream license: MIT. This file is changed from those sources: it
// is a port to another language.
//
// The notices of those sources follow as they stand there, each under the files that carry it.
//
// In Queens.java:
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

use crate::benchmark::{bool_of, Benchmark, Outcome};

pub struct Queens {
    free_maxs: Vec<bool>,
    free_rows: Vec<bool>,
    free_mins: Vec<bool>,
    queen_rows: Vec<i32>,
    count: i32,
    checksum: i32,
}

impl Queens {
    pub fn new() -> Queens {
        Queens {
            free_maxs: Vec::new(),
            free_rows: Vec::new(),
            free_mins: Vec::new(),
            queen_rows: Vec::new(),
            count: 0,
            checksum: 0,
        }
    }

    fn queens(&mut self) -> bool {
        self.free_rows = vec![true; 8];
        self.free_maxs = vec![true; 16];
        self.free_mins = vec![true; 16];
        self.queen_rows = vec![-1; 8];

        let result = self.place_queen(0);
        self.checksum =
            ((((self.checksum * 31) + self.queen_rows[0]) * 31) + self.queen_rows[7]) & 65535;
        result
    }

    fn place_queen(&mut self, c: usize) -> bool {
        self.count += 1;
        for r in 0..8 {
            if self.get_row_column(r, c) {
                self.queen_rows[r] = c as i32;
                self.set_row_column(r, c, false);

                if c == 7 {
                    return true;
                }

                if self.place_queen(c + 1) {
                    return true;
                }
                self.set_row_column(r, c, true);
            }
        }
        false
    }

    fn get_row_column(&self, r: usize, c: usize) -> bool {
        self.free_rows[r] && self.free_maxs[c + r] && self.free_mins[c + 7 - r]
    }

    fn set_row_column(&mut self, r: usize, c: usize, v: bool) {
        self.free_rows[r] = v;
        self.free_maxs[c + r] = v;
        self.free_mins[c + 7 - r] = v;
    }
}

impl Benchmark for Queens {
    fn benchmark(&mut self) -> Outcome {
        self.count = 0;
        self.checksum = 0;
        let mut result = true;
        for _ in 0..10 {
            result = result && self.queens();
        }
        Box::new(result)
    }

    fn verify_result(&mut self, result: Outcome) -> bool {
        bool_of(&result) && 1130 == self.count && 20884 == self.checksum
    }
}
