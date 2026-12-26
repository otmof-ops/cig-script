// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: MIT
//
// Permute, from Are We Fast Yet, in Zig.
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

const memory = @import("memory.zig");
const Result = @import("benchmark.zig").Result;

pub const Permute = struct {
    count: i32 = 0,
    checksum: i32 = 0,
    v: []i32 = &.{},

    pub fn benchmark(self: *Permute) Result {
        self.count = 0;
        self.checksum = 0;
        self.v = memory.alloc(i32, 7);
        for (self.v, 0..) |*slot, i| slot.* = @intCast(i);
        self.permute(7);
        memory.free(self.v);
        return .{ .int = self.checksum };
    }

    fn permute(self: *Permute, n: usize) void {
        self.count += 1;
        if (n != 1) {
            self.permute(n - 1);
            var i = n - 1;
            while (i > 0) {
                i -= 1;
                self.swap(n - 1, i);
                self.permute(n - 1);
                self.swap(n - 1, i);
            }
        } else {
            self.checksum = ((self.checksum * 31) + self.v[0]) & 65535;
        }
    }

    fn swap(self: *Permute, i: usize, j: usize) void {
        const tmp = self.v[i];
        self.v[i] = self.v[j];
        self.v[j] = tmp;
    }

    pub fn verifyResult(self: *Permute, result: Result) bool {
        return result.int == 720 and self.count == 8660;
    }
};
