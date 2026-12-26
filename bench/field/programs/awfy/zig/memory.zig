// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2
//
// Memory for the Zig port of Are We Fast Yet: the allocator every object comes from, and the object tracker.
//
// This file is the port's own; nothing in it is taken from the suite. The tracker does what the suite's C++
// has in memory/object_tracker.h, written from its description in the suite's docs/guidelines.md.

const std = @import("std");

/// The allocator every object of the suite comes from: the one the process is given. In debug mode it
/// checks for leaks when the program ends; in fast mode it is Zig's own general allocator.
pub var gpa: std.mem.Allocator = undefined;

pub fn create(comptime T: type) *T {
    return gpa.create(T) catch outOfMemory();
}

pub fn destroy(ptr: anytype) void {
    gpa.destroy(ptr);
}

pub fn alloc(comptime T: type, n: usize) []T {
    return gpa.alloc(T, n) catch outOfMemory();
}

pub fn free(slice: anytype) void {
    gpa.free(slice);
}

fn outOfMemory() noreturn {
    @panic("out of memory");
}

/// What the suite's C++ has as `memory/object_tracker`: objects that point at each other in cycles
/// (DeltaBlue's graph, Richards' tasks) are written down when they are made and freed together when the
/// work is done. Each object is still one allocation of its own.
pub const ObjectTracker = struct {
    const Entry = struct {
        ptr: *anyopaque,
        release: *const fn (ptr: *anyopaque) void,
    };

    entries: []Entry = &.{},
    len: usize = 0,

    pub fn track(self: *ObjectTracker, comptime T: type, ptr: *T) void {
        const gen = struct {
            fn release(p: *anyopaque) void {
                const typed: *T = @ptrCast(@alignCast(p));
                if (@hasDecl(T, "deinit")) typed.deinit();
                destroy(typed);
            }
        };
        if (self.len == self.entries.len) {
            const grown = alloc(Entry, if (self.entries.len == 0) 64 else self.entries.len * 2);
            @memcpy(grown[0..self.len], self.entries[0..self.len]);
            if (self.entries.len != 0) free(self.entries);
            self.entries = grown;
        }
        self.entries[self.len] = .{ .ptr = ptr, .release = gen.release };
        self.len += 1;
    }

    pub fn releaseAll(self: *ObjectTracker) void {
        for (self.entries[0..self.len]) |entry| entry.release(entry.ptr);
        if (self.entries.len != 0) free(self.entries);
        self.entries = &.{};
        self.len = 0;
    }
};

pub var tracker: ObjectTracker = .{};
