// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: BSD-3-Clause
//
// Mandelbrot, from Are We Fast Yet, in Zig.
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

const std = @import("std");

pub const Mandelbrot = struct {
    pub fn innerBenchmarkLoop(self: *Mandelbrot, inner_iterations: i32) bool {
        return self.verify(self.mandelbrot(inner_iterations), inner_iterations);
    }

    fn verify(self: *Mandelbrot, result: i32, inner_iterations: i32) bool {
        _ = self;
        return switch (inner_iterations) {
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
            else => blk: {
                std.debug.print("No verification result for {d} found\nResult is: {d}\n", .{ inner_iterations, result });
                break :blk false;
            },
        };
    }

    fn mandelbrot(self: *Mandelbrot, size: i32) i32 {
        _ = self;
        const width: f64 = @floatFromInt(size);
        var sum: i32 = 0;
        var byte_acc: i32 = 0;
        var bit_num: u5 = 0;

        var y: i32 = 0;

        while (y < size) {
            const ci = (2.0 * @as(f64, @floatFromInt(y)) / width) - 1.0;
            var x: i32 = 0;

            while (x < size) {
                var zrzr: f64 = 0.0;
                var zi: f64 = 0.0;
                var zizi: f64 = 0.0;
                const cr = (2.0 * @as(f64, @floatFromInt(x)) / width) - 1.5;

                var z: i32 = 0;
                var not_done = true;
                var escape: i32 = 0;
                while (not_done and z < 50) {
                    const zr = zrzr - zizi + cr;
                    zi = 2.0 * zr * zi + ci;

                    // preserve recalculation
                    zrzr = zr * zr;
                    zizi = zi * zi;

                    if (zrzr + zizi > 4.0) {
                        not_done = false;
                        escape = 1;
                    }
                    z += 1;
                }

                byte_acc = (byte_acc << 1) + escape;
                bit_num += 1;

                // Code is very similar for these cases, but using separate blocks
                // ensures we skip the shifting when it's unnecessary, which is most cases.
                if (bit_num == 8) {
                    sum += byte_acc;
                    byte_acc = 0;
                    bit_num = 0;
                } else if (x == size - 1) {
                    byte_acc <<= (8 - bit_num);
                    sum += byte_acc;
                    byte_acc = 0;
                    bit_num = 0;
                }
                x += 1;
            }
            y += 1;
        }

        return sum;
    }
};
