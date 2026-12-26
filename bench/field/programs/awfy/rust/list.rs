// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: MIT
//
// List, from Are We Fast Yet, in Rust.
//
// Ported from benchmarks/Java/src/List.java of https://github.com/smarr/are-we-fast-yet at commit
// 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream license: MIT. This file is changed from those sources: it
// is a port to another language.
//
// The notices of those sources follow as they stand there, each under the files that carry it.
//
// In List.java:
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

// A list owns its elements, each the next. `tak` hands lists on without changing them, so it takes and
// gives back borrowed elements: nothing is counted or copied on the way.
struct Element {
    val: i32,
    next: Option<Box<Element>>,
}

impl Element {
    fn sum(&self) -> i32 {
        match &self.next {
            None => self.val,
            Some(next) => self.val + next.sum(),
        }
    }

    fn length(&self) -> i32 {
        match &self.next {
            None => 1,
            Some(next) => 1 + next.length(),
        }
    }

    fn get_next(&self) -> Option<&Element> {
        self.next.as_deref()
    }
}

pub struct List {
    tak_count: i32,
}

impl List {
    pub fn new() -> List {
        List { tak_count: 0 }
    }

    fn make_list(&self, length: i32) -> Option<Box<Element>> {
        if length == 0 {
            None
        } else {
            Some(Box::new(Element {
                val: length,
                next: self.make_list(length - 1),
            }))
        }
    }

    fn is_shorter_than(&self, x: Option<&Element>, y: Option<&Element>) -> bool {
        let mut x_tail = x;
        let mut y_tail = y;

        while let Some(y_link) = y_tail {
            match x_tail {
                None => return true,
                Some(x_link) => {
                    x_tail = x_link.get_next();
                    y_tail = y_link.get_next();
                }
            }
        }
        false
    }

    fn tak<'a>(
        &mut self,
        x: Option<&'a Element>,
        y: Option<&'a Element>,
        z: Option<&'a Element>,
    ) -> Option<&'a Element> {
        self.tak_count += 1;
        if self.is_shorter_than(y, x) {
            let a = self.tak(x.and_then(Element::get_next), y, z);
            let b = self.tak(y.and_then(Element::get_next), z, x);
            let c = self.tak(z.and_then(Element::get_next), x, y);
            self.tak(a, b, c)
        } else {
            z
        }
    }
}

impl Benchmark for List {
    fn benchmark(&mut self) -> Outcome {
        self.tak_count = 0;
        let x = self.make_list(15);
        let y = self.make_list(10);
        let z = self.make_list(6);
        let result = self
            .tak(x.as_deref(), y.as_deref(), z.as_deref())
            .expect("a list");
        Box::new(result.length() + result.sum())
    }

    fn verify_result(&mut self, result: Outcome) -> bool {
        65 == int_of(&result) && 2809 == self.tak_count
    }
}
