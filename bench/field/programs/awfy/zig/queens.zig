// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: MIT
//
// Queens, from Are We Fast Yet, in Zig.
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

const memory = @import("memory.zig");
const Result = @import("benchmark.zig").Result;

pub const Queens = struct {
    free_maxs: []bool = &.{},
    free_rows: []bool = &.{},
    free_mins: []bool = &.{},
    queen_rows: []i32 = &.{},
    count: i32 = 0,
    checksum: i32 = 0,

    pub fn benchmark(self: *Queens) Result {
        self.count = 0;
        self.checksum = 0;
        var result = true;
        var i: usize = 0;
        while (i < 10) : (i += 1) {
            result = result and self.queens();
        }
        return .{ .boolean = result };
    }

    fn queens(self: *Queens) bool {
        self.free_rows = memory.alloc(bool, 8);
        @memset(self.free_rows, true);
        self.free_maxs = memory.alloc(bool, 16);
        @memset(self.free_maxs, true);
        self.free_mins = memory.alloc(bool, 16);
        @memset(self.free_mins, true);
        self.queen_rows = memory.alloc(i32, 8);
        @memset(self.queen_rows, -1);

        const result = self.placeQueen(0);
        self.checksum = ((((self.checksum * 31) + self.queen_rows[0]) * 31) + self.queen_rows[7]) & 65535;

        memory.free(self.free_rows);
        memory.free(self.free_maxs);
        memory.free(self.free_mins);
        memory.free(self.queen_rows);
        return result;
    }

    fn placeQueen(self: *Queens, c: usize) bool {
        self.count += 1;
        var r: usize = 0;
        while (r < 8) : (r += 1) {
            if (self.getRowColumn(r, c)) {
                self.queen_rows[r] = @intCast(c);
                self.setRowColumn(r, c, false);

                if (c == 7) return true;

                if (self.placeQueen(c + 1)) return true;
                self.setRowColumn(r, c, true);
            }
        }
        return false;
    }

    fn getRowColumn(self: *Queens, r: usize, c: usize) bool {
        return self.free_rows[r] and self.free_maxs[c + r] and self.free_mins[c + 7 - r];
    }

    fn setRowColumn(self: *Queens, r: usize, c: usize, v: bool) void {
        self.free_rows[r] = v;
        self.free_maxs[c + r] = v;
        self.free_mins[c + 7 - r] = v;
    }

    pub fn verifyResult(self: *Queens, result: Result) bool {
        return result.boolean and 1130 == self.count and 20884 == self.checksum;
    }
};
