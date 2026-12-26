// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: MIT
//
// List, from Are We Fast Yet, in Zig.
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

const memory = @import("memory.zig");
const Result = @import("benchmark.zig").Result;

const Element = struct {
    val: i32,
    next: ?*Element,

    fn sum(self: *const Element) i32 {
        if (self.next) |rest| return self.val + rest.sum();
        return self.val;
    }

    fn length(self: *const Element) i32 {
        if (self.next) |rest| return 1 + rest.length();
        return 1;
    }

    // A list is freed from its head: each element frees the rest, as the suite's C++ does.
    fn destroy(self: *Element) void {
        if (self.next) |rest| rest.destroy();
        memory.destroy(self);
    }
};

pub const List = struct {
    tak_count: i32 = 0,

    pub fn benchmark(self: *List) Result {
        self.tak_count = 0;
        const x = self.makeList(15);
        const y = self.makeList(10);
        const z = self.makeList(6);
        const result = self.tak(x, y, z).?;
        const answer = result.length() + result.sum();
        x.?.destroy();
        y.?.destroy();
        z.?.destroy();
        return .{ .int = answer };
    }

    fn makeList(self: *List, length: i32) ?*Element {
        if (length == 0) return null;
        const e = memory.create(Element);
        e.* = .{ .val = length, .next = self.makeList(length - 1) };
        return e;
    }

    fn isShorterThan(self: *List, x: ?*Element, y: ?*Element) bool {
        _ = self;
        var x_tail = x;
        var y_tail = y;

        while (y_tail) |y_link| {
            const x_link = x_tail orelse return true;
            x_tail = x_link.next;
            y_tail = y_link.next;
        }
        return false;
    }

    fn tak(self: *List, x: ?*Element, y: ?*Element, z: ?*Element) ?*Element {
        self.tak_count += 1;
        if (self.isShorterThan(y, x)) {
            return self.tak(
                self.tak(x.?.next, y, z),
                self.tak(y.?.next, z, x),
                self.tak(z.?.next, x, y),
            );
        }
        return z;
    }

    pub fn verifyResult(self: *List, result: Result) bool {
        return 65 == result.int and 2809 == self.tak_count;
    }
};
