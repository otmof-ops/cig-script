// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: MIT
//
// The suite's own library: Vector, Set, IdentitySet, Dictionary, IdentityDictionary, Random, from Are We Fast Yet, in Zig.
//
// Ported from benchmarks/Java/src/som/Vector.java, benchmarks/Java/src/som/Set.java,
// benchmarks/Java/src/som/IdentitySet.java, benchmarks/Java/src/som/Dictionary.java,
// benchmarks/Java/src/som/IdentityDictionary.java, benchmarks/Java/src/som/Random.java,
// benchmarks/Java/src/som/Constants.java of https://github.com/smarr/are-we-fast-yet at commit
// 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream license: MIT. This file is changed from those sources: it
// is a port to another language.
//
// The notices of those sources follow as they stand there, each under the files that carry it.
//
// In Vector.java, Set.java, IdentitySet.java, Dictionary.java, Random.java, Constants.java:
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
const memory = @import("memory.zig");

// Zig has no closures. Where the suite hands a collection a closure, these take a `context`: a value (or a
// pointer to one) that holds what the closure would capture and has the function, named `apply` for
// forEach, `check` for hasSome and getOne, `compare` for sort. The call is resolved when the program is
// compiled, as a template's is in the suite's C++.
//
// A collection owns its storage and frees it in `deinit`; what its elements point at belongs to whoever
// made it. An empty slot is `null`, so an element type E is kept as `?E`.

pub const initial_size: usize = 10;
pub const initial_capacity: usize = 16;

pub fn Vector(comptime E: type) type {
    return struct {
        const Self = @This();

        storage: ?[]?E = null,
        first_idx: usize = 0,
        last_idx: usize = 0,

        pub fn with(elem: E) Self {
            var v = initSized(1);
            v.append(elem);
            return v;
        }

        pub fn initSized(length: usize) Self {
            var v: Self = .{};
            if (length != 0) v.storage = newStorage(length);
            return v;
        }

        fn newStorage(length: usize) []?E {
            const fresh = memory.alloc(?E, length);
            @memset(fresh, null);
            return fresh;
        }

        pub fn deinit(self: *Self) void {
            if (self.storage) |old| memory.free(old);
            self.storage = null;
        }

        pub fn at(self: *const Self, idx: usize) ?E {
            const held = self.storage orelse return null;
            if (idx >= held.len) return null;
            return held[idx];
        }

        pub fn atPut(self: *Self, idx: usize, val: E) void {
            if (self.storage) |held| {
                if (idx >= held.len) {
                    var new_length = held.len;
                    while (new_length <= idx) new_length *= 2;
                    self.grow(held, new_length);
                }
            } else {
                self.storage = newStorage(@max(idx + 1, initial_size));
            }
            self.storage.?[idx] = val;
            if (self.last_idx < idx + 1) self.last_idx = idx + 1;
        }

        fn grow(self: *Self, old: []?E, new_length: usize) void {
            const fresh = newStorage(new_length);
            @memcpy(fresh[0..old.len], old);
            memory.free(old);
            self.storage = fresh;
        }

        pub fn append(self: *Self, elem: E) void {
            if (self.storage) |held| {
                if (self.last_idx >= held.len) self.grow(held, 2 * held.len);
            } else {
                self.storage = newStorage(initial_size);
            }
            self.storage.?[self.last_idx] = elem;
            self.last_idx += 1;
        }

        pub fn isEmpty(self: *const Self) bool {
            return self.last_idx == self.first_idx;
        }

        pub fn forEach(self: *const Self, context: anytype) void {
            var i = self.first_idx;
            while (i < self.last_idx) : (i += 1) {
                context.apply(self.storage.?[i].?);
            }
        }

        pub fn hasSome(self: *const Self, context: anytype) bool {
            var i = self.first_idx;
            while (i < self.last_idx) : (i += 1) {
                if (context.check(self.storage.?[i].?)) return true;
            }
            return false;
        }

        pub fn getOne(self: *const Self, context: anytype) ?E {
            var i = self.first_idx;
            while (i < self.last_idx) : (i += 1) {
                const e = self.storage.?[i].?;
                if (context.check(e)) return e;
            }
            return null;
        }

        pub fn first(self: *const Self) ?E {
            if (self.isEmpty()) return null;
            return self.storage.?[self.first_idx];
        }

        pub fn removeFirst(self: *Self) ?E {
            if (self.isEmpty()) return null;
            self.first_idx += 1;
            return self.storage.?[self.first_idx - 1];
        }

        const Remover = struct {
            obj: E,
            new_array: []?E,
            new_last: usize = 0,
            found: bool = false,

            pub fn apply(r: *Remover, it: E) void {
                if (std.meta.eql(it, r.obj)) {
                    r.found = true;
                } else {
                    r.new_array[r.new_last] = it;
                    r.new_last += 1;
                }
            }
        };

        pub fn remove(self: *Self, obj: E) bool {
            const old = self.storage orelse return false;
            if (self.isEmpty()) return false;

            var remover: Remover = .{ .obj = obj, .new_array = newStorage(self.capacity()) };
            self.forEach(&remover);

            memory.free(old);
            self.storage = remover.new_array;
            self.last_idx = remover.new_last;
            self.first_idx = 0;
            return remover.found;
        }

        pub fn removeAll(self: *Self) void {
            self.first_idx = 0;
            self.last_idx = 0;
            if (self.storage) |old| {
                self.storage = newStorage(old.len);
                memory.free(old);
            }
        }

        pub fn size(self: *const Self) usize {
            return self.last_idx - self.first_idx;
        }

        pub fn capacity(self: *const Self) usize {
            return if (self.storage) |held| held.len else 0;
        }

        pub fn sort(self: *Self, context: anytype) void {
            if (self.size() > 0) self.sortRange(self.first_idx, self.last_idx - 1, context);
        }

        fn sortRange(self: *Self, i: usize, j: usize, c: anytype) void {
            const held = self.storage.?;
            const n = j + 1 - i;
            if (n <= 1) return;

            var di = held[i].?;
            var dj = held[j].?;

            if (c.compare(di, dj) > 0) {
                swap(held, i, j);
                const tt = di;
                di = dj;
                dj = tt;
            }

            if (n > 2) {
                const ij = (i + j) / 2;
                var dij = held[ij].?;

                if (c.compare(di, dij) <= 0) {
                    if (c.compare(dij, dj) > 0) {
                        swap(held, j, ij);
                        dij = dj;
                    }
                } else {
                    swap(held, i, ij);
                    dij = di;
                }

                if (n > 3) {
                    var k = i;
                    var l = j - 1;

                    while (true) {
                        while (k <= l and c.compare(dij, held[l].?) <= 0) l -= 1;

                        k += 1;
                        while (k <= l and c.compare(held[k].?, dij) <= 0) k += 1;

                        if (k > l) break;
                        swap(held, k, l);
                    }

                    self.sortRange(i, l, c);
                    self.sortRange(k, j, c);
                }
            }
        }

        // The suite leaves this unwritten in every language: no program reaches it.
        fn swap(_: []?E, _: usize, _: usize) void {
            @panic("not implemented");
        }
    };
}

fn SetOf(comptime E: type, comptime by_identity: bool) type {
    return struct {
        const Self = @This();

        items: Vector(E),

        pub fn init() Self {
            return initSized(initial_size);
        }

        pub fn initSized(length: usize) Self {
            return .{ .items = Vector(E).initSized(length) };
        }

        pub fn deinit(self: *Self) void {
            self.items.deinit();
        }

        pub fn size(self: *const Self) usize {
            return self.items.size();
        }

        pub fn forEach(self: *const Self, context: anytype) void {
            self.items.forEach(context);
        }

        pub fn hasSome(self: *const Self, context: anytype) bool {
            return self.items.hasSome(context);
        }

        pub fn getOne(self: *const Self, context: anytype) ?E {
            return self.items.getOne(context);
        }

        pub fn add(self: *Self, obj: E) void {
            if (!self.contains(obj)) self.items.append(obj);
        }

        const Same = struct {
            obj: E,

            pub fn check(s: Same, e: E) bool {
                return if (by_identity) e == s.obj else std.meta.eql(e, s.obj);
            }
        };

        pub fn contains(self: *const Self, obj: E) bool {
            return self.hasSome(Same{ .obj = obj });
        }

        pub fn removeAll(self: *Self) void {
            self.items.removeAll();
        }
    };
}

/// The suite's Set: an element is in it when one that is equal is.
pub fn Set(comptime E: type) type {
    return SetOf(E, false);
}

/// The suite's IdentitySet: an element is in it when that very object is. E is a pointer.
pub fn IdentitySet(comptime E: type) type {
    return SetOf(E, true);
}

fn DictionaryOf(comptime K: type, comptime V: type, comptime by_identity: bool) type {
    return struct {
        const Self = @This();

        pub const Entry = struct {
            hash: u32,
            key: K,
            value: V,
            next: ?*Entry,

            fn match(e: *const Entry, hash: u32, key: K) bool {
                // K is a pointer: for the keys of the suite, equal and the same object are one question.
                return e.hash == hash and (if (by_identity) e.key == key else key == e.key);
            }
        };

        buckets: []?*Entry,
        len: usize = 0,

        pub fn init() Self {
            return initSized(initial_capacity);
        }

        pub fn initSized(length: usize) Self {
            return .{ .buckets = newBuckets(length) };
        }

        fn newBuckets(length: usize) []?*Entry {
            const fresh = memory.alloc(?*Entry, length);
            @memset(fresh, null);
            return fresh;
        }

        pub fn deinit(self: *Self) void {
            self.destroyEntries();
            memory.free(self.buckets);
        }

        fn destroyEntries(self: *Self) void {
            for (self.buckets) |head| {
                var current = head;
                while (current) |entry| {
                    current = entry.next;
                    memory.destroy(entry);
                }
            }
        }

        fn hashOf(key: K) u32 {
            const hash: u32 = @bitCast(key.customHash());
            return hash ^ (hash >> 16);
        }

        pub fn size(self: *const Self) usize {
            return self.len;
        }

        pub fn isEmpty(self: *const Self) bool {
            return self.len == 0;
        }

        fn getBucketIdx(self: *const Self, hash: u32) usize {
            return (self.buckets.len - 1) & hash;
        }

        fn getBucket(self: *const Self, hash: u32) ?*Entry {
            return self.buckets[self.getBucketIdx(hash)];
        }

        pub fn at(self: *const Self, key: K) ?V {
            const hash = hashOf(key);
            var e = self.getBucket(hash);

            while (e) |entry| {
                if (entry.match(hash, key)) return entry.value;
                e = entry.next;
            }
            return null;
        }

        pub fn containsKey(self: *const Self, key: K) bool {
            const hash = hashOf(key);
            var e = self.getBucket(hash);

            while (e) |entry| {
                if (entry.match(hash, key)) return true;
                e = entry.next;
            }
            return false;
        }

        pub fn atPut(self: *Self, key: K, value: V) void {
            const hash = hashOf(key);
            const i = self.getBucketIdx(hash);

            if (self.buckets[i]) |current| {
                self.insertBucketEntry(key, value, hash, current);
            } else {
                self.buckets[i] = newEntry(key, value, hash);
                self.len += 1;
            }

            if (self.len > self.buckets.len) self.resize();
        }

        fn newEntry(key: K, value: V, hash: u32) *Entry {
            const entry = memory.create(Entry);
            entry.* = .{ .hash = hash, .key = key, .value = value, .next = null };
            return entry;
        }

        fn insertBucketEntry(self: *Self, key: K, value: V, hash: u32, head: *Entry) void {
            var current = head;

            while (true) {
                if (current.match(hash, key)) {
                    current.value = value;
                    return;
                }
                if (current.next) |next| {
                    current = next;
                } else {
                    self.len += 1;
                    current.next = newEntry(key, value, hash);
                    return;
                }
            }
        }

        fn resize(self: *Self) void {
            const old_storage = self.buckets;
            self.buckets = newBuckets(old_storage.len * 2);
            self.transferEntries(old_storage);
            memory.free(old_storage);
        }

        fn transferEntries(self: *Self, old_storage: []?*Entry) void {
            for (old_storage, 0..) |head, i| {
                if (head) |current| {
                    old_storage[i] = null;

                    if (current.next == null) {
                        self.buckets[current.hash & (self.buckets.len - 1)] = current;
                    } else {
                        self.splitBucket(old_storage, i, current);
                    }
                }
            }
        }

        fn splitBucket(self: *Self, old_storage: []?*Entry, i: usize, head: *Entry) void {
            var lo_head: ?*Entry = null;
            var lo_tail: ?*Entry = null;
            var hi_head: ?*Entry = null;
            var hi_tail: ?*Entry = null;
            var current: ?*Entry = head;

            while (current) |entry| {
                if ((entry.hash & old_storage.len) == 0) {
                    if (lo_tail) |tail| {
                        tail.next = entry;
                    } else {
                        lo_head = entry;
                    }
                    lo_tail = entry;
                } else {
                    if (hi_tail) |tail| {
                        tail.next = entry;
                    } else {
                        hi_head = entry;
                    }
                    hi_tail = entry;
                }
                current = entry.next;
            }

            if (lo_tail) |tail| {
                tail.next = null;
                self.buckets[i] = lo_head;
            }
            if (hi_tail) |tail| {
                tail.next = null;
                self.buckets[i + old_storage.len] = hi_head;
            }
        }

        pub fn removeAll(self: *Self) void {
            self.destroyEntries();
            const old = self.buckets;
            self.buckets = newBuckets(old.len);
            memory.free(old);
            self.len = 0;
        }

        /// The caller frees the Vector.
        pub fn getKeys(self: *const Self) Vector(K) {
            var keys = Vector(K).initSized(self.len);
            for (self.buckets) |head| {
                var current = head;
                while (current) |entry| {
                    keys.append(entry.key);
                    current = entry.next;
                }
            }
            return keys;
        }

        /// The caller frees the Vector.
        pub fn getValues(self: *const Self) Vector(V) {
            var values = Vector(V).initSized(self.len);
            for (self.buckets) |head| {
                var current = head;
                while (current) |entry| {
                    values.append(entry.value);
                    current = entry.next;
                }
            }
            return values;
        }
    };
}

/// The suite's Dictionary. K is a pointer to something that answers `customHash`.
pub fn Dictionary(comptime K: type, comptime V: type) type {
    return DictionaryOf(K, V, false);
}

/// The suite's IdentityDictionary: a key is found when it is that very object.
pub fn IdentityDictionary(comptime K: type, comptime V: type) type {
    return DictionaryOf(K, V, true);
}

/// The suite's generator: the same numbers in every language.
pub const Random = struct {
    seed: i32 = 74755,

    pub fn next(self: *Random) i32 {
        self.seed = ((self.seed * 1309) + 13849) & 65535;
        return self.seed;
    }
};
