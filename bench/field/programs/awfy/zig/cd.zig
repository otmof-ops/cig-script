// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: BSD-3-Clause AND MIT
//
// CD, from Are We Fast Yet, in Zig.
//
// Ported from benchmarks/Java/src/CD.java, benchmarks/Java/src/cd/*.java of
// https://github.com/smarr/are-we-fast-yet at commit 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream
// license: the BSD license below (Purdue University, Apple Inc.), MIT for the benchmark class. This file is
// changed from those sources: it is a port to another language.
//
// The notices of those sources follow as they stand there, each under the files that carry it.
//
// In CD.java:
//
// Copyright (c) 2001-2016 Stefan Marr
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
//
// benchmarks/JavaScript/cd.js (the suite's Java files of CD carry no notice; its JavaScript does):
//
// Copyright (c) 2001-2010, Purdue University. All rights reserved.
// Copyright (C) 2015 Apple Inc. All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//  * Redistributions of source code must retain the above copyright
//    notice, this list of conditions and the following disclaimer.
//  * Redistributions in binary form must reproduce the above copyright
//    notice, this list of conditions and the following disclaimer in the
//    documentation and/or other materials provided with the distribution.
//  * Neither the name of the Purdue University nor the
//    names of its contributors may be used to endorse or promote products
//    derived from this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND
// ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
// WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER BE LIABLE FOR ANY
// DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
// (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
// LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND
// ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
// (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
// SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

const std = @import("std");
const memory = @import("memory.zig");
const Vector = @import("som.zig").Vector;

// Memory, as in the suite's C++: positions, call signs, motions and collisions are values, not objects of
// their own. A tree frees its nodes from the root. The lists of the voxel map are made one by one: those with
// more than one motion are handed on and freed when their collisions have been found, the others are freed
// when the map has been read.

pub const CD = struct {
    fn run(self: *CD, num_aircrafts: usize) usize {
        _ = self;
        const num_frames = 200;

        var simulator = Simulator.init(num_aircrafts);
        defer simulator.deinit();
        var detector = CollisionDetector.init();
        defer detector.deinit();

        var actual_collisions: usize = 0;

        var i: usize = 0;
        while (i < num_frames) : (i += 1) {
            const time = @as(f64, @floatFromInt(i)) / 10.0;
            var frame = simulator.simulate(time);
            var collisions = detector.handleNewFrame(&frame);
            actual_collisions += collisions.size();
            collisions.deinit();
            frame.deinit();
        }

        return actual_collisions;
    }

    pub fn innerBenchmarkLoop(self: *CD, inner_iterations: i32) bool {
        return self.verify(self.run(@intCast(inner_iterations)), inner_iterations);
    }

    fn verify(self: *CD, actual_collisions: usize, num_aircrafts: i32) bool {
        _ = self;
        return switch (num_aircrafts) {
            1000 => actual_collisions == 14484,
            500 => actual_collisions == 14484,
            250 => actual_collisions == 10830,
            200 => actual_collisions == 8655,
            100 => actual_collisions == 4305,
            10 => actual_collisions == 390,
            2 => actual_collisions == 42,
            else => blk: {
                std.debug.print("No verification result for {d} found\nResult is: {d}\n", .{ num_aircrafts, actual_collisions });
                break :blk false;
            },
        };
    }
};

const MIN_X: f64 = 0.0;
const MIN_Y: f64 = 0.0;
const MAX_X: f64 = 1000.0;
const MAX_Y: f64 = 1000.0;
const MIN_Z: f64 = 0.0;
const MAX_Z: f64 = 10.0;
const PROXIMITY_RADIUS: f64 = 1.0;
const GOOD_VOXEL_SIZE: f64 = PROXIMITY_RADIUS * 2.0;

const Aircraft = struct {
    callsign: CallSign,
    position: Vector3D,
};

const CallSign = struct {
    value: i32,

    pub fn compareTo(self: CallSign, other: CallSign) i32 {
        return if (self.value == other.value) 0 else if (self.value < other.value) -1 else 1;
    }
};

const Collision = struct {
    aircraft_a: CallSign,
    aircraft_b: CallSign,
    position: Vector3D,
};

const Vector2D = struct {
    x: f64,
    y: f64,

    fn plus(self: Vector2D, other: Vector2D) Vector2D {
        return .{ .x = self.x + other.x, .y = self.y + other.y };
    }

    fn minus(self: Vector2D, other: Vector2D) Vector2D {
        return .{ .x = self.x - other.x, .y = self.y - other.y };
    }

    pub fn compareTo(self: Vector2D, other: Vector2D) i32 {
        const result = compareNumbers(self.x, other.x);
        if (result != 0) return result;
        return compareNumbers(self.y, other.y);
    }

    fn compareNumbers(a: f64, b: f64) i32 {
        if (a == b) return 0;
        if (a < b) return -1;
        if (a > b) return 1;

        // We say that NaN is smaller than non-NaN.
        if (a == a) return 1;
        return -1;
    }
};

const Vector3D = struct {
    x: f64,
    y: f64,
    z: f64,

    fn plus(self: Vector3D, other: Vector3D) Vector3D {
        return .{ .x = self.x + other.x, .y = self.y + other.y, .z = self.z + other.z };
    }

    fn minus(self: Vector3D, other: Vector3D) Vector3D {
        return .{ .x = self.x - other.x, .y = self.y - other.y, .z = self.z - other.z };
    }

    fn dot(self: Vector3D, other: Vector3D) f64 {
        return self.x * other.x + self.y * other.y + self.z * other.z;
    }

    fn squaredMagnitude(self: Vector3D) f64 {
        return self.dot(self);
    }

    fn magnitude(self: Vector3D) f64 {
        return @sqrt(self.squaredMagnitude());
    }

    fn times(self: Vector3D, amount: f64) Vector3D {
        return .{ .x = self.x * amount, .y = self.y * amount, .z = self.z * amount };
    }
};

const Motion = struct {
    callsign: CallSign,
    pos_one: Vector3D,
    pos_two: Vector3D,

    fn delta(self: Motion) Vector3D {
        return self.pos_two.minus(self.pos_one);
    }

    fn findIntersection(self: Motion, other: Motion) ?Vector3D {
        const init1 = self.pos_one;
        const init2 = other.pos_one;
        const vec1 = self.delta();
        const vec2 = other.delta();
        const radius = PROXIMITY_RADIUS;

        // this test is not geometrical 3-d intersection test, it takes the fact that the aircraft move
        // into account ; so it is more like a 4d test
        // (it assumes that both of the aircraft have a constant speed over the tested interval)

        // we thus have two points, each of them moving on its line segment at constant speed ; we are looking
        // for times when the distance between these two points is smaller than r

        // vec1 is vector of aircraft 1
        // vec2 is vector of aircraft 2

        // a = (V2 - V1)^T * (V2 - V1)
        const a = vec2.minus(vec1).squaredMagnitude();

        if (a != 0.0) {
            // we are first looking for instances of time when the planes are exactly r from each other
            // at least one plane is moving ; if the planes are moving in parallel, they do not have constant speed

            // if the planes are moving in parallel, then
            //   if the faster starts behind the slower, we can have 2, 1, or 0 solutions
            //   if the faster plane starts in front of the slower, we can have 0 or 1 solutions

            // if the planes are not moving in parallel, then

            // point P1 = I1 + vV1
            // point P2 = I2 + vV2
            //   - looking for v, such that dist(P1,P2) = || P1 - P2 || = r

            // it follows that || P1 - P2 || = sqrt( < P1-P2, P1-P2 > )
            //   0 = -r^2 + < P1 - P2, P1 - P2 >
            //  from properties of dot product
            //   0 = -r^2 + <I1-I2,I1-I2> + v * 2<I1-I2, V1-V2> + v^2 *<V1-V2,V1-V2>
            //   so we calculate a, b, c - and solve the quadratic equation
            //   0 = c + bv + av^2

            // b = 2 * <I1-I2, V1-V2>
            const b = 2.0 * init1.minus(init2).dot(vec1.minus(vec2));

            // c = -r^2 + (I2 - I1)^T * (I2 - I1)
            const c = -radius * radius + init2.minus(init1).squaredMagnitude();

            const discr = b * b - 4.0 * a * c;
            if (discr < 0.0) return null;

            const v1 = (-b - @sqrt(discr)) / (2.0 * a);
            const v2 = (-b + @sqrt(discr)) / (2.0 * a);

            if (v1 <= v2 and ((v1 <= 1.0 and 1.0 <= v2) or
                (v1 <= 0.0 and 0.0 <= v2) or
                (0.0 <= v1 and v2 <= 1.0)))
            {
                // Pick a good "time" at which to report the collision.
                // The collision started before this frame: report it at the start of the frame.
                // The collision started during this frame: report it at that moment.
                const v = if (v1 <= 0.0) 0.0 else v1;

                const result1 = init1.plus(vec1.times(v));
                const result2 = init2.plus(vec2.times(v));

                const result = result1.plus(result2).times(0.5);
                if (result.x >= MIN_X and
                    result.x <= MAX_X and
                    result.y >= MIN_Y and
                    result.y <= MAX_Y and
                    result.z >= MIN_Z and
                    result.z <= MAX_Z)
                {
                    return result;
                }
            }

            return null;
        }

        // the planes have the same speeds and are moving in parallel (or they are not moving at all)
        // they  thus have the same distance all the time ; we calculate it from the initial point

        // dist = || i2 - i1 || = sqrt(  ( i2 - i1 )^T * ( i2 - i1 ) )
        const dist = init2.minus(init1).magnitude();
        if (dist <= radius) return init1.plus(init2).times(0.5);

        return null;
    }
};

const Simulator = struct {
    aircraft: Vector(CallSign) = .{},

    fn init(num_aircraft: usize) Simulator {
        var simulator: Simulator = .{};
        var i: usize = 0;
        while (i < num_aircraft) : (i += 1) {
            simulator.aircraft.append(.{ .value = @intCast(i) });
        }
        return simulator;
    }

    fn deinit(self: *Simulator) void {
        self.aircraft.deinit();
    }

    /// The caller frees the frame.
    fn simulate(self: *const Simulator, time: f64) Vector(Aircraft) {
        var frame: Vector(Aircraft) = .{};
        var i: usize = 0;
        while (i < self.aircraft.size()) : (i += 2) {
            const lane: f64 = @floatFromInt(i * 3);
            frame.append(.{
                .callsign = self.aircraft.at(i).?,
                .position = .{ .x = time, .y = @cos(time) * 2 + lane, .z = 10 },
            });
            frame.append(.{
                .callsign = self.aircraft.at(i + 1).?,
                .position = .{ .x = time, .y = @sin(time) * 2 + lane, .z = 10 },
            });
        }
        return frame;
    }
};

const MotionList = Vector(Motion);
const VoxelMap = RedBlackTree(Vector2D, *MotionList);
const SeenVoxels = RedBlackTree(Vector2D, bool);

const horizontal: Vector2D = .{ .x = GOOD_VOXEL_SIZE, .y = 0.0 };
const vertical: Vector2D = .{ .x = 0.0, .y = GOOD_VOXEL_SIZE };

const CollisionDetector = struct {
    const State = RedBlackTree(CallSign, Vector3D);
    const Seen = RedBlackTree(CallSign, bool);

    state: State = .{},

    fn init() CollisionDetector {
        return .{};
    }

    fn deinit(self: *CollisionDetector) void {
        self.state.deinit();
    }

    const TakeFrame = struct {
        state: *State,
        seen: *Seen,
        motions: *MotionList,

        pub fn apply(c: TakeFrame, aircraft: Aircraft) void {
            const new_position = aircraft.position;
            // Treat newly introduced aircraft as if they were stationary.
            const old_position = c.state.put(aircraft.callsign, aircraft.position) orelse new_position;
            _ = c.seen.put(aircraft.callsign, true);

            c.motions.append(.{ .callsign = aircraft.callsign, .pos_one = old_position, .pos_two = new_position });
        }
    };

    const FindGone = struct {
        seen: *Seen,
        to_remove: *Vector(CallSign),

        pub fn apply(c: FindGone, e: State.Entry) void {
            if (!(c.seen.get(e.key) orelse false)) c.to_remove.append(e.key);
        }
    };

    const Forget = struct {
        state: *State,

        pub fn apply(c: Forget, e: CallSign) void {
            _ = c.state.remove(e);
        }
    };

    const Collide = struct {
        collisions: *Vector(Collision),

        pub fn apply(c: Collide, reduced: *MotionList) void {
            var i: usize = 0;
            while (i < reduced.size()) : (i += 1) {
                const motion1 = reduced.at(i).?;
                var j = i + 1;
                while (j < reduced.size()) : (j += 1) {
                    const motion2 = reduced.at(j).?;
                    if (motion1.findIntersection(motion2)) |collision| {
                        c.collisions.append(.{
                            .aircraft_a = motion1.callsign,
                            .aircraft_b = motion2.callsign,
                            .position = collision,
                        });
                    }
                }
            }
        }
    };

    const FreeList = struct {
        pub fn apply(_: FreeList, list: *MotionList) void {
            list.deinit();
            memory.destroy(list);
        }
    };

    /// The caller frees the collisions.
    fn handleNewFrame(self: *CollisionDetector, frame: *const Vector(Aircraft)) Vector(Collision) {
        var motions: MotionList = .{};
        defer motions.deinit();
        var seen: Seen = .{};
        defer seen.deinit();

        frame.forEach(TakeFrame{ .state = &self.state, .seen = &seen, .motions = &motions });

        // Remove aircraft that are no longer present.
        var to_remove: Vector(CallSign) = .{};
        defer to_remove.deinit();
        self.state.forEach(FindGone{ .seen = &seen, .to_remove = &to_remove });

        to_remove.forEach(Forget{ .state = &self.state });

        var all_reduced = reduceCollisionSet(&motions);
        var collisions: Vector(Collision) = .{};
        all_reduced.forEach(Collide{ .collisions = &collisions });

        all_reduced.forEach(FreeList{});
        all_reduced.deinit();
        return collisions;
    }

    fn isInVoxel(voxel: Vector2D, motion: Motion) bool {
        if (voxel.x > MAX_X or
            voxel.x < MIN_X or
            voxel.y > MAX_Y or
            voxel.y < MIN_Y)
        {
            return false;
        }

        const init_pos = motion.pos_one;
        const fin = motion.pos_two;

        const v_s = GOOD_VOXEL_SIZE;
        const r = PROXIMITY_RADIUS / 2.0;

        const v_x = voxel.x;
        const x0 = init_pos.x;
        const xv = fin.x - init_pos.x;

        const v_y = voxel.y;
        const y0 = init_pos.y;
        const yv = fin.y - init_pos.y;

        var low_x = (v_x - r - x0) / xv;
        var high_x = (v_x + v_s + r - x0) / xv;

        if (xv < 0.0) {
            const tmp = low_x;
            low_x = high_x;
            high_x = tmp;
        }

        var low_y = (v_y - r - y0) / yv;
        var high_y = (v_y + v_s + r - y0) / yv;

        if (yv < 0.0) {
            const tmp = low_y;
            low_y = high_y;
            high_y = tmp;
        }

        return (((xv == 0.0 and v_x <= x0 + r and x0 - r <= v_x + v_s) or // no motion in x
            (low_x <= 1.0 and 1.0 <= high_x) or
            (low_x <= 0.0 and 0.0 <= high_x) or
            (0.0 <= low_x and high_x <= 1.0)) and
            ((yv == 0.0 and v_y <= y0 + r and y0 - r <= v_y + v_s) or // no motion in y
                ((low_y <= 1.0 and 1.0 <= high_y) or
                    (low_y <= 0.0 and 0.0 <= high_y) or
                    (0.0 <= low_y and high_y <= 1.0))) and
            (xv == 0.0 or
                yv == 0.0 or // no motion in x or y or both
                (low_y <= high_x and high_x <= high_y) or
                (low_y <= low_x and low_x <= high_y) or
                (low_x <= low_y and high_y <= high_x)));
    }

    fn putIntoMap(voxel_map: *VoxelMap, voxel: Vector2D, motion: Motion) void {
        var array = voxel_map.get(voxel);
        if (array == null) {
            const fresh = memory.create(MotionList);
            fresh.* = .{};
            array = fresh;
            _ = voxel_map.put(voxel, fresh);
        }
        array.?.append(motion);
    }

    fn recurse(voxel_map: *VoxelMap, seen: *SeenVoxels, next_voxel: Vector2D, motion: Motion) void {
        if (!isInVoxel(next_voxel, motion)) return;

        if (seen.put(next_voxel, true) orelse false) return;

        putIntoMap(voxel_map, next_voxel, motion);

        recurse(voxel_map, seen, next_voxel.minus(horizontal), motion);
        recurse(voxel_map, seen, next_voxel.plus(horizontal), motion);
        recurse(voxel_map, seen, next_voxel.minus(vertical), motion);
        recurse(voxel_map, seen, next_voxel.plus(vertical), motion);
        recurse(voxel_map, seen, next_voxel.minus(horizontal).minus(vertical), motion);
        recurse(voxel_map, seen, next_voxel.minus(horizontal).plus(vertical), motion);
        recurse(voxel_map, seen, next_voxel.plus(horizontal).minus(vertical), motion);
        recurse(voxel_map, seen, next_voxel.plus(horizontal).plus(vertical), motion);
    }

    const Draw = struct {
        voxel_map: *VoxelMap,

        pub fn apply(c: Draw, motion: Motion) void {
            drawMotionOnVoxelMap(c.voxel_map, motion);
        }
    };

    const KeepCrowded = struct {
        result: *Vector(*MotionList),

        pub fn apply(c: KeepCrowded, e: VoxelMap.Entry) void {
            if (e.value.size() > 1) {
                c.result.append(e.value);
            } else {
                e.value.deinit();
                memory.destroy(e.value);
            }
        }
    };

    /// The caller frees the lists and the Vector of them.
    fn reduceCollisionSet(motions: *const MotionList) Vector(*MotionList) {
        var voxel_map: VoxelMap = .{};
        defer voxel_map.deinit();
        motions.forEach(Draw{ .voxel_map = &voxel_map });

        var result: Vector(*MotionList) = .{};
        voxel_map.forEach(KeepCrowded{ .result = &result });
        return result;
    }

    fn voxelHash(position: Vector3D) Vector2D {
        const x_div: i32 = @intFromFloat(position.x / GOOD_VOXEL_SIZE);
        const y_div: i32 = @intFromFloat(position.y / GOOD_VOXEL_SIZE);

        var x = GOOD_VOXEL_SIZE * @as(f64, @floatFromInt(x_div));
        var y = GOOD_VOXEL_SIZE * @as(f64, @floatFromInt(y_div));

        if (position.x < 0) x -= GOOD_VOXEL_SIZE;
        if (position.y < 0) y -= GOOD_VOXEL_SIZE;

        return .{ .x = x, .y = y };
    }

    fn drawMotionOnVoxelMap(voxel_map: *VoxelMap, motion: Motion) void {
        var seen: SeenVoxels = .{};
        defer seen.deinit();
        recurse(voxel_map, &seen, voxelHash(motion.pos_one), motion);
    }
};

/// The suite's ordered map. K answers `compareTo`.
fn RedBlackTree(comptime K: type, comptime V: type) type {
    return struct {
        const Self = @This();

        const Color = enum { red, black };

        const Node = struct {
            key: K,
            value: V,
            left: ?*Node = null,
            right: ?*Node = null,
            parent: ?*Node = null,
            color: Color = .red,

            fn successor(self: *Node) ?*Node {
                var x = self;
                if (x.right) |right| return treeMinimum(right);

                var y = x.parent;
                while (y != null and x == y.?.right) {
                    x = y.?;
                    y = x.parent;
                }
                return y;
            }

            fn destroyAll(self: *Node) void {
                if (self.left) |left| left.destroyAll();
                if (self.right) |right| right.destroyAll();
                memory.destroy(self);
            }
        };

        pub const Entry = struct {
            key: K,
            value: V,
        };

        const InsertResult = struct {
            is_new_entry: bool,
            new_node: ?*Node,
            old_value: ?V,
        };

        root: ?*Node = null,

        pub fn deinit(self: *Self) void {
            if (self.root) |root| root.destroyAll();
            self.root = null;
        }

        fn treeMinimum(x: *Node) *Node {
            var current = x;
            while (current.left) |left| current = left;
            return current;
        }

        pub fn put(self: *Self, key: K, value: V) ?V {
            const insertion_result = self.treeInsert(key, value);
            if (!insertion_result.is_new_entry) return insertion_result.old_value;

            var x = insertion_result.new_node.?;

            while (x != self.root.? and x.parent.?.color == .red) {
                if (x.parent.? == x.parent.?.parent.?.left) {
                    const y = x.parent.?.parent.?.right;
                    if (y != null and y.?.color == .red) {
                        // Case 1
                        x.parent.?.color = .black;
                        y.?.color = .black;
                        x.parent.?.parent.?.color = .red;
                        x = x.parent.?.parent.?;
                    } else {
                        if (x == x.parent.?.right) {
                            // Case 2
                            x = x.parent.?;
                            _ = self.leftRotate(x);
                        }

                        // Case 3
                        x.parent.?.color = .black;
                        x.parent.?.parent.?.color = .red;
                        _ = self.rightRotate(x.parent.?.parent.?);
                    }
                } else {
                    // Same as "then" clause with "right" and "left" exchanged.
                    const y = x.parent.?.parent.?.left;
                    if (y != null and y.?.color == .red) {
                        // Case 1
                        x.parent.?.color = .black;
                        y.?.color = .black;
                        x.parent.?.parent.?.color = .red;
                        x = x.parent.?.parent.?;
                    } else {
                        if (x == x.parent.?.left) {
                            // Case 2
                            x = x.parent.?;
                            _ = self.rightRotate(x);
                        }

                        // Case 3
                        x.parent.?.color = .black;
                        x.parent.?.parent.?.color = .red;
                        _ = self.leftRotate(x.parent.?.parent.?);
                    }
                }
            }

            self.root.?.color = .black;
            return null;
        }

        pub fn remove(self: *Self, key: K) ?V {
            const z = self.findNode(key) orelse return null;

            // Y is the node to be unlinked from the tree.
            const y = if (z.left == null or z.right == null) z else z.successor().?;

            // Y is guaranteed to be non-null at this point.
            const x = if (y.left != null) y.left else y.right;

            // X is the child of y which might potentially replace y in the tree. X might be null at
            // this point.
            var x_parent: ?*Node = null;
            if (x) |child| {
                child.parent = y.parent;
                x_parent = child.parent;
            } else {
                x_parent = y.parent;
            }

            if (y.parent) |y_parent| {
                if (y == y_parent.left) {
                    y_parent.left = x;
                } else {
                    y_parent.right = x;
                }
            } else {
                self.root = x;
            }

            if (y != z) {
                if (y.color == .black) self.removeFixup(x, x_parent);

                y.parent = z.parent;
                y.color = z.color;
                y.left = z.left;
                y.right = z.right;

                if (z.left) |left| left.parent = y;
                if (z.right) |right| right.parent = y;
                if (z.parent) |z_parent| {
                    if (z_parent.left == z) {
                        z_parent.left = y;
                    } else {
                        z_parent.right = y;
                    }
                } else {
                    self.root = y;
                }
            } else if (y.color == .black) {
                self.removeFixup(x, x_parent);
            }

            // z is out of the tree now, whichever of the two was unlinked.
            const value = z.value;
            memory.destroy(z);
            return value;
        }

        pub fn get(self: *const Self, key: K) ?V {
            const node = self.findNode(key) orelse return null;
            return node.value;
        }

        pub fn forEach(self: *const Self, context: anytype) void {
            const root = self.root orelse return;

            var current: ?*Node = treeMinimum(root);
            while (current) |node| {
                context.apply(Entry{ .key = node.key, .value = node.value });
                current = node.successor();
            }
        }

        fn findNode(self: *const Self, key: K) ?*Node {
            var current = self.root;
            while (current) |node| {
                const comparison_result = key.compareTo(node.key);
                if (comparison_result == 0) return node;
                if (comparison_result < 0) {
                    current = node.left;
                } else {
                    current = node.right;
                }
            }
            return null;
        }

        fn treeInsert(self: *Self, key: K, value: V) InsertResult {
            var y: ?*Node = null;
            var x = self.root;

            while (x) |node| {
                y = node;
                const comparison_result = key.compareTo(node.key);
                if (comparison_result < 0) {
                    x = node.left;
                } else if (comparison_result > 0) {
                    x = node.right;
                } else {
                    const old_value = node.value;
                    node.value = value;
                    return .{ .is_new_entry = false, .new_node = null, .old_value = old_value };
                }
            }

            const z = memory.create(Node);
            z.* = .{ .key = key, .value = value };
            z.parent = y;
            if (y) |above| {
                if (key.compareTo(above.key) < 0) {
                    above.left = z;
                } else {
                    above.right = z;
                }
            } else {
                self.root = z;
            }
            return .{ .is_new_entry = true, .new_node = z, .old_value = null };
        }

        fn leftRotate(self: *Self, x: *Node) *Node {
            const y = x.right.?;

            // Turn y's left subtree into x's right subtree.
            x.right = y.left;
            if (y.left) |left| left.parent = x;

            // Link x's parent to y.
            y.parent = x.parent;
            if (x.parent) |above| {
                if (x == above.left) {
                    above.left = y;
                } else {
                    above.right = y;
                }
            } else {
                self.root = y;
            }

            // Put x on y's left.
            y.left = x;
            x.parent = y;

            return y;
        }

        fn rightRotate(self: *Self, y: *Node) *Node {
            const x = y.left.?;

            // Turn x's right subtree into y's left subtree.
            y.left = x.right;
            if (x.right) |right| right.parent = y;

            // Link y's parent to x.
            x.parent = y.parent;
            if (y.parent) |above| {
                if (y == above.left) {
                    above.left = x;
                } else {
                    above.right = x;
                }
            } else {
                self.root = x;
            }

            x.right = y;
            y.parent = x;

            return x;
        }

        fn isBlack(node: ?*Node) bool {
            return node == null or node.?.color == .black;
        }

        fn removeFixup(self: *Self, start: ?*Node, start_parent: ?*Node) void {
            var x = start;
            var x_parent = start_parent;
            while (x != self.root and isBlack(x)) {
                const above = x_parent.?;
                if (x == above.left) {
                    // Note: the text points out that w cannot be null. The reason is not obvious from
                    // simply looking at the code; it comes about from the properties of the red-black
                    // tree.
                    var w = above.right.?;
                    if (w.color == .red) {
                        // Case 1
                        w.color = .black;
                        above.color = .red;
                        _ = self.leftRotate(above);
                        w = above.right.?;
                    }
                    if (isBlack(w.left) and isBlack(w.right)) {
                        // Case 2
                        w.color = .red;
                        x = above;
                        x_parent = above.parent;
                    } else {
                        if (isBlack(w.right)) {
                            // Case 3
                            w.left.?.color = .black;
                            w.color = .red;
                            _ = self.rightRotate(w);
                            w = above.right.?;
                        }
                        // Case 4
                        w.color = above.color;
                        above.color = .black;
                        if (w.right) |right| right.color = .black;
                        _ = self.leftRotate(above);
                        x = self.root;
                        x_parent = x.?.parent;
                    }
                } else {
                    // Same as "then" clause with "right" and "left" exchanged.
                    var w = above.left.?;
                    if (w.color == .red) {
                        // Case 1
                        w.color = .black;
                        above.color = .red;
                        _ = self.rightRotate(above);
                        w = above.left.?;
                    }
                    if (isBlack(w.right) and isBlack(w.left)) {
                        // Case 2
                        w.color = .red;
                        x = above;
                        x_parent = above.parent;
                    } else {
                        if (isBlack(w.left)) {
                            // Case 3
                            w.right.?.color = .black;
                            w.color = .red;
                            _ = self.leftRotate(w);
                            w = above.left.?;
                        }
                        // Case 4
                        w.color = above.color;
                        above.color = .black;
                        if (w.left) |left| left.color = .black;
                        _ = self.rightRotate(above);
                        x = self.root;
                        x_parent = x.?.parent;
                    }
                }
            }
            if (x) |node| node.color = .black;
        }
    };
}
