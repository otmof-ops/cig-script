// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: MIT
//
// Towers, from Are We Fast Yet, in Zig.
//
// Ported from benchmarks/Java/src/Towers.java of https://github.com/smarr/are-we-fast-yet at commit
// 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream license: MIT. This file is changed from those sources: it
// is a port to another language.
//
// The notices of those sources follow as they stand there, each under the files that carry it.
//
// In Towers.java:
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

const TowersDisk = struct {
    size: i32,
    next: ?*TowersDisk = null,

    fn pileSize(self: *const TowersDisk) i32 {
        if (self.next) |below| return 1 + below.pileSize();
        return 1;
    }
};

pub const Towers = struct {
    piles: []?*TowersDisk = &.{},
    moves_done: i32 = 0,

    fn pushDisk(self: *Towers, disk: *TowersDisk, pile: usize) void {
        const top = self.piles[pile];
        if (top) |t| {
            if (disk.size >= t.size) @panic("Cannot put a big disk on a smaller one");
        }

        disk.next = top;
        self.piles[pile] = disk;
    }

    fn popDiskFrom(self: *Towers, pile: usize) *TowersDisk {
        const top = self.piles[pile] orelse @panic("Attempting to remove a disk from an empty pile");

        self.piles[pile] = top.next;
        top.next = null;
        return top;
    }

    fn moveTopDisk(self: *Towers, from_pile: usize, to_pile: usize) void {
        self.pushDisk(self.popDiskFrom(from_pile), to_pile);
        self.moves_done += 1;
    }

    fn buildTowerAt(self: *Towers, pile: usize, disks: i32) void {
        var i = disks;
        while (i > 0) : (i -= 1) {
            const disk = memory.create(TowersDisk);
            disk.* = .{ .size = i };
            self.pushDisk(disk, pile);
        }
    }

    fn moveDisks(self: *Towers, disks: i32, from_pile: usize, to_pile: usize) void {
        if (disks == 1) {
            self.moveTopDisk(from_pile, to_pile);
        } else {
            const other_pile = (3 - from_pile) - to_pile;
            self.moveDisks(disks - 1, from_pile, other_pile);
            self.moveTopDisk(from_pile, to_pile);
            self.moveDisks(disks - 1, other_pile, to_pile);
        }
    }

    // The piles are looked at after `benchmark` has ended, so the disks of one run are freed when the next
    // begins, or when the program is done.
    fn deleteDisks(self: *Towers) void {
        for (self.piles) |pile| {
            var current = pile;
            while (current) |disk| {
                current = disk.next;
                memory.destroy(disk);
            }
        }
        if (self.piles.len != 0) memory.free(self.piles);
        self.piles = &.{};
    }

    pub fn deinit(self: *Towers) void {
        self.deleteDisks();
    }

    pub fn benchmark(self: *Towers) Result {
        self.deleteDisks();
        self.piles = memory.alloc(?*TowersDisk, 3);
        @memset(self.piles, null);
        self.buildTowerAt(0, 13);
        self.moves_done = 0;
        self.moveDisks(13, 0, 1);
        return .{ .int = self.moves_done };
    }

    pub fn verifyResult(self: *Towers, result: Result) bool {
        const second = self.piles[1] orelse return false;
        return result.int == 8191 and
            self.piles[0] == null and
            second.pileSize() == 13 and
            self.piles[2] == null;
    }
};
