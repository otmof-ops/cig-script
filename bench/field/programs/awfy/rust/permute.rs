// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: MIT
//
// Permute, from Are We Fast Yet, in Rust.
//
// Ported from benchmarks/Java/src/Permute.java of https://github.com/smarr/are-we-fast-yet at commit
// 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream license: MIT. This file is changed from those sources: it
// is a port to another language.
//
// The notices of those sources follow as they stand there, each under the files that carry it.
//
// In Permute.java:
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

pub struct Permute {
    count: i32,
    checksum: i32,
    v: Vec<i32>,
}

impl Permute {
    pub fn new() -> Permute {
        Permute {
            count: 0,
            checksum: 0,
            v: Vec::new(),
        }
    }

    fn permute(&mut self, n: usize) {
        self.count += 1;
        if n != 1 {
            self.permute(n - 1);
            for i in (0..n - 1).rev() {
                self.swap(n - 1, i);
                self.permute(n - 1);
                self.swap(n - 1, i);
            }
        } else {
            self.checksum = ((self.checksum * 31) + self.v[0]) & 65535;
        }
    }

    fn swap(&mut self, i: usize, j: usize) {
        let tmp = self.v[i];
        self.v[i] = self.v[j];
        self.v[j] = tmp;
    }
}

impl Benchmark for Permute {
    fn benchmark(&mut self) -> Outcome {
        self.count = 0;
        self.checksum = 0;
        self.v = vec![0, 1, 2, 3, 4, 5, 6];
        self.permute(7);
        Box::new(self.checksum)
    }

    fn verify_result(&mut self, result: Outcome) -> bool {
        int_of(&result) == 720 && self.count == 8660
    }
}
