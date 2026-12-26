// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: BSD-3-Clause AND MIT
//
// CD, from Are We Fast Yet, in Rust.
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

use crate::benchmark::{Benchmark, Outcome};
use crate::som::Vector;
use std::cell::RefCell;
use std::rc::Rc;

// How the suite's objects are held here. Positions, call signs, motions and collisions never change after
// they are made: they are small values that are copied (as the suite's C++ has them). A node of the
// red-black tree is pointed at by its parent and its children at once: the nodes lie in the tree's own
// array and are named by their place in it. A list of motions is in the voxel map and in the result at
// once: it is an `Rc`.

pub struct CD;

impl CD {
    pub fn new() -> CD {
        CD
    }

    fn run(&self, num_aircrafts: usize) -> usize {
        let num_frames = 200;

        let simulator = Simulator::new(num_aircrafts);
        let mut detector = CollisionDetector::new();

        let mut actual_collisions = 0;

        for i in 0..num_frames {
            let time = i as f64 / 10.0;
            let collisions = detector.handle_new_frame(&simulator.simulate(time));
            actual_collisions += collisions.size();
        }

        actual_collisions
    }

    fn verify(&self, actual_collisions: usize, num_aircrafts: i32) -> bool {
        match num_aircrafts {
            1000 => actual_collisions == 14484,
            500 => actual_collisions == 14484,
            250 => actual_collisions == 10830,
            200 => actual_collisions == 8655,
            100 => actual_collisions == 4305,
            10 => actual_collisions == 390,
            2 => actual_collisions == 42,
            _ => {
                println!("No verification result for {} found", num_aircrafts);
                println!("Result is: {}", actual_collisions);
                false
            }
        }
    }
}

impl Benchmark for CD {
    fn inner_benchmark_loop(&mut self, inner_iterations: i32) -> bool {
        self.verify(self.run(inner_iterations as usize), inner_iterations)
    }

    fn benchmark(&mut self) -> Outcome {
        panic!("Should never be reached");
    }

    fn verify_result(&mut self, _result: Outcome) -> bool {
        panic!("Should never be reached");
    }
}

const MIN_X: f64 = 0.0;
const MIN_Y: f64 = 0.0;
const MAX_X: f64 = 1000.0;
const MAX_Y: f64 = 1000.0;
const MIN_Z: f64 = 0.0;
const MAX_Z: f64 = 10.0;
const PROXIMITY_RADIUS: f64 = 1.0;
const GOOD_VOXEL_SIZE: f64 = PROXIMITY_RADIUS * 2.0;

/// A key of the tree: one that can be put in order against another of its kind.
trait CompareTo {
    fn compare_to(&self, other: &Self) -> i32;
}

#[derive(Clone, Copy)]
struct CallSign {
    value: i32,
}

impl CompareTo for CallSign {
    fn compare_to(&self, other: &CallSign) -> i32 {
        if self.value == other.value {
            0
        } else if self.value < other.value {
            -1
        } else {
            1
        }
    }
}

#[derive(Clone, Copy)]
struct Vector2D {
    x: f64,
    y: f64,
}

impl Vector2D {
    fn plus(&self, other: &Vector2D) -> Vector2D {
        Vector2D {
            x: self.x + other.x,
            y: self.y + other.y,
        }
    }

    fn minus(&self, other: &Vector2D) -> Vector2D {
        Vector2D {
            x: self.x - other.x,
            y: self.y - other.y,
        }
    }

    #[allow(clippy::eq_op)]
    fn compare_numbers(a: f64, b: f64) -> i32 {
        if a == b {
            return 0;
        }
        if a < b {
            return -1;
        }
        if a > b {
            return 1;
        }

        // We say that NaN is smaller than non-NaN.
        if a == a {
            return 1;
        }
        -1
    }
}

impl CompareTo for Vector2D {
    fn compare_to(&self, other: &Vector2D) -> i32 {
        let result = Vector2D::compare_numbers(self.x, other.x);
        if result != 0 {
            return result;
        }
        Vector2D::compare_numbers(self.y, other.y)
    }
}

#[derive(Clone, Copy)]
struct Vector3D {
    x: f64,
    y: f64,
    z: f64,
}

impl Vector3D {
    fn plus(&self, other: &Vector3D) -> Vector3D {
        Vector3D {
            x: self.x + other.x,
            y: self.y + other.y,
            z: self.z + other.z,
        }
    }

    fn minus(&self, other: &Vector3D) -> Vector3D {
        Vector3D {
            x: self.x - other.x,
            y: self.y - other.y,
            z: self.z - other.z,
        }
    }

    fn dot(&self, other: &Vector3D) -> f64 {
        self.x * other.x + self.y * other.y + self.z * other.z
    }

    fn squared_magnitude(&self) -> f64 {
        self.dot(self)
    }

    fn magnitude(&self) -> f64 {
        self.squared_magnitude().sqrt()
    }

    fn times(&self, amount: f64) -> Vector3D {
        Vector3D {
            x: self.x * amount,
            y: self.y * amount,
            z: self.z * amount,
        }
    }
}

#[derive(Clone, Copy)]
struct Aircraft {
    callsign: CallSign,
    position: Vector3D,
}

#[derive(Clone, Copy)]
struct Collision {
    aircraft_a: CallSign,
    aircraft_b: CallSign,
    position: Vector3D,
}

#[derive(Clone, Copy)]
struct Motion {
    callsign: CallSign,
    pos_one: Vector3D,
    pos_two: Vector3D,
}

impl Motion {
    fn delta(&self) -> Vector3D {
        self.pos_two.minus(&self.pos_one)
    }

    fn find_intersection(&self, other: &Motion) -> Option<Vector3D> {
        let init1 = self.pos_one;
        let init2 = other.pos_one;
        let vec1 = self.delta();
        let vec2 = other.delta();
        let radius = PROXIMITY_RADIUS;

        // this test is not geometrical 3-d intersection test, it takes the fact that the aircraft move
        // into account ; so it is more like a 4d test
        // (it assumes that both of the aircraft have a constant speed over the tested interval)

        // we thus have two points, each of them moving on its line segment at constant speed ; we are looking
        // for times when the distance between these two points is smaller than r

        // vec1 is vector of aircraft 1
        // vec2 is vector of aircraft 2

        // a = (V2 - V1)^T * (V2 - V1)
        let a = vec2.minus(&vec1).squared_magnitude();

        if a != 0.0 {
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
            let b = 2.0 * init1.minus(&init2).dot(&vec1.minus(&vec2));

            // c = -r^2 + (I2 - I1)^T * (I2 - I1)
            let c = -radius * radius + init2.minus(&init1).squared_magnitude();

            let discr = b * b - 4.0 * a * c;
            if discr < 0.0 {
                return None;
            }

            let v1 = (-b - discr.sqrt()) / (2.0 * a);
            let v2 = (-b + discr.sqrt()) / (2.0 * a);

            if v1 <= v2
                && ((v1 <= 1.0 && 1.0 <= v2)
                    || (v1 <= 0.0 && 0.0 <= v2)
                    || (0.0 <= v1 && v2 <= 1.0))
            {
                // Pick a good "time" at which to report the collision.
                let v = if v1 <= 0.0 {
                    // The collision started before this frame. Report it at the start of the frame.
                    0.0
                } else {
                    // The collision started during this frame. Report it at that moment.
                    v1
                };

                let result1 = init1.plus(&vec1.times(v));
                let result2 = init2.plus(&vec2.times(v));

                let result = result1.plus(&result2).times(0.5);
                if result.x >= MIN_X
                    && result.x <= MAX_X
                    && result.y >= MIN_Y
                    && result.y <= MAX_Y
                    && result.z >= MIN_Z
                    && result.z <= MAX_Z
                {
                    return Some(result);
                }
            }

            return None;
        }

        // the planes have the same speeds and are moving in parallel (or they are not moving at all)
        // they  thus have the same distance all the time ; we calculate it from the initial point

        // dist = || i2 - i1 || = sqrt(  ( i2 - i1 )^T * ( i2 - i1 ) )
        let dist = init2.minus(&init1).magnitude();
        if dist <= radius {
            return Some(init1.plus(&init2).times(0.5));
        }

        None
    }
}

struct Simulator {
    aircraft: Vector<CallSign>,
}

impl Simulator {
    fn new(num_aircraft: usize) -> Simulator {
        let mut aircraft = Vector::new();
        for i in 0..num_aircraft {
            aircraft.append(CallSign { value: i as i32 });
        }
        Simulator { aircraft }
    }

    fn simulate(&self, time: f64) -> Vector<Aircraft> {
        let mut frame = Vector::new();
        let mut i = 0;
        while i < self.aircraft.size() {
            frame.append(Aircraft {
                callsign: *self.aircraft.at(i).expect("a call sign"),
                position: Vector3D {
                    x: time,
                    y: time.cos() * 2.0 + (i * 3) as f64,
                    z: 10.0,
                },
            });
            frame.append(Aircraft {
                callsign: *self.aircraft.at(i + 1).expect("a call sign"),
                position: Vector3D {
                    x: time,
                    y: time.sin() * 2.0 + (i * 3) as f64,
                    z: 10.0,
                },
            });
            i += 2;
        }
        frame
    }
}

type MotionList = Rc<RefCell<Vector<Motion>>>;
type VoxelMap = RedBlackTree<Vector2D, MotionList>;
type SeenVoxels = RedBlackTree<Vector2D, bool>;

const HORIZONTAL: Vector2D = Vector2D {
    x: GOOD_VOXEL_SIZE,
    y: 0.0,
};
const VERTICAL: Vector2D = Vector2D {
    x: 0.0,
    y: GOOD_VOXEL_SIZE,
};

struct CollisionDetector {
    state: RedBlackTree<CallSign, Vector3D>,
}

impl CollisionDetector {
    fn new() -> CollisionDetector {
        CollisionDetector {
            state: RedBlackTree::new(),
        }
    }

    fn handle_new_frame(&mut self, frame: &Vector<Aircraft>) -> Vector<Collision> {
        let mut motions: Vector<Motion> = Vector::new();
        let mut seen: RedBlackTree<CallSign, bool> = RedBlackTree::new();
        let state = &mut self.state;

        frame.for_each(|aircraft| {
            let new_position = aircraft.position;
            let old_position = match state.put(aircraft.callsign, aircraft.position) {
                Some(position) => position,
                // Treat newly introduced aircraft as if they were stationary.
                None => new_position,
            };
            seen.put(aircraft.callsign, true);

            motions.append(Motion {
                callsign: aircraft.callsign,
                pos_one: old_position,
                pos_two: new_position,
            });
        });

        // Remove aircraft that are no longer present.
        let mut to_remove: Vector<CallSign> = Vector::new();
        state.for_each(|e| {
            if !seen.get(&e.key).unwrap_or(false) {
                to_remove.append(e.key);
            }
        });

        to_remove.for_each(|e| {
            state.remove(e);
        });

        let all_reduced = CollisionDetector::reduce_collision_set(&motions);
        let mut collisions: Vector<Collision> = Vector::new();
        all_reduced.for_each(|reduced| {
            let reduced = reduced.borrow();
            for i in 0..reduced.size() {
                let motion1 = reduced.at(i).expect("a motion");
                for j in (i + 1)..reduced.size() {
                    let motion2 = reduced.at(j).expect("a motion");
                    if let Some(collision) = motion1.find_intersection(motion2) {
                        collisions.append(Collision {
                            aircraft_a: motion1.callsign,
                            aircraft_b: motion2.callsign,
                            position: collision,
                        });
                    }
                }
            }
        });

        collisions
    }

    fn is_in_voxel(voxel: &Vector2D, motion: &Motion) -> bool {
        if voxel.x > MAX_X || voxel.x < MIN_X || voxel.y > MAX_Y || voxel.y < MIN_Y {
            return false;
        }

        let init = motion.pos_one;
        let fin = motion.pos_two;

        let v_s = GOOD_VOXEL_SIZE;
        let r = PROXIMITY_RADIUS / 2.0;

        let v_x = voxel.x;
        let x0 = init.x;
        let xv = fin.x - init.x;

        let v_y = voxel.y;
        let y0 = init.y;
        let yv = fin.y - init.y;

        let mut low_x = (v_x - r - x0) / xv;
        let mut high_x = (v_x + v_s + r - x0) / xv;

        if xv < 0.0 {
            std::mem::swap(&mut low_x, &mut high_x);
        }

        let mut low_y = (v_y - r - y0) / yv;
        let mut high_y = (v_y + v_s + r - y0) / yv;

        if yv < 0.0 {
            std::mem::swap(&mut low_y, &mut high_y);
        }

        ((xv == 0.0 && v_x <= x0 + r && x0 - r <= v_x + v_s) /* no motion in x */
            || (low_x <= 1.0 && 1.0 <= high_x)
            || (low_x <= 0.0 && 0.0 <= high_x)
            || (0.0 <= low_x && high_x <= 1.0))
            && ((yv == 0.0 && v_y <= y0 + r && y0 - r <= v_y + v_s) /* no motion in y */
                || ((low_y <= 1.0 && 1.0 <= high_y)
                    || (low_y <= 0.0 && 0.0 <= high_y)
                    || (0.0 <= low_y && high_y <= 1.0)))
            && (xv == 0.0
                || yv == 0.0 /* no motion in x or y or both */
                || (low_y <= high_x && high_x <= high_y)
                || (low_y <= low_x && low_x <= high_y)
                || (low_x <= low_y && high_y <= high_x))
    }

    fn put_into_map(voxel_map: &mut VoxelMap, voxel: Vector2D, motion: Motion) {
        let array = match voxel_map.get(&voxel) {
            Some(array) => array,
            None => {
                let array: MotionList = Rc::new(RefCell::new(Vector::new()));
                voxel_map.put(voxel, array.clone());
                array
            }
        };
        array.borrow_mut().append(motion);
    }

    fn recurse(
        voxel_map: &mut VoxelMap,
        seen: &mut SeenVoxels,
        next_voxel: Vector2D,
        motion: &Motion,
    ) {
        if !CollisionDetector::is_in_voxel(&next_voxel, motion) {
            return;
        }

        if seen.put(next_voxel, true) == Some(true) {
            return;
        }

        CollisionDetector::put_into_map(voxel_map, next_voxel, *motion);

        CollisionDetector::recurse(voxel_map, seen, next_voxel.minus(&HORIZONTAL), motion);
        CollisionDetector::recurse(voxel_map, seen, next_voxel.plus(&HORIZONTAL), motion);
        CollisionDetector::recurse(voxel_map, seen, next_voxel.minus(&VERTICAL), motion);
        CollisionDetector::recurse(voxel_map, seen, next_voxel.plus(&VERTICAL), motion);
        CollisionDetector::recurse(
            voxel_map,
            seen,
            next_voxel.minus(&HORIZONTAL).minus(&VERTICAL),
            motion,
        );
        CollisionDetector::recurse(
            voxel_map,
            seen,
            next_voxel.minus(&HORIZONTAL).plus(&VERTICAL),
            motion,
        );
        CollisionDetector::recurse(
            voxel_map,
            seen,
            next_voxel.plus(&HORIZONTAL).minus(&VERTICAL),
            motion,
        );
        CollisionDetector::recurse(
            voxel_map,
            seen,
            next_voxel.plus(&HORIZONTAL).plus(&VERTICAL),
            motion,
        );
    }

    fn reduce_collision_set(motions: &Vector<Motion>) -> Vector<MotionList> {
        let mut voxel_map: VoxelMap = RedBlackTree::new();
        motions
            .for_each(|motion| CollisionDetector::draw_motion_on_voxel_map(&mut voxel_map, motion));

        let mut result: Vector<MotionList> = Vector::new();
        voxel_map.for_each(|e| {
            if e.value.borrow().size() > 1 {
                result.append(e.value.clone());
            }
        });
        result
    }

    fn voxel_hash(position: &Vector3D) -> Vector2D {
        let x_div = (position.x / GOOD_VOXEL_SIZE) as i32;
        let y_div = (position.y / GOOD_VOXEL_SIZE) as i32;

        let mut x = GOOD_VOXEL_SIZE * x_div as f64;
        let mut y = GOOD_VOXEL_SIZE * y_div as f64;

        if position.x < 0.0 {
            x -= GOOD_VOXEL_SIZE;
        }
        if position.y < 0.0 {
            y -= GOOD_VOXEL_SIZE;
        }

        Vector2D { x, y }
    }

    fn draw_motion_on_voxel_map(voxel_map: &mut VoxelMap, motion: &Motion) {
        let mut seen: SeenVoxels = RedBlackTree::new();
        CollisionDetector::recurse(
            voxel_map,
            &mut seen,
            CollisionDetector::voxel_hash(&motion.pos_one),
            motion,
        );
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Color {
    Red,
    Black,
}

// A node is named by its place in the tree's array; `None` is the suite's null.
type Link = Option<usize>;

struct Node<K, V> {
    key: K,
    value: V,
    left: Link,
    right: Link,
    parent: Link,
    color: Color,
}

struct Entry<K, V> {
    key: K,
    value: V,
}

struct InsertResult<V> {
    is_new_entry: bool,
    new_node: Link,
    old_value: Option<V>,
}

/// The suite's ordered map. A node that is taken out of the tree keeps its place in the array, unused,
/// until the tree is dropped.
struct RedBlackTree<K, V> {
    root: Link,
    nodes: Vec<Node<K, V>>,
}

impl<K: CompareTo + Copy, V: Clone> RedBlackTree<K, V> {
    fn new() -> RedBlackTree<K, V> {
        RedBlackTree {
            root: None,
            nodes: Vec::new(),
        }
    }

    fn tree_minimum(&self, x: usize) -> usize {
        let mut current = x;
        while let Some(left) = self.nodes[current].left {
            current = left;
        }
        current
    }

    fn successor(&self, node: usize) -> Link {
        let mut x = node;
        if let Some(right) = self.nodes[x].right {
            return Some(self.tree_minimum(right));
        }

        let mut y = self.nodes[x].parent;
        while let Some(above) = y {
            if Some(x) != self.nodes[above].right {
                break;
            }
            x = above;
            y = self.nodes[above].parent;
        }
        y
    }

    fn parent(&self, x: usize) -> usize {
        self.nodes[x].parent.expect("a parent")
    }

    fn is_red(&self, x: Link) -> bool {
        match x {
            Some(node) => self.nodes[node].color == Color::Red,
            None => false,
        }
    }

    fn is_black(&self, x: Link) -> bool {
        match x {
            Some(node) => self.nodes[node].color == Color::Black,
            None => true,
        }
    }

    fn put(&mut self, key: K, value: V) -> Option<V> {
        let insertion_result = self.tree_insert(key, value);
        if !insertion_result.is_new_entry {
            return insertion_result.old_value;
        }

        let mut x = insertion_result.new_node.expect("a new node");

        while Some(x) != self.root && self.nodes[self.parent(x)].color == Color::Red {
            let parent = self.parent(x);
            let grandparent = self.parent(parent);
            if Some(parent) == self.nodes[grandparent].left {
                let y = self.nodes[grandparent].right;
                if self.is_red(y) {
                    // Case 1
                    self.nodes[parent].color = Color::Black;
                    self.nodes[y.expect("an uncle")].color = Color::Black;
                    self.nodes[grandparent].color = Color::Red;
                    x = grandparent;
                } else {
                    if Some(x) == self.nodes[parent].right {
                        // Case 2
                        x = parent;
                        self.left_rotate(x);
                    }

                    // Case 3
                    let parent = self.parent(x);
                    let grandparent = self.parent(parent);
                    self.nodes[parent].color = Color::Black;
                    self.nodes[grandparent].color = Color::Red;
                    self.right_rotate(grandparent);
                }
            } else {
                // Same as "then" clause with "right" and "left" exchanged.
                let y = self.nodes[grandparent].left;
                if self.is_red(y) {
                    // Case 1
                    self.nodes[parent].color = Color::Black;
                    self.nodes[y.expect("an uncle")].color = Color::Black;
                    self.nodes[grandparent].color = Color::Red;
                    x = grandparent;
                } else {
                    if Some(x) == self.nodes[parent].left {
                        // Case 2
                        x = parent;
                        self.right_rotate(x);
                    }

                    // Case 3
                    let parent = self.parent(x);
                    let grandparent = self.parent(parent);
                    self.nodes[parent].color = Color::Black;
                    self.nodes[grandparent].color = Color::Red;
                    self.left_rotate(grandparent);
                }
            }
        }

        let root = self.root.expect("a root");
        self.nodes[root].color = Color::Black;
        None
    }

    fn remove(&mut self, key: &K) -> Option<V> {
        let z = match self.find_node(key) {
            Some(z) => z,
            None => return None,
        };

        // Y is the node to be unlinked from the tree.
        let y = if self.nodes[z].left.is_none() || self.nodes[z].right.is_none() {
            z
        } else {
            self.successor(z).expect("a successor")
        };

        // Y is guaranteed to be non-null at this point.
        let x = if self.nodes[y].left.is_some() {
            self.nodes[y].left
        } else {
            self.nodes[y].right
        };

        // X is the child of y which might potentially replace y in the tree. X might be null at
        // this point.
        let y_parent = self.nodes[y].parent;
        if let Some(child) = x {
            self.nodes[child].parent = y_parent;
        }
        let x_parent = y_parent;

        match y_parent {
            None => self.root = x,
            Some(above) => {
                if Some(y) == self.nodes[above].left {
                    self.nodes[above].left = x;
                } else {
                    self.nodes[above].right = x;
                }
            }
        }

        if y != z {
            if self.nodes[y].color == Color::Black {
                self.remove_fixup(x, x_parent);
            }

            let (z_parent, z_color, z_left, z_right) = (
                self.nodes[z].parent,
                self.nodes[z].color,
                self.nodes[z].left,
                self.nodes[z].right,
            );
            self.nodes[y].parent = z_parent;
            self.nodes[y].color = z_color;
            self.nodes[y].left = z_left;
            self.nodes[y].right = z_right;

            if let Some(left) = z_left {
                self.nodes[left].parent = Some(y);
            }
            if let Some(right) = z_right {
                self.nodes[right].parent = Some(y);
            }
            match z_parent {
                Some(above) => {
                    if self.nodes[above].left == Some(z) {
                        self.nodes[above].left = Some(y);
                    } else {
                        self.nodes[above].right = Some(y);
                    }
                }
                None => self.root = Some(y),
            }
        } else if self.nodes[y].color == Color::Black {
            self.remove_fixup(x, x_parent);
        }

        Some(self.nodes[z].value.clone())
    }

    fn get(&self, key: &K) -> Option<V> {
        self.find_node(key)
            .map(|node| self.nodes[node].value.clone())
    }

    fn for_each<F: FnMut(Entry<K, V>)>(&self, mut f: F) {
        let root = match self.root {
            Some(root) => root,
            None => return,
        };

        let mut current = Some(self.tree_minimum(root));
        while let Some(node) = current {
            f(Entry {
                key: self.nodes[node].key,
                value: self.nodes[node].value.clone(),
            });
            current = self.successor(node);
        }
    }

    fn find_node(&self, key: &K) -> Link {
        let mut current = self.root;
        while let Some(node) = current {
            let comparison_result = key.compare_to(&self.nodes[node].key);
            if comparison_result == 0 {
                return Some(node);
            }
            if comparison_result < 0 {
                current = self.nodes[node].left;
            } else {
                current = self.nodes[node].right;
            }
        }
        None
    }

    fn tree_insert(&mut self, key: K, value: V) -> InsertResult<V> {
        let mut y = None;
        let mut x = self.root;

        while let Some(node) = x {
            y = x;
            let comparison_result = key.compare_to(&self.nodes[node].key);
            if comparison_result < 0 {
                x = self.nodes[node].left;
            } else if comparison_result > 0 {
                x = self.nodes[node].right;
            } else {
                let old_value = std::mem::replace(&mut self.nodes[node].value, value);
                return InsertResult {
                    is_new_entry: false,
                    new_node: None,
                    old_value: Some(old_value),
                };
            }
        }

        let z = self.nodes.len();
        self.nodes.push(Node {
            key,
            value,
            left: None,
            right: None,
            parent: y,
            color: Color::Red,
        });
        match y {
            None => self.root = Some(z),
            Some(above) => {
                if key.compare_to(&self.nodes[above].key) < 0 {
                    self.nodes[above].left = Some(z);
                } else {
                    self.nodes[above].right = Some(z);
                }
            }
        }
        InsertResult {
            is_new_entry: true,
            new_node: Some(z),
            old_value: None,
        }
    }

    fn left_rotate(&mut self, x: usize) -> usize {
        let y = self.nodes[x].right.expect("a right child");

        // Turn y's left subtree into x's right subtree.
        let y_left = self.nodes[y].left;
        self.nodes[x].right = y_left;
        if let Some(left) = y_left {
            self.nodes[left].parent = Some(x);
        }

        // Link x's parent to y.
        let x_parent = self.nodes[x].parent;
        self.nodes[y].parent = x_parent;
        match x_parent {
            None => self.root = Some(y),
            Some(above) => {
                if Some(x) == self.nodes[above].left {
                    self.nodes[above].left = Some(y);
                } else {
                    self.nodes[above].right = Some(y);
                }
            }
        }

        // Put x on y's left.
        self.nodes[y].left = Some(x);
        self.nodes[x].parent = Some(y);

        y
    }

    fn right_rotate(&mut self, y: usize) -> usize {
        let x = self.nodes[y].left.expect("a left child");

        // Turn x's right subtree into y's left subtree.
        let x_right = self.nodes[x].right;
        self.nodes[y].left = x_right;
        if let Some(right) = x_right {
            self.nodes[right].parent = Some(y);
        }

        // Link y's parent to x.
        let y_parent = self.nodes[y].parent;
        self.nodes[x].parent = y_parent;
        match y_parent {
            None => self.root = Some(x),
            Some(above) => {
                if Some(y) == self.nodes[above].left {
                    self.nodes[above].left = Some(x);
                } else {
                    self.nodes[above].right = Some(x);
                }
            }
        }

        self.nodes[x].right = Some(y);
        self.nodes[y].parent = Some(x);

        x
    }

    fn remove_fixup(&mut self, start: Link, start_parent: Link) {
        let mut x = start;
        let mut x_parent = start_parent;
        while x != self.root && self.is_black(x) {
            let above = x_parent.expect("a parent");
            if x == self.nodes[above].left {
                // Note: the text points out that w cannot be null. The reason is not obvious from
                // simply looking at the code; it comes about from the properties of the red-black
                // tree.
                let mut w = self.nodes[above].right.expect("a sibling");
                if self.nodes[w].color == Color::Red {
                    // Case 1
                    self.nodes[w].color = Color::Black;
                    self.nodes[above].color = Color::Red;
                    self.left_rotate(above);
                    w = self.nodes[above].right.expect("a sibling");
                }
                if self.is_black(self.nodes[w].left) && self.is_black(self.nodes[w].right) {
                    // Case 2
                    self.nodes[w].color = Color::Red;
                    x = Some(above);
                    x_parent = self.nodes[above].parent;
                } else {
                    if self.is_black(self.nodes[w].right) {
                        // Case 3
                        let w_left = self.nodes[w].left.expect("a left child");
                        self.nodes[w_left].color = Color::Black;
                        self.nodes[w].color = Color::Red;
                        self.right_rotate(w);
                        w = self.nodes[above].right.expect("a sibling");
                    }
                    // Case 4
                    self.nodes[w].color = self.nodes[above].color;
                    self.nodes[above].color = Color::Black;
                    if let Some(w_right) = self.nodes[w].right {
                        self.nodes[w_right].color = Color::Black;
                    }
                    self.left_rotate(above);
                    x = self.root;
                    x_parent = self.nodes[x.expect("a root")].parent;
                }
            } else {
                // Same as "then" clause with "right" and "left" exchanged.
                let mut w = self.nodes[above].left.expect("a sibling");
                if self.nodes[w].color == Color::Red {
                    // Case 1
                    self.nodes[w].color = Color::Black;
                    self.nodes[above].color = Color::Red;
                    self.right_rotate(above);
                    w = self.nodes[above].left.expect("a sibling");
                }
                if self.is_black(self.nodes[w].right) && self.is_black(self.nodes[w].left) {
                    // Case 2
                    self.nodes[w].color = Color::Red;
                    x = Some(above);
                    x_parent = self.nodes[above].parent;
                } else {
                    if self.is_black(self.nodes[w].left) {
                        // Case 3
                        let w_right = self.nodes[w].right.expect("a right child");
                        self.nodes[w_right].color = Color::Black;
                        self.nodes[w].color = Color::Red;
                        self.left_rotate(w);
                        w = self.nodes[above].left.expect("a sibling");
                    }
                    // Case 4
                    self.nodes[w].color = self.nodes[above].color;
                    self.nodes[above].color = Color::Black;
                    if let Some(w_left) = self.nodes[w].left {
                        self.nodes[w_left].color = Color::Black;
                    }
                    self.right_rotate(above);
                    x = self.root;
                    x_parent = self.nodes[x.expect("a root")].parent;
                }
            }
        }
        if let Some(node) = x {
            self.nodes[node].color = Color::Black;
        }
    }
}
