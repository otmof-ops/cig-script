# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: BSD-3-Clause AND MIT
#
# CD, from Are We Fast Yet, in Julia.
#
# Ported from benchmarks/Java/src/CD.java, benchmarks/Java/src/cd/*.java of
# https://github.com/smarr/are-we-fast-yet at commit 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream
# license: the BSD license below (Purdue University, Apple Inc.), MIT for the benchmark class. This file is
# changed from those sources: it is a port to another language.
#
# The notices of those sources follow as they stand there, each under the files that carry it.
#
# In CD.java:
#
# Copyright (c) 2001-2016 Stefan Marr
#
# Permission is hereby granted, free of charge, to any person obtaining a copy
# of this software and associated documentation files (the 'Software'), to deal
# in the Software without restriction, including without limitation the rights
# to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
# copies of the Software, and to permit persons to whom the Software is
# furnished to do so, subject to the following conditions:
#
# The above copyright notice and this permission notice shall be included in
# all copies or substantial portions of the Software.
#
# THE SOFTWARE IS PROVIDED 'AS IS', WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
# IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
# FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
# AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
# LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
# OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
# THE SOFTWARE.
#
# benchmarks/JavaScript/cd.js (the suite's Java files of CD carry no notice; its JavaScript does):
#
# Copyright (c) 2001-2010, Purdue University. All rights reserved.
# Copyright (C) 2015 Apple Inc. All rights reserved.
#
# Redistribution and use in source and binary forms, with or without
# modification, are permitted provided that the following conditions are met:
#  * Redistributions of source code must retain the above copyright
#    notice, this list of conditions and the following disclaimer.
#  * Redistributions in binary form must reproduce the above copyright
#    notice, this list of conditions and the following disclaimer in the
#    documentation and/or other materials provided with the distribution.
#  * Neither the name of the Purdue University nor the
#    names of its contributors may be used to endorse or promote products
#    derived from this software without specific prior written permission.
#
# THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND
# ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
# WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
# DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER BE LIABLE FOR ANY
# DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
# (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
# LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND
# ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
# (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
# SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

include("som.jl")

struct CD <: Benchmark end

function run_cd(::CD, num_aircrafts::Int)
    num_frames = 200

    simulator = Simulator(num_aircrafts)
    detector = CollisionDetector()

    actual_collisions = 0

    for i in 0:(num_frames - 1)
        time = i / 10.0
        collisions = handle_new_frame!(detector, simulate(simulator, time))
        actual_collisions += length(collisions)
    end

    return actual_collisions
end

inner_benchmark_loop(bench::CD, inner_iterations::Int) =
    verify(bench, run_cd(bench, inner_iterations), inner_iterations)

function verify(::CD, actual_collisions::Int, num_aircrafts::Int)
    if num_aircrafts == 1000
        return actual_collisions == 14484
    end
    if num_aircrafts == 500
        return actual_collisions == 14484
    end
    if num_aircrafts == 250
        return actual_collisions == 10830
    end
    if num_aircrafts == 200
        return actual_collisions == 8655
    end
    if num_aircrafts == 100
        return actual_collisions == 4305
    end
    if num_aircrafts == 10
        return actual_collisions == 390
    end
    if num_aircrafts == 2
        return actual_collisions == 42
    end

    println("No verification result for ", num_aircrafts, " found")
    println("Result is: ", actual_collisions)
    return false
end

benchmark(::CD) = error("Should never be reached")

verify_result(::CD, result) = error("Should never be reached")

const MIN_X = 0.0
const MIN_Y = 0.0
const MAX_X = 1000.0
const MAX_Y = 1000.0
const MIN_Z = 0.0
const MAX_Z = 10.0
const PROXIMITY_RADIUS = 1.0
const GOOD_VOXEL_SIZE = PROXIMITY_RADIUS * 2.0

# Positions, call signs, motions and collisions never change after they are made: they are immutable
# structs, which Julia keeps as values.
struct CallSign
    value::Int
end

compare_to(a::CallSign, b::CallSign) = (a.value == b.value) ? 0 : ((a.value < b.value) ? -1 : 1)

struct Vector2D
    x::Float64
    y::Float64
end

plus(a::Vector2D, b::Vector2D) = Vector2D(a.x + b.x, a.y + b.y)

minus(a::Vector2D, b::Vector2D) = Vector2D(a.x - b.x, a.y - b.y)

function compare_to(a::Vector2D, b::Vector2D)
    result = compare_numbers(a.x, b.x)
    if result != 0
        return result
    end
    return compare_numbers(a.y, b.y)
end

function compare_numbers(a::Float64, b::Float64)
    if a == b
        return 0
    end
    if a < b
        return -1
    end
    if a > b
        return 1
    end

    # We say that NaN is smaller than non-NaN.
    if a == a
        return 1
    end
    return -1
end

struct Vector3D
    x::Float64
    y::Float64
    z::Float64
end

plus(a::Vector3D, b::Vector3D) = Vector3D(a.x + b.x, a.y + b.y, a.z + b.z)

minus(a::Vector3D, b::Vector3D) = Vector3D(a.x - b.x, a.y - b.y, a.z - b.z)

dot(a::Vector3D, b::Vector3D) = a.x * b.x + a.y * b.y + a.z * b.z

squared_magnitude(a::Vector3D) = dot(a, a)

magnitude(a::Vector3D) = sqrt(squared_magnitude(a))

times(a::Vector3D, amount::Float64) = Vector3D(a.x * amount, a.y * amount, a.z * amount)

struct Aircraft
    callsign::CallSign
    position::Vector3D
end

struct Collision
    aircraft_a::CallSign
    aircraft_b::CallSign
    position::Vector3D
end

struct Motion
    callsign::CallSign
    pos_one::Vector3D
    pos_two::Vector3D
end

delta(m::Motion) = minus(m.pos_two, m.pos_one)

function find_intersection(self::Motion, other::Motion)
    init1 = self.pos_one
    init2 = other.pos_one
    vec1 = delta(self)
    vec2 = delta(other)
    radius = PROXIMITY_RADIUS

    # this test is not geometrical 3-d intersection test, it takes the fact that the aircraft move
    # into account ; so it is more like a 4d test
    # (it assumes that both of the aircraft have a constant speed over the tested interval)

    # we thus have two points, each of them moving on its line segment at constant speed ; we are looking
    # for times when the distance between these two points is smaller than r

    # vec1 is vector of aircraft 1
    # vec2 is vector of aircraft 2

    # a = (V2 - V1)^T * (V2 - V1)
    a = squared_magnitude(minus(vec2, vec1))

    if a != 0.0
        # we are first looking for instances of time when the planes are exactly r from each other
        # at least one plane is moving ; if the planes are moving in parallel, they do not have constant speed

        # if the planes are moving in parallel, then
        #   if the faster starts behind the slower, we can have 2, 1, or 0 solutions
        #   if the faster plane starts in front of the slower, we can have 0 or 1 solutions

        # if the planes are not moving in parallel, then

        # point P1 = I1 + vV1
        # point P2 = I2 + vV2
        #   - looking for v, such that dist(P1,P2) = || P1 - P2 || = r

        # it follows that || P1 - P2 || = sqrt( < P1-P2, P1-P2 > )
        #   0 = -r^2 + < P1 - P2, P1 - P2 >
        #  from properties of dot product
        #   0 = -r^2 + <I1-I2,I1-I2> + v * 2<I1-I2, V1-V2> + v^2 *<V1-V2,V1-V2>
        #   so we calculate a, b, c - and solve the quadratic equation
        #   0 = c + bv + av^2

        # b = 2 * <I1-I2, V1-V2>
        b = 2.0 * dot(minus(init1, init2), minus(vec1, vec2))

        # c = -r^2 + (I2 - I1)^T * (I2 - I1)
        c = -radius * radius + squared_magnitude(minus(init2, init1))

        discr = b * b - 4.0 * a * c
        if discr < 0.0
            return nothing
        end

        v1 = (-b - sqrt(discr)) / (2.0 * a)
        v2 = (-b + sqrt(discr)) / (2.0 * a)

        if v1 <= v2 && ((v1 <= 1.0 && 1.0 <= v2) || (v1 <= 0.0 && 0.0 <= v2) || (0.0 <= v1 && v2 <= 1.0))
            # Pick a good "time" at which to report the collision.
            if v1 <= 0.0
                # The collision started before this frame. Report it at the start of the frame.
                v = 0.0
            else
                # The collision started during this frame. Report it at that moment.
                v = v1
            end

            result1 = plus(init1, times(vec1, v))
            result2 = plus(init2, times(vec2, v))

            result = times(plus(result1, result2), 0.5)
            if result.x >= MIN_X &&
               result.x <= MAX_X &&
               result.y >= MIN_Y &&
               result.y <= MAX_Y &&
               result.z >= MIN_Z &&
               result.z <= MAX_Z
                return result
            end
        end

        return nothing
    end

    # the planes have the same speeds and are moving in parallel (or they are not moving at all)
    # they  thus have the same distance all the time ; we calculate it from the initial point

    # dist = || i2 - i1 || = sqrt(  ( i2 - i1 )^T * ( i2 - i1 ) )
    dist = magnitude(minus(init2, init1))
    if dist <= radius
        return times(plus(init1, init2), 0.5)
    end

    return nothing
end

struct Simulator
    aircraft::SomVector{CallSign}
end

function Simulator(num_aircraft::Int)
    simulator = Simulator(SomVector{CallSign}())
    for i in 0:(num_aircraft - 1)
        append!(simulator.aircraft, CallSign(i))
    end
    return simulator
end

# The aircraft are read in pairs from place 1; the suite's `i * 3` is of its place counted from 0.
function simulate(simulator::Simulator, time::Float64)
    frame = SomVector{Aircraft}()
    for i in 1:2:length(simulator.aircraft)
        append!(frame, Aircraft(at(simulator.aircraft, i), Vector3D(time, cos(time) * 2 + (i - 1) * 3, 10.0)))
        append!(frame, Aircraft(at(simulator.aircraft, i + 1), Vector3D(time, sin(time) * 2 + (i - 1) * 3, 10.0)))
    end
    return frame
end

@enum Color RED BLACK

mutable struct RbtNode{K, V}
    const key::K
    value::V
    left::Union{Nothing, RbtNode{K, V}}
    right::Union{Nothing, RbtNode{K, V}}
    parent::Union{Nothing, RbtNode{K, V}}
    color::Color
end

RbtNode{K, V}(key::K, value::V) where {K, V} = RbtNode{K, V}(key, value, nothing, nothing, nothing, RED)

function tree_minimum(x::RbtNode)
    current = x
    while current.left !== nothing
        current = current.left
    end
    return current
end

function successor(node::RbtNode)
    x = node
    if x.right !== nothing
        return tree_minimum(x.right)
    end

    y = x.parent
    while y !== nothing && x === y.right
        x = y
        y = y.parent
    end
    return y
end

struct RbtEntry{K, V}
    key::K
    value::V
end

struct InsertResult{K, V}
    is_new_entry::Bool
    new_node::Union{Nothing, RbtNode{K, V}}
    old_value::Union{Nothing, V}
end

mutable struct RedBlackTree{K, V}
    root::Union{Nothing, RbtNode{K, V}}
end

RedBlackTree{K, V}() where {K, V} = RedBlackTree{K, V}(nothing)

function tree_put!(tree::RedBlackTree{K, V}, key::K, value::V) where {K, V}
    insertion_result = tree_insert!(tree, key, value)
    if !insertion_result.is_new_entry
        return insertion_result.old_value
    end

    x = insertion_result.new_node

    while x !== tree.root && x.parent.color == RED
        if x.parent === x.parent.parent.left
            y = x.parent.parent.right
            if y !== nothing && y.color == RED
                # Case 1
                x.parent.color = BLACK
                y.color = BLACK
                x.parent.parent.color = RED
                x = x.parent.parent
            else
                if x === x.parent.right
                    # Case 2
                    x = x.parent
                    left_rotate!(tree, x)
                end

                # Case 3
                x.parent.color = BLACK
                x.parent.parent.color = RED
                right_rotate!(tree, x.parent.parent)
            end
        else
            # Same as "then" clause with "right" and "left" exchanged.
            y = x.parent.parent.left
            if y !== nothing && y.color == RED
                # Case 1
                x.parent.color = BLACK
                y.color = BLACK
                x.parent.parent.color = RED
                x = x.parent.parent
            else
                if x === x.parent.left
                    # Case 2
                    x = x.parent
                    right_rotate!(tree, x)
                end

                # Case 3
                x.parent.color = BLACK
                x.parent.parent.color = RED
                left_rotate!(tree, x.parent.parent)
            end
        end
    end

    tree.root.color = BLACK
    return nothing
end

function tree_remove!(tree::RedBlackTree{K, V}, key::K) where {K, V}
    z = find_node(tree, key)
    if z === nothing
        return nothing
    end

    # Y is the node to be unlinked from the tree.
    if z.left === nothing || z.right === nothing
        y = z
    else
        y = successor(z)
    end

    # Y is guaranteed to be non-null at this point.
    if y.left !== nothing
        x = y.left
    else
        x = y.right
    end

    # X is the child of y which might potentially replace y in the tree. X might be null at
    # this point.
    if x !== nothing
        x.parent = y.parent
        x_parent = x.parent
    else
        x_parent = y.parent
    end

    if y.parent === nothing
        tree.root = x
    else
        if y === y.parent.left
            y.parent.left = x
        else
            y.parent.right = x
        end
    end

    if y !== z
        if y.color == BLACK
            remove_fixup!(tree, x, x_parent)
        end

        y.parent = z.parent
        y.color = z.color
        y.left = z.left
        y.right = z.right

        if z.left !== nothing
            z.left.parent = y
        end
        if z.right !== nothing
            z.right.parent = y
        end
        if z.parent !== nothing
            if z.parent.left === z
                z.parent.left = y
            else
                z.parent.right = y
            end
        else
            tree.root = y
        end
    elseif y.color == BLACK
        remove_fixup!(tree, x, x_parent)
    end

    return z.value
end

function tree_get(tree::RedBlackTree{K, V}, key::K) where {K, V}
    node = find_node(tree, key)
    if node === nothing
        return nothing
    end
    return node.value
end

function tree_for_each(fn, tree::RedBlackTree{K, V}) where {K, V}
    if tree.root === nothing
        return nothing
    end

    current = tree_minimum(tree.root)
    while current !== nothing
        fn(RbtEntry{K, V}(current.key, current.value))
        current = successor(current)
    end
    return nothing
end

function find_node(tree::RedBlackTree{K, V}, key::K) where {K, V}
    current = tree.root
    while current !== nothing
        comparison_result = compare_to(key, current.key)
        if comparison_result == 0
            return current
        end
        if comparison_result < 0
            current = current.left
        else
            current = current.right
        end
    end
    return nothing
end

function tree_insert!(tree::RedBlackTree{K, V}, key::K, value::V) where {K, V}
    y = nothing
    x = tree.root

    while x !== nothing
        y = x
        comparison_result = compare_to(key, x.key)
        if comparison_result < 0
            x = x.left
        elseif comparison_result > 0
            x = x.right
        else
            old_value = x.value
            x.value = value
            return InsertResult{K, V}(false, nothing, old_value)
        end
    end

    z = RbtNode{K, V}(key, value)
    z.parent = y
    if y === nothing
        tree.root = z
    else
        if compare_to(key, y.key) < 0
            y.left = z
        else
            y.right = z
        end
    end
    return InsertResult{K, V}(true, z, nothing)
end

function left_rotate!(tree::RedBlackTree, x::RbtNode)
    y = x.right

    # Turn y's left subtree into x's right subtree.
    x.right = y.left
    if y.left !== nothing
        y.left.parent = x
    end

    # Link x's parent to y.
    y.parent = x.parent
    if x.parent === nothing
        tree.root = y
    else
        if x === x.parent.left
            x.parent.left = y
        else
            x.parent.right = y
        end
    end

    # Put x on y's left.
    y.left = x
    x.parent = y

    return y
end

function right_rotate!(tree::RedBlackTree, y::RbtNode)
    x = y.left

    # Turn x's right subtree into y's left subtree.
    y.left = x.right
    if x.right !== nothing
        x.right.parent = y
    end

    # Link y's parent to x.
    x.parent = y.parent
    if y.parent === nothing
        tree.root = x
    else
        if y === y.parent.left
            y.parent.left = x
        else
            y.parent.right = x
        end
    end

    x.right = y
    y.parent = x

    return x
end

function remove_fixup!(tree::RedBlackTree, x, x_parent)
    while x !== tree.root && (x === nothing || x.color == BLACK)
        if x === x_parent.left
            # Note: the text points out that w cannot be null. The reason is not obvious from
            # simply looking at the code; it comes about from the properties of the red-black
            # tree.
            w = x_parent.right
            if w.color == RED
                # Case 1
                w.color = BLACK
                x_parent.color = RED
                left_rotate!(tree, x_parent)
                w = x_parent.right
            end
            if (w.left === nothing || w.left.color == BLACK) && (w.right === nothing || w.right.color == BLACK)
                # Case 2
                w.color = RED
                x = x_parent
                x_parent = x.parent
            else
                if w.right === nothing || w.right.color == BLACK
                    # Case 3
                    w.left.color = BLACK
                    w.color = RED
                    right_rotate!(tree, w)
                    w = x_parent.right
                end
                # Case 4
                w.color = x_parent.color
                x_parent.color = BLACK
                if w.right !== nothing
                    w.right.color = BLACK
                end
                left_rotate!(tree, x_parent)
                x = tree.root
                x_parent = x.parent
            end
        else
            # Same as "then" clause with "right" and "left" exchanged.
            w = x_parent.left
            if w.color == RED
                # Case 1
                w.color = BLACK
                x_parent.color = RED
                right_rotate!(tree, x_parent)
                w = x_parent.left
            end
            if (w.right === nothing || w.right.color == BLACK) && (w.left === nothing || w.left.color == BLACK)
                # Case 2
                w.color = RED
                x = x_parent
                x_parent = x.parent
            else
                if w.left === nothing || w.left.color == BLACK
                    # Case 3
                    w.right.color = BLACK
                    w.color = RED
                    left_rotate!(tree, w)
                    w = x_parent.left
                end
                # Case 4
                w.color = x_parent.color
                x_parent.color = BLACK
                if w.left !== nothing
                    w.left.color = BLACK
                end
                right_rotate!(tree, x_parent)
                x = tree.root
                x_parent = x.parent
            end
        end
    end
    if x !== nothing
        x.color = BLACK
    end
    return nothing
end

const HORIZONTAL = Vector2D(GOOD_VOXEL_SIZE, 0.0)
const VERTICAL = Vector2D(0.0, GOOD_VOXEL_SIZE)

const MotionList = SomVector{Motion}
const VoxelMap = RedBlackTree{Vector2D, MotionList}
const SeenVoxels = RedBlackTree{Vector2D, Bool}

struct CollisionDetector
    state::RedBlackTree{CallSign, Vector3D}
end

CollisionDetector() = CollisionDetector(RedBlackTree{CallSign, Vector3D}())

function handle_new_frame!(detector::CollisionDetector, frame::SomVector{Aircraft})
    motions = MotionList()
    seen = RedBlackTree{CallSign, Bool}()

    for_each(frame) do aircraft
        old_position = tree_put!(detector.state, aircraft.callsign, aircraft.position)
        new_position = aircraft.position
        tree_put!(seen, aircraft.callsign, true)

        if old_position === nothing
            # Treat newly introduced aircraft as if they were stationary.
            old_position = new_position
        end

        append!(motions, Motion(aircraft.callsign, old_position, new_position))
    end

    # Remove aircraft that are no longer present.
    to_remove = SomVector{CallSign}()
    tree_for_each(detector.state) do e
        if tree_get(seen, e.key) !== true
            append!(to_remove, e.key)
        end
    end

    for_each(e -> tree_remove!(detector.state, e), to_remove)

    all_reduced = reduce_collision_set(motions)
    collisions = SomVector{Collision}()
    for_each(all_reduced) do reduced
        for i in 1:length(reduced)
            motion1 = at(reduced, i)
            for j in (i + 1):length(reduced)
                motion2 = at(reduced, j)
                collision = find_intersection(motion1, motion2)
                if collision !== nothing
                    append!(collisions, Collision(motion1.callsign, motion2.callsign, collision))
                end
            end
        end
    end

    return collisions
end

function is_in_voxel(voxel::Vector2D, motion::Motion)
    if voxel.x > MAX_X || voxel.x < MIN_X || voxel.y > MAX_Y || voxel.y < MIN_Y
        return false
    end

    init = motion.pos_one
    fin = motion.pos_two

    v_s = GOOD_VOXEL_SIZE
    r = PROXIMITY_RADIUS / 2.0

    v_x = voxel.x
    x0 = init.x
    xv = fin.x - init.x

    v_y = voxel.y
    y0 = init.y
    yv = fin.y - init.y

    low_x = (v_x - r - x0) / xv
    high_x = (v_x + v_s + r - x0) / xv

    if xv < 0.0
        tmp = low_x
        low_x = high_x
        high_x = tmp
    end

    low_y = (v_y - r - y0) / yv
    high_y = (v_y + v_s + r - y0) / yv

    if yv < 0.0
        tmp = low_y
        low_y = high_y
        high_y = tmp
    end

    return (
        (
            (xv == 0.0 && v_x <= x0 + r && x0 - r <= v_x + v_s) || # no motion in x
            (low_x <= 1.0 && 1.0 <= high_x) ||
            (low_x <= 0.0 && 0.0 <= high_x) ||
            (0.0 <= low_x && high_x <= 1.0)
        ) &&
        (
            (yv == 0.0 && v_y <= y0 + r && y0 - r <= v_y + v_s) || # no motion in y
            ((low_y <= 1.0 && 1.0 <= high_y) || (low_y <= 0.0 && 0.0 <= high_y) || (0.0 <= low_y && high_y <= 1.0))
        ) &&
        (
            xv == 0.0 ||
            yv == 0.0 || # no motion in x or y or both
            (low_y <= high_x && high_x <= high_y) ||
            (low_y <= low_x && low_x <= high_y) ||
            (low_x <= low_y && high_y <= high_x)
        )
    )
end

function put_into_map!(voxel_map::VoxelMap, voxel::Vector2D, motion::Motion)
    array = tree_get(voxel_map, voxel)
    if array === nothing
        array = MotionList()
        tree_put!(voxel_map, voxel, array)
    end
    append!(array, motion)
    return nothing
end

function recurse!(voxel_map::VoxelMap, seen::SeenVoxels, next_voxel::Vector2D, motion::Motion)
    if !is_in_voxel(next_voxel, motion)
        return nothing
    end

    if tree_put!(seen, next_voxel, true) === true
        return nothing
    end

    put_into_map!(voxel_map, next_voxel, motion)

    recurse!(voxel_map, seen, minus(next_voxel, HORIZONTAL), motion)
    recurse!(voxel_map, seen, plus(next_voxel, HORIZONTAL), motion)
    recurse!(voxel_map, seen, minus(next_voxel, VERTICAL), motion)
    recurse!(voxel_map, seen, plus(next_voxel, VERTICAL), motion)
    recurse!(voxel_map, seen, minus(minus(next_voxel, HORIZONTAL), VERTICAL), motion)
    recurse!(voxel_map, seen, plus(minus(next_voxel, HORIZONTAL), VERTICAL), motion)
    recurse!(voxel_map, seen, minus(plus(next_voxel, HORIZONTAL), VERTICAL), motion)
    recurse!(voxel_map, seen, plus(plus(next_voxel, HORIZONTAL), VERTICAL), motion)
    return nothing
end

function reduce_collision_set(motions::MotionList)
    voxel_map = VoxelMap()
    for_each(motion -> draw_motion_on_voxel_map!(voxel_map, motion), motions)

    result = SomVector{MotionList}()
    tree_for_each(voxel_map) do e
        if length(e.value) > 1
            append!(result, e.value)
        end
    end
    return result
end

function voxel_hash(position::Vector3D)
    x_div = trunc(Int, position.x / GOOD_VOXEL_SIZE)
    y_div = trunc(Int, position.y / GOOD_VOXEL_SIZE)

    x = GOOD_VOXEL_SIZE * x_div
    y = GOOD_VOXEL_SIZE * y_div

    if position.x < 0
        x -= GOOD_VOXEL_SIZE
    end
    if position.y < 0
        y -= GOOD_VOXEL_SIZE
    end

    return Vector2D(x, y)
end

function draw_motion_on_voxel_map!(voxel_map::VoxelMap, motion::Motion)
    seen = SeenVoxels()
    recurse!(voxel_map, seen, voxel_hash(motion.pos_one), motion)
    return nothing
end
