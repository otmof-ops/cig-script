// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: BSD-3-Clause AND MIT
//
// CD, from Are We Fast Yet, in Go.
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

//go:build !only || only_cd

package main

import (
	"fmt"
	"math"
)

// Go may join a multiplication and an addition into one fused operation, where the processor has one, unless
// the product is converted explicitly (the language's own rule). Every product in this file that is added to
// or taken from something, at once or later, is therefore written `float64(a * b)`: the positions, and with
// them the collisions, are then the same on every machine.

// CD detects the collisions of aircraft over 200 frames of a simulated flight.
type CD struct{}

func (c *CD) run(numAircrafts int) int {
	numFrames := 200

	simulator := newSimulator(numAircrafts)
	detector := newCollisionDetector()

	actualCollisions := 0

	for i := 0; i < numFrames; i++ {
		time := float64(i) / 10.0
		collisions := detector.handleNewFrame(simulator.simulate(time))
		actualCollisions += collisions.size()
	}

	return actualCollisions
}

func (c *CD) innerBenchmarkLoop(innerIterations int) bool {
	return c.verify(c.run(innerIterations), innerIterations)
}

func (c *CD) verify(actualCollisions int, numAircrafts int) bool {
	if numAircrafts == 1000 {
		return actualCollisions == 14484
	}
	if numAircrafts == 500 {
		return actualCollisions == 14484
	}
	if numAircrafts == 250 {
		return actualCollisions == 10830
	}
	if numAircrafts == 200 {
		return actualCollisions == 8655
	}
	if numAircrafts == 100 {
		return actualCollisions == 4305
	}
	if numAircrafts == 10 {
		return actualCollisions == 390
	}
	if numAircrafts == 2 {
		return actualCollisions == 42
	}

	fmt.Printf("No verification result for %d found\n", numAircrafts)
	fmt.Printf("Result is: %d\n", actualCollisions)
	return false
}

func (c *CD) benchmark() any {
	panic("Should never be reached")
}

func (c *CD) verifyResult(_ any) bool {
	panic("Should never be reached")
}

const (
	minX            = 0.0
	minY            = 0.0
	maxX            = 1000.0
	maxY            = 1000.0
	minZ            = 0.0
	maxZ            = 10.0
	proximityRadius = 1.0
	goodVoxelSize   = proximityRadius * 2.0
)

// Aircraft is one aircraft in one frame.
type Aircraft struct {
	callsign *CallSign
	position *Vector3D
}

// CallSign names an aircraft.
type CallSign struct {
	value int
}

func (c *CallSign) compareTo(other *CallSign) int {
	if c.value == other.value {
		return 0
	}
	if c.value < other.value {
		return -1
	}
	return 1
}

// Collision is two aircraft and where they met.
type Collision struct {
	aircraftA *CallSign
	aircraftB *CallSign
	position  *Vector3D
}

// Vector2D is a point of the voxel map.
type Vector2D struct {
	x float64
	y float64
}

func (v *Vector2D) plus(other *Vector2D) *Vector2D {
	return &Vector2D{x: v.x + other.x, y: v.y + other.y}
}

func (v *Vector2D) minus(other *Vector2D) *Vector2D {
	return &Vector2D{x: v.x - other.x, y: v.y - other.y}
}

func (v *Vector2D) compareTo(other *Vector2D) int {
	result := compareNumbers(v.x, other.x)
	if result != 0 {
		return result
	}
	return compareNumbers(v.y, other.y)
}

func compareNumbers(a float64, b float64) int {
	if a == b {
		return 0
	}
	if a < b {
		return -1
	}
	if a > b {
		return 1
	}

	// We say that NaN is smaller than non-NaN.
	if a == a { //nolint:staticcheck // true unless a is not a number
		return 1
	}
	return -1
}

// Vector3D is a position.
type Vector3D struct {
	x float64
	y float64
	z float64
}

func (v *Vector3D) plus(other *Vector3D) *Vector3D {
	return &Vector3D{x: v.x + other.x, y: v.y + other.y, z: v.z + other.z}
}

func (v *Vector3D) minus(other *Vector3D) *Vector3D {
	return &Vector3D{x: v.x - other.x, y: v.y - other.y, z: v.z - other.z}
}

func (v *Vector3D) dot(other *Vector3D) float64 {
	return float64(v.x*other.x) + float64(v.y*other.y) + float64(v.z*other.z)
}

func (v *Vector3D) squaredMagnitude() float64 {
	return v.dot(v)
}

func (v *Vector3D) magnitude() float64 {
	return math.Sqrt(v.squaredMagnitude())
}

func (v *Vector3D) times(amount float64) *Vector3D {
	return &Vector3D{x: float64(v.x * amount), y: float64(v.y * amount), z: float64(v.z * amount)}
}

// Motion is an aircraft's way from one frame to the next.
type Motion struct {
	callsign *CallSign
	posOne   *Vector3D
	posTwo   *Vector3D
}

func (m *Motion) delta() *Vector3D {
	return m.posTwo.minus(m.posOne)
}

func (m *Motion) findIntersection(other *Motion) *Vector3D {
	init1 := m.posOne
	init2 := other.posOne
	vec1 := m.delta()
	vec2 := other.delta()
	radius := proximityRadius

	// this test is not geometrical 3-d intersection test, it takes the fact that the aircraft move
	// into account ; so it is more like a 4d test
	// (it assumes that both of the aircraft have a constant speed over the tested interval)

	// we thus have two points, each of them moving on its line segment at constant speed ; we are looking
	// for times when the distance between these two points is smaller than r

	// vec1 is vector of aircraft 1
	// vec2 is vector of aircraft 2

	// a = (V2 - V1)^T * (V2 - V1)
	a := vec2.minus(vec1).squaredMagnitude()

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
		b := float64(2.0 * init1.minus(init2).dot(vec1.minus(vec2)))

		// c = -r^2 + (I2 - I1)^T * (I2 - I1)
		c := float64(-radius*radius) + init2.minus(init1).squaredMagnitude()

		discr := float64(b*b) - float64(4.0*a*c)
		if discr < 0.0 {
			return nil
		}

		v1 := (-b - math.Sqrt(discr)) / float64(2.0*a)
		v2 := (-b + math.Sqrt(discr)) / float64(2.0*a)

		if v1 <= v2 && ((v1 <= 1.0 && 1.0 <= v2) ||
			(v1 <= 0.0 && 0.0 <= v2) ||
			(0.0 <= v1 && v2 <= 1.0)) {
			// Pick a good "time" at which to report the collision.
			var v float64
			if v1 <= 0.0 {
				// The collision started before this frame. Report it at the start of the frame.
				v = 0.0
			} else {
				// The collision started during this frame. Report it at that moment.
				v = v1
			}

			result1 := init1.plus(vec1.times(v))
			result2 := init2.plus(vec2.times(v))

			result := result1.plus(result2).times(0.5)
			if result.x >= minX &&
				result.x <= maxX &&
				result.y >= minY &&
				result.y <= maxY &&
				result.z >= minZ &&
				result.z <= maxZ {
				return result
			}
		}

		return nil
	}

	// the planes have the same speeds and are moving in parallel (or they are not moving at all)
	// they  thus have the same distance all the time ; we calculate it from the initial point

	// dist = || i2 - i1 || = sqrt(  ( i2 - i1 )^T * ( i2 - i1 ) )
	dist := init2.minus(init1).magnitude()
	if dist <= radius {
		return init1.plus(init2).times(0.5)
	}

	return nil
}

// Simulator says where every aircraft is at a time.
type Simulator struct {
	aircraft *Vector[*CallSign]
}

func newSimulator(numAircraft int) *Simulator {
	s := &Simulator{aircraft: newVector[*CallSign]()}
	for i := 0; i < numAircraft; i++ {
		s.aircraft.append(&CallSign{value: i})
	}
	return s
}

func (s *Simulator) simulate(time float64) *Vector[*Aircraft] {
	frame := newVector[*Aircraft]()
	for i := 0; i < s.aircraft.size(); i += 2 {
		frame.append(&Aircraft{
			callsign: s.aircraft.at(i),
			position: &Vector3D{x: time, y: float64(math.Cos(time)*2) + float64(i*3), z: 10},
		})
		frame.append(&Aircraft{
			callsign: s.aircraft.at(i + 1),
			position: &Vector3D{x: time, y: float64(math.Sin(time)*2) + float64(i*3), z: 10},
		})
	}
	return frame
}

var (
	horizontal = &Vector2D{x: goodVoxelSize, y: 0.0}
	vertical   = &Vector2D{x: 0.0, y: goodVoxelSize}
)

// CollisionDetector keeps where every aircraft was and finds the collisions of a new frame.
type CollisionDetector struct {
	state *RedBlackTree[*CallSign, *Vector3D]
}

func newCollisionDetector() *CollisionDetector {
	return &CollisionDetector{state: newRedBlackTree[*CallSign, *Vector3D]()}
}

func (d *CollisionDetector) handleNewFrame(frame *Vector[*Aircraft]) *Vector[*Collision] {
	motions := newVector[*Motion]()
	seen := newRedBlackTree[*CallSign, bool]()

	frame.forEach(func(aircraft *Aircraft) {
		oldPosition := d.state.put(aircraft.callsign, aircraft.position)
		newPosition := aircraft.position
		seen.put(aircraft.callsign, true)

		if oldPosition == nil {
			// Treat newly introduced aircraft as if they were stationary.
			oldPosition = newPosition
		}

		motions.append(&Motion{callsign: aircraft.callsign, posOne: oldPosition, posTwo: newPosition})
	})

	// Remove aircraft that are no longer present.
	toRemove := newVector[*CallSign]()
	d.state.forEach(func(e *TreeEntry[*CallSign, *Vector3D]) {
		if !seen.get(e.key) {
			toRemove.append(e.key)
		}
	})

	toRemove.forEach(func(e *CallSign) { d.state.remove(e) })

	allReduced := reduceCollisionSet(motions)
	collisions := newVector[*Collision]()
	allReduced.forEach(func(reduced *Vector[*Motion]) {
		for i := 0; i < reduced.size(); i++ {
			motion1 := reduced.at(i)
			for j := i + 1; j < reduced.size(); j++ {
				motion2 := reduced.at(j)
				collision := motion1.findIntersection(motion2)
				if collision != nil {
					collisions.append(&Collision{
						aircraftA: motion1.callsign,
						aircraftB: motion2.callsign,
						position:  collision,
					})
				}
			}
		}
	})

	return collisions
}

func isInVoxel(voxel *Vector2D, motion *Motion) bool {
	if voxel.x > maxX ||
		voxel.x < minX ||
		voxel.y > maxY ||
		voxel.y < minY {
		return false
	}

	init := motion.posOne
	fin := motion.posTwo

	vS := goodVoxelSize
	r := proximityRadius / 2.0

	vX := voxel.x
	x0 := init.x
	xv := fin.x - init.x

	vY := voxel.y
	y0 := init.y
	yv := fin.y - init.y

	lowX := (vX - r - x0) / xv
	highX := (vX + vS + r - x0) / xv

	if xv < 0.0 {
		tmp := lowX
		lowX = highX
		highX = tmp
	}

	lowY := (vY - r - y0) / yv
	highY := (vY + vS + r - y0) / yv

	if yv < 0.0 {
		tmp := lowY
		lowY = highY
		highY = tmp
	}

	return ((xv == 0.0 && vX <= x0+r && x0-r <= vX+vS) /* no motion in x */ ||
		(lowX <= 1.0 && 1.0 <= highX) ||
		(lowX <= 0.0 && 0.0 <= highX) ||
		(0.0 <= lowX && highX <= 1.0)) &&
		((yv == 0.0 && vY <= y0+r && y0-r <= vY+vS) /* no motion in y */ ||
			((lowY <= 1.0 && 1.0 <= highY) ||
				(lowY <= 0.0 && 0.0 <= highY) ||
				(0.0 <= lowY && highY <= 1.0))) &&
		(xv == 0.0 ||
			yv == 0.0 || /* no motion in x or y or both */
			(lowY <= highX && highX <= highY) ||
			(lowY <= lowX && lowX <= highY) ||
			(lowX <= lowY && highY <= highX))
}

func putIntoMap(voxelMap *RedBlackTree[*Vector2D, *Vector[*Motion]], voxel *Vector2D, motion *Motion) {
	array := voxelMap.get(voxel)
	if array == nil {
		array = newVector[*Motion]()
		voxelMap.put(voxel, array)
	}
	array.append(motion)
}

func recurse(
	voxelMap *RedBlackTree[*Vector2D, *Vector[*Motion]],
	seen *RedBlackTree[*Vector2D, bool],
	nextVoxel *Vector2D,
	motion *Motion,
) {
	if !isInVoxel(nextVoxel, motion) {
		return
	}

	if seen.put(nextVoxel, true) {
		return
	}

	putIntoMap(voxelMap, nextVoxel, motion)

	recurse(voxelMap, seen, nextVoxel.minus(horizontal), motion)
	recurse(voxelMap, seen, nextVoxel.plus(horizontal), motion)
	recurse(voxelMap, seen, nextVoxel.minus(vertical), motion)
	recurse(voxelMap, seen, nextVoxel.plus(vertical), motion)
	recurse(voxelMap, seen, nextVoxel.minus(horizontal).minus(vertical), motion)
	recurse(voxelMap, seen, nextVoxel.minus(horizontal).plus(vertical), motion)
	recurse(voxelMap, seen, nextVoxel.plus(horizontal).minus(vertical), motion)
	recurse(voxelMap, seen, nextVoxel.plus(horizontal).plus(vertical), motion)
}

func reduceCollisionSet(motions *Vector[*Motion]) *Vector[*Vector[*Motion]] {
	voxelMap := newRedBlackTree[*Vector2D, *Vector[*Motion]]()
	motions.forEach(func(motion *Motion) { drawMotionOnVoxelMap(voxelMap, motion) })

	result := newVector[*Vector[*Motion]]()
	voxelMap.forEach(func(e *TreeEntry[*Vector2D, *Vector[*Motion]]) {
		if e.value.size() > 1 {
			result.append(e.value)
		}
	})
	return result
}

func voxelHash(position *Vector3D) *Vector2D {
	xDiv := int(position.x / goodVoxelSize)
	yDiv := int(position.y / goodVoxelSize)

	x := float64(goodVoxelSize * float64(xDiv))
	y := float64(goodVoxelSize * float64(yDiv))

	if position.x < 0 {
		x -= goodVoxelSize
	}
	if position.y < 0 {
		y -= goodVoxelSize
	}

	return &Vector2D{x: x, y: y}
}

func drawMotionOnVoxelMap(voxelMap *RedBlackTree[*Vector2D, *Vector[*Motion]], motion *Motion) {
	seen := newRedBlackTree[*Vector2D, bool]()
	recurse(voxelMap, seen, voxelHash(motion.posOne), motion)
}

// Comparable is a key that can be put in order against another of its kind.
type Comparable[K any] interface {
	compareTo(other K) int
}

type treeColor int

const (
	treeRed treeColor = iota
	treeBlack
)

type treeNode[K Comparable[K], V any] struct {
	key    K
	value  V
	left   *treeNode[K, V]
	right  *treeNode[K, V]
	parent *treeNode[K, V]
	color  treeColor
}

func newTreeNode[K Comparable[K], V any](key K, value V) *treeNode[K, V] {
	return &treeNode[K, V]{key: key, value: value, color: treeRed}
}

func treeMinimum[K Comparable[K], V any](x *treeNode[K, V]) *treeNode[K, V] {
	current := x
	for current.left != nil {
		current = current.left
	}
	return current
}

func (n *treeNode[K, V]) successor() *treeNode[K, V] {
	x := n
	if x.right != nil {
		return treeMinimum(x.right)
	}

	y := x.parent
	for y != nil && x == y.right {
		x = y
		y = y.parent
	}
	return y
}

// TreeEntry is a key with its value, as a walk over the tree hands them out.
type TreeEntry[K Comparable[K], V any] struct {
	key   K
	value V
}

type insertResult[K Comparable[K], V any] struct {
	isNewEntry bool
	newNode    *treeNode[K, V]
	oldValue   V
}

// RedBlackTree is the suite's ordered map.
type RedBlackTree[K Comparable[K], V any] struct {
	root *treeNode[K, V]
}

func newRedBlackTree[K Comparable[K], V any]() *RedBlackTree[K, V] {
	return &RedBlackTree[K, V]{root: nil}
}

func (t *RedBlackTree[K, V]) put(key K, value V) V {
	insertionResult := t.treeInsert(key, value)
	if !insertionResult.isNewEntry {
		return insertionResult.oldValue
	}

	x := insertionResult.newNode

	for x != t.root && x.parent.color == treeRed {
		if x.parent == x.parent.parent.left {
			y := x.parent.parent.right
			if y != nil && y.color == treeRed {
				// Case 1
				x.parent.color = treeBlack
				y.color = treeBlack
				x.parent.parent.color = treeRed
				x = x.parent.parent
			} else {
				if x == x.parent.right {
					// Case 2
					x = x.parent
					t.leftRotate(x)
				}

				// Case 3
				x.parent.color = treeBlack
				x.parent.parent.color = treeRed
				t.rightRotate(x.parent.parent)
			}
		} else {
			// Same as "then" clause with "right" and "left" exchanged.
			y := x.parent.parent.left
			if y != nil && y.color == treeRed {
				// Case 1
				x.parent.color = treeBlack
				y.color = treeBlack
				x.parent.parent.color = treeRed
				x = x.parent.parent
			} else {
				if x == x.parent.left {
					// Case 2
					x = x.parent
					t.rightRotate(x)
				}

				// Case 3
				x.parent.color = treeBlack
				x.parent.parent.color = treeRed
				t.leftRotate(x.parent.parent)
			}
		}
	}

	t.root.color = treeBlack
	var none V
	return none
}

func (t *RedBlackTree[K, V]) remove(key K) V {
	z := t.findNode(key)
	if z == nil {
		var none V
		return none
	}

	// Y is the node to be unlinked from the tree.
	var y *treeNode[K, V]
	if z.left == nil || z.right == nil {
		y = z
	} else {
		y = z.successor()
	}

	// Y is guaranteed to be non-null at this point.
	var x *treeNode[K, V]
	if y.left != nil {
		x = y.left
	} else {
		x = y.right
	}

	// X is the child of y which might potentially replace y in the tree. X might be null at
	// this point.
	var xParent *treeNode[K, V]
	if x != nil {
		x.parent = y.parent
		xParent = x.parent
	} else {
		xParent = y.parent
	}

	if y.parent == nil {
		t.root = x
	} else {
		if y == y.parent.left {
			y.parent.left = x
		} else {
			y.parent.right = x
		}
	}

	if y != z {
		if y.color == treeBlack {
			t.removeFixup(x, xParent)
		}

		y.parent = z.parent
		y.color = z.color
		y.left = z.left
		y.right = z.right

		if z.left != nil {
			z.left.parent = y
		}
		if z.right != nil {
			z.right.parent = y
		}
		if z.parent != nil {
			if z.parent.left == z {
				z.parent.left = y
			} else {
				z.parent.right = y
			}
		} else {
			t.root = y
		}
	} else if y.color == treeBlack {
		t.removeFixup(x, xParent)
	}

	return z.value
}

func (t *RedBlackTree[K, V]) get(key K) V {
	node := t.findNode(key)
	if node == nil {
		var none V
		return none
	}
	return node.value
}

func (t *RedBlackTree[K, V]) forEach(fn func(*TreeEntry[K, V])) {
	if t.root == nil {
		return
	}

	current := treeMinimum(t.root)
	for current != nil {
		fn(&TreeEntry[K, V]{key: current.key, value: current.value})
		current = current.successor()
	}
}

func (t *RedBlackTree[K, V]) findNode(key K) *treeNode[K, V] {
	current := t.root
	for current != nil {
		comparisonResult := key.compareTo(current.key)
		if comparisonResult == 0 {
			return current
		}
		if comparisonResult < 0 {
			current = current.left
		} else {
			current = current.right
		}
	}
	return nil
}

func (t *RedBlackTree[K, V]) treeInsert(key K, value V) *insertResult[K, V] {
	var y *treeNode[K, V]
	x := t.root

	for x != nil {
		y = x
		comparisonResult := key.compareTo(x.key)
		if comparisonResult < 0 {
			x = x.left
		} else if comparisonResult > 0 {
			x = x.right
		} else {
			oldValue := x.value
			x.value = value
			return &insertResult[K, V]{isNewEntry: false, newNode: nil, oldValue: oldValue}
		}
	}

	z := newTreeNode(key, value)
	z.parent = y
	if y == nil {
		t.root = z
	} else {
		if key.compareTo(y.key) < 0 {
			y.left = z
		} else {
			y.right = z
		}
	}
	return &insertResult[K, V]{isNewEntry: true, newNode: z}
}

func (t *RedBlackTree[K, V]) leftRotate(x *treeNode[K, V]) *treeNode[K, V] {
	y := x.right

	// Turn y's left subtree into x's right subtree.
	x.right = y.left
	if y.left != nil {
		y.left.parent = x
	}

	// Link x's parent to y.
	y.parent = x.parent
	if x.parent == nil {
		t.root = y
	} else {
		if x == x.parent.left {
			x.parent.left = y
		} else {
			x.parent.right = y
		}
	}

	// Put x on y's left.
	y.left = x
	x.parent = y

	return y
}

func (t *RedBlackTree[K, V]) rightRotate(y *treeNode[K, V]) *treeNode[K, V] {
	x := y.left

	// Turn x's right subtree into y's left subtree.
	y.left = x.right
	if x.right != nil {
		x.right.parent = y
	}

	// Link y's parent to x.
	x.parent = y.parent
	if y.parent == nil {
		t.root = x
	} else {
		if y == y.parent.left {
			y.parent.left = x
		} else {
			y.parent.right = x
		}
	}

	x.right = y
	y.parent = x

	return x
}

func (t *RedBlackTree[K, V]) removeFixup(x *treeNode[K, V], xParent *treeNode[K, V]) {
	for x != t.root && (x == nil || x.color == treeBlack) {
		if x == xParent.left {
			// Note: the text points out that w cannot be null. The reason is not obvious from
			// simply looking at the code; it comes about from the properties of the red-black
			// tree.
			w := xParent.right
			if w.color == treeRed {
				// Case 1
				w.color = treeBlack
				xParent.color = treeRed
				t.leftRotate(xParent)
				w = xParent.right
			}
			if (w.left == nil || w.left.color == treeBlack) &&
				(w.right == nil || w.right.color == treeBlack) {
				// Case 2
				w.color = treeRed
				x = xParent
				xParent = x.parent
			} else {
				if w.right == nil || w.right.color == treeBlack {
					// Case 3
					w.left.color = treeBlack
					w.color = treeRed
					t.rightRotate(w)
					w = xParent.right
				}
				// Case 4
				w.color = xParent.color
				xParent.color = treeBlack
				if w.right != nil {
					w.right.color = treeBlack
				}
				t.leftRotate(xParent)
				x = t.root
				xParent = x.parent
			}
		} else {
			// Same as "then" clause with "right" and "left" exchanged.
			w := xParent.left
			if w.color == treeRed {
				// Case 1
				w.color = treeBlack
				xParent.color = treeRed
				t.rightRotate(xParent)
				w = xParent.left
			}
			if (w.right == nil || w.right.color == treeBlack) &&
				(w.left == nil || w.left.color == treeBlack) {
				// Case 2
				w.color = treeRed
				x = xParent
				xParent = x.parent
			} else {
				if w.left == nil || w.left.color == treeBlack {
					// Case 3
					w.right.color = treeBlack
					w.color = treeRed
					t.leftRotate(w)
					w = xParent.left
				}
				// Case 4
				w.color = xParent.color
				xParent.color = treeBlack
				if w.left != nil {
					w.left.color = treeBlack
				}
				t.rightRotate(xParent)
				x = t.root
				xParent = x.parent
			}
		}
	}
	if x != nil {
		x.color = treeBlack
	}
}

func init() {
	programs["CD"] = func() Benchmark { return &CD{} }
}
