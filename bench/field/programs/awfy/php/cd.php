<?php

// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: BSD-3-Clause AND MIT
//
// CD, from Are We Fast Yet, in PHP.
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

declare(strict_types=1);

require_once __DIR__ . '/benchmark.php';
require_once __DIR__ . '/som.php';

final class CD extends Benchmark
{
    private function run(int $numAircrafts): int
    {
        $numFrames = 200;

        $simulator = new Simulator($numAircrafts);
        $detector = new CollisionDetector();

        $actualCollisions = 0;

        for ($i = 0; $i < $numFrames; $i++) {
            $time = $i / 10.0;
            $collisions = $detector->handleNewFrame($simulator->simulate($time));
            $actualCollisions += $collisions->size();
        }

        return $actualCollisions;
    }

    public function innerBenchmarkLoop(int $innerIterations): bool
    {
        return $this->verify($this->run($innerIterations), $innerIterations);
    }

    private function verify(int $actualCollisions, int $numAircrafts): bool
    {
        if ($numAircrafts === 1000) {
            return $actualCollisions === 14484;
        }
        if ($numAircrafts === 500) {
            return $actualCollisions === 14484;
        }
        if ($numAircrafts === 250) {
            return $actualCollisions === 10830;
        }
        if ($numAircrafts === 200) {
            return $actualCollisions === 8655;
        }
        if ($numAircrafts === 100) {
            return $actualCollisions === 4305;
        }
        if ($numAircrafts === 10) {
            return $actualCollisions === 390;
        }
        if ($numAircrafts === 2) {
            return $actualCollisions === 42;
        }

        echo 'No verification result for ' . $numAircrafts . " found\n";
        echo 'Result is: ' . $actualCollisions . "\n";
        return false;
    }

    public function benchmark(): mixed
    {
        throw new RuntimeException('Should never be reached');
    }

    public function verifyResult(mixed $result): bool
    {
        throw new RuntimeException('Should never be reached');
    }
}

final class Constants
{
    public const MIN_X = 0.0;
    public const MIN_Y = 0.0;
    public const MAX_X = 1000.0;
    public const MAX_Y = 1000.0;
    public const MIN_Z = 0.0;
    public const MAX_Z = 10.0;
    public const PROXIMITY_RADIUS = 1.0;
    public const GOOD_VOXEL_SIZE = self::PROXIMITY_RADIUS * 2.0;
}

final class Aircraft
{
    public function __construct(public readonly CallSign $callsign, public readonly Vector3D $position)
    {
    }
}

final class CallSign
{
    public function __construct(private readonly int $value)
    {
    }

    public function compareTo(CallSign $other): int
    {
        return ($this->value === $other->value) ? 0 : (($this->value < $other->value) ? -1 : 1);
    }
}

final class Collision
{
    public function __construct(
        public readonly CallSign $aircraftA,
        public readonly CallSign $aircraftB,
        public readonly Vector3D $position,
    ) {
    }
}

final class Vector2D
{
    public function __construct(public readonly float $x, public readonly float $y)
    {
    }

    public function plus(Vector2D $other): Vector2D
    {
        return new Vector2D($this->x + $other->x, $this->y + $other->y);
    }

    public function minus(Vector2D $other): Vector2D
    {
        return new Vector2D($this->x - $other->x, $this->y - $other->y);
    }

    public function compareTo(Vector2D $other): int
    {
        $result = self::compareNumbers($this->x, $other->x);
        if ($result !== 0) {
            return $result;
        }
        return self::compareNumbers($this->y, $other->y);
    }

    private static function compareNumbers(float $a, float $b): int
    {
        if ($a === $b) {
            return 0;
        }
        if ($a < $b) {
            return -1;
        }
        if ($a > $b) {
            return 1;
        }

        // We say that NaN is smaller than non-NaN.
        if ($a === $a) {
            return 1;
        }
        return -1;
    }
}

final class Vector3D
{
    public function __construct(public readonly float $x, public readonly float $y, public readonly float $z)
    {
    }

    public function plus(Vector3D $other): Vector3D
    {
        return new Vector3D($this->x + $other->x, $this->y + $other->y, $this->z + $other->z);
    }

    public function minus(Vector3D $other): Vector3D
    {
        return new Vector3D($this->x - $other->x, $this->y - $other->y, $this->z - $other->z);
    }

    public function dot(Vector3D $other): float
    {
        return $this->x * $other->x + $this->y * $other->y + $this->z * $other->z;
    }

    public function squaredMagnitude(): float
    {
        return $this->dot($this);
    }

    public function magnitude(): float
    {
        return sqrt($this->squaredMagnitude());
    }

    public function times(float $amount): Vector3D
    {
        return new Vector3D($this->x * $amount, $this->y * $amount, $this->z * $amount);
    }
}

final class Motion
{
    public function __construct(
        public readonly CallSign $callsign,
        public readonly Vector3D $posOne,
        public readonly Vector3D $posTwo,
    ) {
    }

    private function delta(): Vector3D
    {
        return $this->posTwo->minus($this->posOne);
    }

    public function findIntersection(Motion $other): ?Vector3D
    {
        $init1 = $this->posOne;
        $init2 = $other->posOne;
        $vec1 = $this->delta();
        $vec2 = $other->delta();
        $radius = Constants::PROXIMITY_RADIUS;

        // this test is not geometrical 3-d intersection test, it takes the fact that the aircraft move
        // into account ; so it is more like a 4d test
        // (it assumes that both of the aircraft have a constant speed over the tested interval)

        // we thus have two points, each of them moving on its line segment at constant speed ; we are looking
        // for times when the distance between these two points is smaller than r

        // vec1 is vector of aircraft 1
        // vec2 is vector of aircraft 2

        // a = (V2 - V1)^T * (V2 - V1)
        $a = $vec2->minus($vec1)->squaredMagnitude();

        if ($a !== 0.0) {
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
            $b = 2.0 * $init1->minus($init2)->dot($vec1->minus($vec2));

            // c = -r^2 + (I2 - I1)^T * (I2 - I1)
            $c = -$radius * $radius + $init2->minus($init1)->squaredMagnitude();

            $discr = $b * $b - 4.0 * $a * $c;
            if ($discr < 0.0) {
                return null;
            }

            $v1 = (-$b - sqrt($discr)) / (2.0 * $a);
            $v2 = (-$b + sqrt($discr)) / (2.0 * $a);

            if (
                $v1 <= $v2
                && (($v1 <= 1.0 && 1.0 <= $v2) || ($v1 <= 0.0 && 0.0 <= $v2) || (0.0 <= $v1 && $v2 <= 1.0))
            ) {
                // Pick a good "time" at which to report the collision.
                if ($v1 <= 0.0) {
                    // The collision started before this frame. Report it at the start of the frame.
                    $v = 0.0;
                } else {
                    // The collision started during this frame. Report it at that moment.
                    $v = $v1;
                }

                $result1 = $init1->plus($vec1->times($v));
                $result2 = $init2->plus($vec2->times($v));

                $result = $result1->plus($result2)->times(0.5);
                if (
                    $result->x >= Constants::MIN_X
                    && $result->x <= Constants::MAX_X
                    && $result->y >= Constants::MIN_Y
                    && $result->y <= Constants::MAX_Y
                    && $result->z >= Constants::MIN_Z
                    && $result->z <= Constants::MAX_Z
                ) {
                    return $result;
                }
            }

            return null;
        }

        // the planes have the same speeds and are moving in parallel (or they are not moving at all)
        // they  thus have the same distance all the time ; we calculate it from the initial point

        // dist = || i2 - i1 || = sqrt(  ( i2 - i1 )^T * ( i2 - i1 ) )
        $dist = $init2->minus($init1)->magnitude();
        if ($dist <= $radius) {
            return $init1->plus($init2)->times(0.5);
        }

        return null;
    }
}

final class Simulator
{
    private readonly Vector $aircraft;

    public function __construct(int $numAircraft)
    {
        $this->aircraft = new Vector();
        for ($i = 0; $i < $numAircraft; $i++) {
            $this->aircraft->append(new CallSign($i));
        }
    }

    public function simulate(float $time): Vector
    {
        $frame = new Vector();
        for ($i = 0; $i < $this->aircraft->size(); $i += 2) {
            $frame->append(
                new Aircraft($this->aircraft->at($i), new Vector3D($time, cos($time) * 2 + $i * 3, 10.0))
            );
            $frame->append(
                new Aircraft($this->aircraft->at($i + 1), new Vector3D($time, sin($time) * 2 + $i * 3, 10.0))
            );
        }
        return $frame;
    }
}

final class CollisionDetector
{
    private readonly RedBlackTree $state;
    private readonly Vector2D $horizontal;
    private readonly Vector2D $vertical;

    public function __construct()
    {
        $this->state = new RedBlackTree();
        $this->horizontal = new Vector2D(Constants::GOOD_VOXEL_SIZE, 0.0);
        $this->vertical = new Vector2D(0.0, Constants::GOOD_VOXEL_SIZE);
    }

    public function handleNewFrame(Vector $frame): Vector
    {
        $motions = new Vector();
        $seen = new RedBlackTree();

        $frame->forEach(function (Aircraft $aircraft) use ($motions, $seen): void {
            $oldPosition = $this->state->put($aircraft->callsign, $aircraft->position);
            $newPosition = $aircraft->position;
            $seen->put($aircraft->callsign, true);

            if ($oldPosition === null) {
                // Treat newly introduced aircraft as if they were stationary.
                $oldPosition = $newPosition;
            }

            $motions->append(new Motion($aircraft->callsign, $oldPosition, $newPosition));
        });

        // Remove aircraft that are no longer present.
        $toRemove = new Vector();
        $this->state->forEach(function (RbtEntry $e) use ($seen, $toRemove): void {
            if (!$seen->get($e->key)) {
                $toRemove->append($e->key);
            }
        });

        $toRemove->forEach(fn (CallSign $e) => $this->state->remove($e));

        $allReduced = $this->reduceCollisionSet($motions);
        $collisions = new Vector();
        $allReduced->forEach(function (Vector $reduced) use ($collisions): void {
            for ($i = 0; $i < $reduced->size(); ++$i) {
                $motion1 = $reduced->at($i);
                for ($j = $i + 1; $j < $reduced->size(); ++$j) {
                    $motion2 = $reduced->at($j);
                    $collision = $motion1->findIntersection($motion2);
                    if ($collision !== null) {
                        $collisions->append(new Collision($motion1->callsign, $motion2->callsign, $collision));
                    }
                }
            }
        });

        return $collisions;
    }

    // Where a motion does not change x (or y), the suite divides by zero and leans on the infinity that IEEE
    // arithmetic gives. PHP's `/` throws DivisionByZeroError; `fdiv` is its division by IEEE's rules.
    private function isInVoxel(Vector2D $voxel, Motion $motion): bool
    {
        if (
            $voxel->x > Constants::MAX_X
            || $voxel->x < Constants::MIN_X
            || $voxel->y > Constants::MAX_Y
            || $voxel->y < Constants::MIN_Y
        ) {
            return false;
        }

        $init = $motion->posOne;
        $fin = $motion->posTwo;

        $v_s = Constants::GOOD_VOXEL_SIZE;
        $r = Constants::PROXIMITY_RADIUS / 2.0;

        $v_x = $voxel->x;
        $x0 = $init->x;
        $xv = $fin->x - $init->x;

        $v_y = $voxel->y;
        $y0 = $init->y;
        $yv = $fin->y - $init->y;

        $low_x = fdiv($v_x - $r - $x0, $xv);
        $high_x = fdiv($v_x + $v_s + $r - $x0, $xv);

        if ($xv < 0.0) {
            $tmp = $low_x;
            $low_x = $high_x;
            $high_x = $tmp;
        }

        $low_y = fdiv($v_y - $r - $y0, $yv);
        $high_y = fdiv($v_y + $v_s + $r - $y0, $yv);

        if ($yv < 0.0) {
            $tmp = $low_y;
            $low_y = $high_y;
            $high_y = $tmp;
        }

        return ((($xv === 0.0 && $v_x <= $x0 + $r && $x0 - $r <= $v_x + $v_s) /* no motion in x */
                || ($low_x <= 1.0 && 1.0 <= $high_x)
                || ($low_x <= 0.0 && 0.0 <= $high_x)
                || (0.0 <= $low_x && $high_x <= 1.0))
            && (($yv === 0.0 && $v_y <= $y0 + $r && $y0 - $r <= $v_y + $v_s) /* no motion in y */
                || (($low_y <= 1.0 && 1.0 <= $high_y)
                    || ($low_y <= 0.0 && 0.0 <= $high_y)
                    || (0.0 <= $low_y && $high_y <= 1.0)))
            && ($xv === 0.0
                || $yv === 0.0
                || /* no motion in x or y or both */ ($low_y <= $high_x && $high_x <= $high_y)
                || ($low_y <= $low_x && $low_x <= $high_y)
                || ($low_x <= $low_y && $high_y <= $high_x)));
    }

    private function putIntoMap(RedBlackTree $voxelMap, Vector2D $voxel, Motion $motion): void
    {
        $array = $voxelMap->get($voxel);
        if ($array === null) {
            $array = new Vector();
            $voxelMap->put($voxel, $array);
        }
        $array->append($motion);
    }

    private function recurse(RedBlackTree $voxelMap, RedBlackTree $seen, Vector2D $nextVoxel, Motion $motion): void
    {
        if (!$this->isInVoxel($nextVoxel, $motion)) {
            return;
        }

        if ($seen->put($nextVoxel, true) === true) {
            return;
        }

        $this->putIntoMap($voxelMap, $nextVoxel, $motion);

        $this->recurse($voxelMap, $seen, $nextVoxel->minus($this->horizontal), $motion);
        $this->recurse($voxelMap, $seen, $nextVoxel->plus($this->horizontal), $motion);
        $this->recurse($voxelMap, $seen, $nextVoxel->minus($this->vertical), $motion);
        $this->recurse($voxelMap, $seen, $nextVoxel->plus($this->vertical), $motion);
        $this->recurse($voxelMap, $seen, $nextVoxel->minus($this->horizontal)->minus($this->vertical), $motion);
        $this->recurse($voxelMap, $seen, $nextVoxel->minus($this->horizontal)->plus($this->vertical), $motion);
        $this->recurse($voxelMap, $seen, $nextVoxel->plus($this->horizontal)->minus($this->vertical), $motion);
        $this->recurse($voxelMap, $seen, $nextVoxel->plus($this->horizontal)->plus($this->vertical), $motion);
    }

    private function reduceCollisionSet(Vector $motions): Vector
    {
        $voxelMap = new RedBlackTree();
        $motions->forEach(fn (Motion $motion) => $this->drawMotionOnVoxelMap($voxelMap, $motion));

        $result = new Vector();
        $voxelMap->forEach(function (RbtEntry $e) use ($result): void {
            if ($e->value->size() > 1) {
                $result->append($e->value);
            }
        });
        return $result;
    }

    private function voxelHash(Vector3D $position): Vector2D
    {
        $xDiv = (int) ($position->x / Constants::GOOD_VOXEL_SIZE);
        $yDiv = (int) ($position->y / Constants::GOOD_VOXEL_SIZE);

        $x = Constants::GOOD_VOXEL_SIZE * $xDiv;
        $y = Constants::GOOD_VOXEL_SIZE * $yDiv;

        if ($position->x < 0) {
            $x -= Constants::GOOD_VOXEL_SIZE;
        }
        if ($position->y < 0) {
            $y -= Constants::GOOD_VOXEL_SIZE;
        }

        return new Vector2D($x, $y);
    }

    private function drawMotionOnVoxelMap(RedBlackTree $voxelMap, Motion $motion): void
    {
        $seen = new RedBlackTree();
        $this->recurse($voxelMap, $seen, $this->voxelHash($motion->posOne), $motion);
    }
}

enum Color
{
    case RED;
    case BLACK;
}

final class RbtNode
{
    public mixed $value;
    public ?RbtNode $left = null;
    public ?RbtNode $right = null;
    public ?RbtNode $parent = null;
    public Color $color = Color::RED;

    public function __construct(public readonly mixed $key, mixed $value)
    {
        $this->value = $value;
    }

    public function successor(): ?RbtNode
    {
        $x = $this;
        if ($x->right !== null) {
            return RedBlackTree::treeMinimum($x->right);
        }

        $y = $x->parent;
        while ($y !== null && $x === $y->right) {
            $x = $y;
            $y = $y->parent;
        }
        return $y;
    }
}

final class RbtEntry
{
    public function __construct(public readonly mixed $key, public readonly mixed $value)
    {
    }
}

final class InsertResult
{
    public function __construct(
        public readonly bool $isNewEntry,
        public readonly ?RbtNode $newNode,
        public readonly mixed $oldValue,
    ) {
    }
}

final class RedBlackTree
{
    private ?RbtNode $root = null;

    public static function treeMinimum(RbtNode $x): RbtNode
    {
        $current = $x;
        while ($current->left !== null) {
            $current = $current->left;
        }
        return $current;
    }

    public function put(mixed $key, mixed $value): mixed
    {
        $insertionResult = $this->treeInsert($key, $value);
        if (!$insertionResult->isNewEntry) {
            return $insertionResult->oldValue;
        }

        $x = $insertionResult->newNode;

        while ($x !== $this->root && $x->parent->color === Color::RED) {
            if ($x->parent === $x->parent->parent->left) {
                $y = $x->parent->parent->right;
                if ($y !== null && $y->color === Color::RED) {
                    // Case 1
                    $x->parent->color = Color::BLACK;
                    $y->color = Color::BLACK;
                    $x->parent->parent->color = Color::RED;
                    $x = $x->parent->parent;
                } else {
                    if ($x === $x->parent->right) {
                        // Case 2
                        $x = $x->parent;
                        $this->leftRotate($x);
                    }

                    // Case 3
                    $x->parent->color = Color::BLACK;
                    $x->parent->parent->color = Color::RED;
                    $this->rightRotate($x->parent->parent);
                }
            } else {
                // Same as "then" clause with "right" and "left" exchanged.
                $y = $x->parent->parent->left;
                if ($y !== null && $y->color === Color::RED) {
                    // Case 1
                    $x->parent->color = Color::BLACK;
                    $y->color = Color::BLACK;
                    $x->parent->parent->color = Color::RED;
                    $x = $x->parent->parent;
                } else {
                    if ($x === $x->parent->left) {
                        // Case 2
                        $x = $x->parent;
                        $this->rightRotate($x);
                    }

                    // Case 3
                    $x->parent->color = Color::BLACK;
                    $x->parent->parent->color = Color::RED;
                    $this->leftRotate($x->parent->parent);
                }
            }
        }

        $this->root->color = Color::BLACK;
        return null;
    }

    public function remove(mixed $key): mixed
    {
        $z = $this->findNode($key);
        if ($z === null) {
            return null;
        }

        // Y is the node to be unlinked from the tree.
        if ($z->left === null || $z->right === null) {
            $y = $z;
        } else {
            $y = $z->successor();
        }

        // Y is guaranteed to be non-null at this point.
        if ($y->left !== null) {
            $x = $y->left;
        } else {
            $x = $y->right;
        }

        // X is the child of y which might potentially replace y in the tree. X might be null at
        // this point.
        if ($x !== null) {
            $x->parent = $y->parent;
            $xParent = $x->parent;
        } else {
            $xParent = $y->parent;
        }

        if ($y->parent === null) {
            $this->root = $x;
        } else {
            if ($y === $y->parent->left) {
                $y->parent->left = $x;
            } else {
                $y->parent->right = $x;
            }
        }

        if ($y !== $z) {
            if ($y->color === Color::BLACK) {
                $this->removeFixup($x, $xParent);
            }

            $y->parent = $z->parent;
            $y->color = $z->color;
            $y->left = $z->left;
            $y->right = $z->right;

            if ($z->left !== null) {
                $z->left->parent = $y;
            }
            if ($z->right !== null) {
                $z->right->parent = $y;
            }
            if ($z->parent !== null) {
                if ($z->parent->left === $z) {
                    $z->parent->left = $y;
                } else {
                    $z->parent->right = $y;
                }
            } else {
                $this->root = $y;
            }
        } elseif ($y->color === Color::BLACK) {
            $this->removeFixup($x, $xParent);
        }

        return $z->value;
    }

    public function get(mixed $key): mixed
    {
        $node = $this->findNode($key);
        if ($node === null) {
            return null;
        }
        return $node->value;
    }

    public function forEach(Closure $fn): void
    {
        if ($this->root === null) {
            return;
        }

        $current = self::treeMinimum($this->root);
        while ($current !== null) {
            $fn(new RbtEntry($current->key, $current->value));
            $current = $current->successor();
        }
    }

    private function findNode(mixed $key): ?RbtNode
    {
        $current = $this->root;
        while ($current !== null) {
            $comparisonResult = $key->compareTo($current->key);
            if ($comparisonResult === 0) {
                return $current;
            }
            if ($comparisonResult < 0) {
                $current = $current->left;
            } else {
                $current = $current->right;
            }
        }
        return null;
    }

    private function treeInsert(mixed $key, mixed $value): InsertResult
    {
        $y = null;
        $x = $this->root;

        while ($x !== null) {
            $y = $x;
            $comparisonResult = $key->compareTo($x->key);
            if ($comparisonResult < 0) {
                $x = $x->left;
            } elseif ($comparisonResult > 0) {
                $x = $x->right;
            } else {
                $oldValue = $x->value;
                $x->value = $value;
                return new InsertResult(false, null, $oldValue);
            }
        }

        $z = new RbtNode($key, $value);
        $z->parent = $y;
        if ($y === null) {
            $this->root = $z;
        } else {
            if ($key->compareTo($y->key) < 0) {
                $y->left = $z;
            } else {
                $y->right = $z;
            }
        }
        return new InsertResult(true, $z, null);
    }

    private function leftRotate(RbtNode $x): RbtNode
    {
        $y = $x->right;

        // Turn y's left subtree into x's right subtree.
        $x->right = $y->left;
        if ($y->left !== null) {
            $y->left->parent = $x;
        }

        // Link x's parent to y.
        $y->parent = $x->parent;
        if ($x->parent === null) {
            $this->root = $y;
        } else {
            if ($x === $x->parent->left) {
                $x->parent->left = $y;
            } else {
                $x->parent->right = $y;
            }
        }

        // Put x on y's left.
        $y->left = $x;
        $x->parent = $y;

        return $y;
    }

    private function rightRotate(RbtNode $y): RbtNode
    {
        $x = $y->left;

        // Turn x's right subtree into y's left subtree.
        $y->left = $x->right;
        if ($x->right !== null) {
            $x->right->parent = $y;
        }

        // Link y's parent to x.
        $x->parent = $y->parent;
        if ($y->parent === null) {
            $this->root = $x;
        } else {
            if ($y === $y->parent->left) {
                $y->parent->left = $x;
            } else {
                $y->parent->right = $x;
            }
        }

        $x->right = $y;
        $y->parent = $x;

        return $x;
    }

    private function removeFixup(?RbtNode $x, ?RbtNode $xParent): void
    {
        while ($x !== $this->root && ($x === null || $x->color === Color::BLACK)) {
            if ($x === $xParent->left) {
                // Note: the text points out that w cannot be null. The reason is not obvious from
                // simply looking at the code; it comes about from the properties of the red-black
                // tree.
                $w = $xParent->right;
                if ($w->color === Color::RED) {
                    // Case 1
                    $w->color = Color::BLACK;
                    $xParent->color = Color::RED;
                    $this->leftRotate($xParent);
                    $w = $xParent->right;
                }
                if (
                    ($w->left === null || $w->left->color === Color::BLACK)
                    && ($w->right === null || $w->right->color === Color::BLACK)
                ) {
                    // Case 2
                    $w->color = Color::RED;
                    $x = $xParent;
                    $xParent = $x->parent;
                } else {
                    if ($w->right === null || $w->right->color === Color::BLACK) {
                        // Case 3
                        $w->left->color = Color::BLACK;
                        $w->color = Color::RED;
                        $this->rightRotate($w);
                        $w = $xParent->right;
                    }
                    // Case 4
                    $w->color = $xParent->color;
                    $xParent->color = Color::BLACK;
                    if ($w->right !== null) {
                        $w->right->color = Color::BLACK;
                    }
                    $this->leftRotate($xParent);
                    $x = $this->root;
                    $xParent = $x->parent;
                }
            } else {
                // Same as "then" clause with "right" and "left" exchanged.
                $w = $xParent->left;
                if ($w->color === Color::RED) {
                    // Case 1
                    $w->color = Color::BLACK;
                    $xParent->color = Color::RED;
                    $this->rightRotate($xParent);
                    $w = $xParent->left;
                }
                if (
                    ($w->right === null || $w->right->color === Color::BLACK)
                    && ($w->left === null || $w->left->color === Color::BLACK)
                ) {
                    // Case 2
                    $w->color = Color::RED;
                    $x = $xParent;
                    $xParent = $x->parent;
                } else {
                    if ($w->left === null || $w->left->color === Color::BLACK) {
                        // Case 3
                        $w->right->color = Color::BLACK;
                        $w->color = Color::RED;
                        $this->leftRotate($w);
                        $w = $xParent->left;
                    }
                    // Case 4
                    $w->color = $xParent->color;
                    $xParent->color = Color::BLACK;
                    if ($w->left !== null) {
                        $w->left->color = Color::BLACK;
                    }
                    $this->rightRotate($xParent);
                    $x = $this->root;
                    $xParent = $x->parent;
                }
            }
        }
        if ($x !== null) {
            $x->color = Color::BLACK;
        }
    }
}
