// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: MIT
//
// Storage, from Are We Fast Yet, in Zig.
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

const memory = @import("memory.zig");
const Random = @import("som.zig").Random;
const Result = @import("benchmark.zig").Result;

// The suite's tree is of arrays that hold arrays (`Object[]`). Here a slot of an array is the array below
// it, empty in a leaf: one allocation an array, as in the suite.
const Tree = struct {
    below: []Tree = &.{},
};

pub const Storage = struct {
    count: i32 = 0,
    leaf_sum: usize = 0,

    pub fn benchmark(self: *Storage) Result {
        var random: Random = .{};
        self.count = 0;
        self.leaf_sum = 0;
        const tree = self.buildTreeDepth(7, &random);
        destroyTree(tree);
        return .{ .int = @intCast(self.leaf_sum) };
    }

    fn buildTreeDepth(self: *Storage, depth: i32, random: *Random) []Tree {
        self.count += 1;
        if (depth == 1) {
            const leaf = memory.alloc(Tree, @intCast(@mod(random.next(), 10) + 1));
            @memset(leaf, .{});
            self.leaf_sum += leaf.len;
            return leaf;
        }
        const arr = memory.alloc(Tree, 4);
        for (arr) |*slot| slot.* = .{ .below = self.buildTreeDepth(depth - 1, random) };
        return arr;
    }

    fn destroyTree(tree: []Tree) void {
        for (tree) |slot| {
            if (slot.below.len != 0) destroyTree(slot.below);
        }
        memory.free(tree);
    }

    pub fn verifyResult(self: *Storage, result: Result) bool {
        return result.int == 22420 and self.count == 5461;
    }
};
