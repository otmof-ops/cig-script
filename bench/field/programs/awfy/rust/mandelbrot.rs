// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: BSD-3-Clause
//
// Mandelbrot, from Are We Fast Yet, in Rust.
//
// Ported from benchmarks/Java/src/Mandelbrot.java of https://github.com/smarr/are-we-fast-yet at commit
// 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream license: the revised BSD license below. This file is
// changed from those sources: it is a port to another language.
//
// The notices of those sources follow as they stand there, each under the files that carry it.
//
// In Mandelbrot.java:
//
// This benchmark has been modified based on the SOM benchmark.
//
// Copyright (C) 2004-2013 Brent Fulgham
//
// All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//
//   * Redistributions of source code must retain the above copyright notice,
//     this list of conditions and the following disclaimer.
//
//   * Redistributions in binary form must reproduce the above copyright notice,
//     this list of conditions and the following disclaimer in the documentation
//     and/or other materials provided with the distribution.
//
//   * Neither the name of "The Computer Language Benchmarks Game" nor the name
//     of "The Computer Language Shootout Benchmarks" nor the names of its
//     contributors may be used to endorse or promote products derived from this
//     software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE LIABLE
// FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
// DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
// SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
// CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
// OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
// OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

use crate::benchmark::{Benchmark, Outcome};

pub struct Mandelbrot;

impl Mandelbrot {
    pub fn new() -> Mandelbrot {
        Mandelbrot
    }

    fn verify(&self, result: i32, inner_iterations: i32) -> bool {
        match inner_iterations {
            1 => result == 128,
            30 => result == 13243,
            50 => result == 37233,
            80 => result == 84972,
            130 => result == 232154,
            220 => result == 639352,
            370 => result == 1785368,
            500 => result == 3233055,
            600 => result == 4605659,
            750 => result == 7201862,
            1000 => result == 12761391,
            1700 => result == 36933170,
            2800 => result == 99817673,
            _ => {
                println!("No verification result for {} found", inner_iterations);
                println!("Result is: {}", result);
                false
            }
        }
    }

    fn mandelbrot(&self, size: i32) -> i32 {
        let mut sum = 0;
        let mut byte_acc = 0;
        let mut bit_num = 0;

        let mut y = 0;

        while y < size {
            let ci = (2.0 * y as f64 / size as f64) - 1.0;
            let mut x = 0;

            while x < size {
                let mut zrzr = 0.0;
                let mut zi = 0.0;
                let mut zizi = 0.0;
                let cr = (2.0 * x as f64 / size as f64) - 1.5;

                let mut z = 0;
                let mut not_done = true;
                let mut escape = 0;
                while not_done && z < 50 {
                    let zr = zrzr - zizi + cr;
                    zi = 2.0 * zr * zi + ci;

                    // preserve recalculation
                    zrzr = zr * zr;
                    zizi = zi * zi;

                    if zrzr + zizi > 4.0 {
                        not_done = false;
                        escape = 1;
                    }
                    z += 1;
                }

                byte_acc = (byte_acc << 1) + escape;
                bit_num += 1;

                // Code is very similar for these cases, but using separate blocks
                // ensures we skip the shifting when it's unnecessary, which is most cases.
                if bit_num == 8 {
                    sum += byte_acc;
                    byte_acc = 0;
                    bit_num = 0;
                } else if x == size - 1 {
                    byte_acc <<= 8 - bit_num;
                    sum += byte_acc;
                    byte_acc = 0;
                    bit_num = 0;
                }
                x += 1;
            }
            y += 1;
        }

        sum
    }
}

impl Benchmark for Mandelbrot {
    fn inner_benchmark_loop(&mut self, inner_iterations: i32) -> bool {
        self.verify(self.mandelbrot(inner_iterations), inner_iterations)
    }

    fn benchmark(&mut self) -> Outcome {
        panic!("Should never be reached");
    }

    fn verify_result(&mut self, _result: Outcome) -> bool {
        panic!("Should never be reached");
    }
}
