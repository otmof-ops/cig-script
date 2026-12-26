// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: MIT
//
// The Benchmark class, from Are We Fast Yet, in Rust.
//
// Ported from benchmarks/Java/src/Benchmark.java of https://github.com/smarr/are-we-fast-yet at commit
// 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream license: MIT. This file is changed from those sources: it
// is a port to another language.
//
// The notices of those sources follow as they stand there, each under the files that carry it.
//
// In Benchmark.java:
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

use std::any::Any;

/// What a program's `benchmark` gives back and its `verify_result` is handed: the suite's `Object`.
pub type Outcome = Box<dyn Any>;

pub fn int_of(result: &Outcome) -> i32 {
    *result.downcast_ref::<i32>().expect("a whole number")
}

pub fn bool_of(result: &Outcome) -> bool {
    *result.downcast_ref::<bool>().expect("a truth value")
}

/// The suite's abstract class Benchmark: a trait whose inner loop a program may write again.
pub trait Benchmark {
    fn benchmark(&mut self) -> Outcome;

    fn verify_result(&mut self, result: Outcome) -> bool;

    fn inner_benchmark_loop(&mut self, inner_iterations: i32) -> bool {
        for _ in 0..inner_iterations {
            let result = self.benchmark();
            if !self.verify_result(result) {
                return false;
            }
        }
        true
    }
}
