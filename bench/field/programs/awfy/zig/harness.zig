// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: MIT
//
// The harness: one process, one job (NAME SIZE [ROUNDS]), from Are We Fast Yet, in Zig.
//
// Ported from benchmarks/Java/src/Harness.java, benchmarks/Java/src/Run.java of
// https://github.com/smarr/are-we-fast-yet at commit 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream
// license: MIT. This file is changed from those sources: it is a port to another language.
//
// The notices of those sources follow as they stand there, each under the files that carry it.
//
// In Harness.java:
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
const Io = std.Io;

const memory = @import("memory.zig");
const Benchmark = @import("benchmark.zig").Benchmark;
const Result = @import("benchmark.zig").Result;

const Bounce = @import("bounce.zig").Bounce;
const CD = @import("cd.zig").CD;
const Havlak = @import("havlak.zig").Havlak;
const Json = @import("json.zig").Json;
const List = @import("list.zig").List;
const Mandelbrot = @import("mandelbrot.zig").Mandelbrot;
const NBody = @import("nbody.zig").NBody;
const Permute = @import("permute.zig").Permute;
const Queens = @import("queens.zig").Queens;
const Sieve = @import("sieve.zig").Sieve;
const Storage = @import("storage.zig").Storage;
const Towers = @import("towers.zig").Towers;

const names = [_][]const u8{
    "Bounce",  "CD",     "Havlak", "Json",    "List",   "Mandelbrot", "NBody",
    "Permute", "Queens", "Sieve",  "Storage", "Towers",
};

// One of each program, made when the process starts; the one that is named is run.
var programs: struct {
    bounce: Bounce = .{},
    cd: CD = .{},
    havlak: Havlak = .{},
    json: Json = .{},
    list: List = .{},
    mandelbrot: Mandelbrot = .{},
    nbody: NBody = .{},
    permute: Permute = .{},
    queens: Queens = .{},
    sieve: Sieve = .{},
    storage: Storage = .{},
    towers: Towers = .{},
} = .{};

// A build whose root file names one program (`only_sieve.zig`) holds that one, the way anybody builds a program
// of theirs. The compiler looks at nothing that isn't used, so the others aren't in it.
const root = @import("root");
var the_one: if (@hasDecl(root, "Only")) root.Only else struct {} = .{};

fn benchmarkFromName(name: []const u8) ?Benchmark {
    if (comptime @hasDecl(root, "Only")) {
        return if (std.mem.eql(u8, name, root.name)) Benchmark.init(root.Only, &the_one) else null;
    } else {
        return anyFromName(name);
    }
}

fn anyFromName(name: []const u8) ?Benchmark {
    if (std.mem.eql(u8, name, "Bounce")) return Benchmark.init(Bounce, &programs.bounce);
    if (std.mem.eql(u8, name, "CD")) return Benchmark.init(CD, &programs.cd);
    if (std.mem.eql(u8, name, "Havlak")) return Benchmark.init(Havlak, &programs.havlak);
    if (std.mem.eql(u8, name, "Json")) return Benchmark.init(Json, &programs.json);
    if (std.mem.eql(u8, name, "List")) return Benchmark.init(List, &programs.list);
    if (std.mem.eql(u8, name, "Mandelbrot")) return Benchmark.init(Mandelbrot, &programs.mandelbrot);
    if (std.mem.eql(u8, name, "NBody")) return Benchmark.init(NBody, &programs.nbody);
    if (std.mem.eql(u8, name, "Permute")) return Benchmark.init(Permute, &programs.permute);
    if (std.mem.eql(u8, name, "Queens")) return Benchmark.init(Queens, &programs.queens);
    if (std.mem.eql(u8, name, "Sieve")) return Benchmark.init(Sieve, &programs.sieve);
    if (std.mem.eql(u8, name, "Storage")) return Benchmark.init(Storage, &programs.storage);
    if (std.mem.eql(u8, name, "Towers")) return Benchmark.init(Towers, &programs.towers);
    return null;
}

fn refuse(io: Io, why: []const u8, word: []const u8) noreturn {
    var buffer: [1024]u8 = undefined;
    var file_writer: Io.File.Writer = .init(.stderr(), io, &buffer);
    const out = &file_writer.interface;
    out.print("{s}{s}\nusage: awfy NAME SIZE [ROUNDS]\n  NAME is one of:", .{ why, word }) catch {};
    for (names) |name| out.print(" {s}", .{name}) catch {};
    out.print("\n", .{}) catch {};
    out.flush() catch {};
    std.process.exit(2);
}

fn count(io: Io, text: []const u8, what: []const u8) i32 {
    var digits = text.len > 0;
    for (text) |c| digits = digits and c >= '0' and c <= '9';
    const value = if (digits) std.fmt.parseInt(i32, text, 10) catch 0 else 0;
    if (value < 1) refuse(io, what, text);
    return value;
}

pub fn main(init: std.process.Init) !u8 {
    const io = init.io;
    memory.gpa = init.gpa;

    const args = try init.minimal.args.toSlice(init.arena.allocator());
    if (args.len < 3 or args.len > 4) refuse(io, "two or three words are needed", "");
    const name: []const u8 = args[1];
    const bench = benchmarkFromName(name) orelse refuse(io, "no program of the suite is named ", name);
    const size = count(io, args[2], "SIZE is not a whole number above 0: ");
    const timed = args.len == 4;
    const rounds: usize = if (timed) @intCast(count(io, args[3], "ROUNDS is not a whole number above 0: ")) else 1;

    var stdout_buffer: [1024]u8 = undefined;
    var stdout_writer: Io.File.Writer = .init(.stdout(), io, &stdout_buffer);
    const stdout = &stdout_writer.interface;

    const times = try init.arena.allocator().alloc(i96, rounds);
    var ok = true;
    for (times) |*took| {
        const start = Io.Clock.awake.now(io);
        ok = bench.innerBenchmarkLoop(size);
        took.* = start.durationTo(Io.Clock.awake.now(io)).nanoseconds;
        if (!ok) break;
    }

    if (!ok) {
        // What a failed run got: the program is asked once more, outside every timed round. A program that
        // has its own inner loop does not answer here; it has said what it got itself.
        try stdout.print("{s} {d}: wrong result ", .{ name, size });
        if (bench.vtable.own_loop) {
            try stdout.print("(its own loop does not give it back)\n", .{});
        } else {
            const got = bench.benchmark();
            switch (got) {
                .int => |value| try stdout.print("{d}\n", .{value}),
                .boolean => |value| try stdout.print("{}\n", .{value}),
                .object => {
                    _ = bench.verifyResult(got);
                    try stdout.print("(an object)\n", .{});
                },
            }
        }
        try stdout.flush();
        bench.deinit();
        return 1;
    }
    bench.deinit();

    try stdout.print("{s} {d}: ok\n", .{ name, size });
    try stdout.flush();
    if (timed) {
        var stderr_buffer: [1024]u8 = undefined;
        var stderr_writer: Io.File.Writer = .init(.stderr(), io, &stderr_buffer);
        const stderr = &stderr_writer.interface;
        for (times, 1..) |took, round| try stderr.print("round {d} {d}\n", .{ round, took });
        try stderr.flush();
    }
    return 0;
}
