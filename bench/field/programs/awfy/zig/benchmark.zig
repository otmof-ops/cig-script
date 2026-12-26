// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: MIT
//
// The Benchmark class, from Are We Fast Yet, in Zig.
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

const std = @import("std");

/// What a program's `benchmark` gives back and its `verifyResult` is handed: the suite's `Object`.
pub const Result = union(enum) {
    int: i32,
    boolean: bool,
    object: *anyopaque,
};

/// The suite's abstract class Benchmark, as Zig writes an interface: a pointer and a table of functions.
/// `init` makes the table for a type. A type that has no `innerBenchmarkLoop` of its own gets the suite's
/// loop, which calls its `benchmark` and `verifyResult` through the table; a type that has one need not
/// have the other two, and they then stop the program, as the suite's do.
pub const Benchmark = struct {
    ptr: *anyopaque,
    vtable: *const VTable,

    pub const VTable = struct {
        benchmark: *const fn (ptr: *anyopaque) Result,
        verifyResult: *const fn (ptr: *anyopaque, result: Result) bool,
        innerBenchmarkLoop: *const fn (ptr: *anyopaque, inner_iterations: i32) bool,
        deinit: *const fn (ptr: *anyopaque) void,
        /// True where the type has an inner loop of its own, so `benchmark` cannot be asked.
        own_loop: bool,
    };

    pub fn init(comptime T: type, ptr: *T) Benchmark {
        const gen = struct {
            fn callBenchmark(p: *anyopaque) Result {
                const self: *T = @ptrCast(@alignCast(p));
                if (@hasDecl(T, "benchmark")) return self.benchmark();
                @panic("Should never be reached");
            }

            fn callVerifyResult(p: *anyopaque, result: Result) bool {
                const self: *T = @ptrCast(@alignCast(p));
                if (@hasDecl(T, "verifyResult")) return self.verifyResult(result);
                @panic("Should never be reached");
            }

            fn callInnerBenchmarkLoop(p: *anyopaque, inner_iterations: i32) bool {
                const self: *T = @ptrCast(@alignCast(p));
                if (@hasDecl(T, "innerBenchmarkLoop")) return self.innerBenchmarkLoop(inner_iterations);
                const bench: Benchmark = .{ .ptr = p, .vtable = &vtable };
                var i: i32 = 0;
                while (i < inner_iterations) : (i += 1) {
                    if (!bench.verifyResult(bench.benchmark())) return false;
                }
                return true;
            }

            fn callDeinit(p: *anyopaque) void {
                const self: *T = @ptrCast(@alignCast(p));
                if (@hasDecl(T, "deinit")) self.deinit();
            }

            const vtable: VTable = .{
                .benchmark = callBenchmark,
                .verifyResult = callVerifyResult,
                .innerBenchmarkLoop = callInnerBenchmarkLoop,
                .deinit = callDeinit,
                .own_loop = @hasDecl(T, "innerBenchmarkLoop"),
            };
        };
        return .{ .ptr = ptr, .vtable = &gen.vtable };
    }

    pub fn benchmark(self: Benchmark) Result {
        return self.vtable.benchmark(self.ptr);
    }

    pub fn verifyResult(self: Benchmark, result: Result) bool {
        return self.vtable.verifyResult(self.ptr, result);
    }

    pub fn innerBenchmarkLoop(self: Benchmark, inner_iterations: i32) bool {
        return self.vtable.innerBenchmarkLoop(self.ptr, inner_iterations);
    }

    pub fn deinit(self: Benchmark) void {
        self.vtable.deinit(self.ptr);
    }
};
