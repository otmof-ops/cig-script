<?php

// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: MIT
//
// The suite's own library: Vector, Set, IdentitySet, Dictionary, IdentityDictionary, Random, from Are We Fast Yet, in PHP.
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

declare(strict_types=1);

// The suite's own small library: Vector, Set, IdentitySet, Dictionary, IdentityDictionary and Random.
//
// PHP's array is used as an array of a fixed size, as the suite asks: it is made with its length
// (`array_fill`) and written by index inside that length; a Vector that needs room makes a longer one
// (`array_pad`, PHP's `Arrays.copyOf`). Nothing is appended with `[]`, and no array is used as a map.
//
// A PHP array is a value: handing it on copies it when it is next written. Every write here goes through
// the property that holds the array, and a closure that fills an array takes it by reference.

const INITIAL_SIZE = 10;
const INITIAL_CAPACITY = 16;

final class NotImplemented extends RuntimeException
{
}

class Vector
{
    private ?array $storage;
    private int $firstIdx = 0;
    private int $lastIdx = 0;

    public static function with(mixed $elem): Vector
    {
        $v = new Vector(1);
        $v->append($elem);
        return $v;
    }

    public function __construct(int $size = 0)
    {
        $this->storage = $size === 0 ? null : array_fill(0, $size, null);
    }

    public function at(int $idx): mixed
    {
        if ($this->storage === null || $idx >= count($this->storage)) {
            return null;
        }
        return $this->storage[$idx];
    }

    public function atPut(int $idx, mixed $val): void
    {
        if ($this->storage === null) {
            $this->storage = array_fill(0, max($idx + 1, INITIAL_SIZE), null);
        } elseif ($idx >= count($this->storage)) {
            $newLength = count($this->storage);
            while ($newLength <= $idx) {
                $newLength *= 2;
            }
            $this->storage = array_pad($this->storage, $newLength, null);
        }
        $this->storage[$idx] = $val;
        if ($this->lastIdx < $idx + 1) {
            $this->lastIdx = $idx + 1;
        }
    }

    public function append(mixed $elem): void
    {
        if ($this->storage === null) {
            $this->storage = array_fill(0, INITIAL_SIZE, null);
        } elseif ($this->lastIdx >= count($this->storage)) {
            $this->storage = array_pad($this->storage, 2 * count($this->storage), null);
        }

        $this->storage[$this->lastIdx] = $elem;
        $this->lastIdx++;
    }

    public function isEmpty(): bool
    {
        return $this->lastIdx === $this->firstIdx;
    }

    public function forEach(Closure $fn): void
    {
        for ($i = $this->firstIdx; $i < $this->lastIdx; $i++) {
            $fn($this->storage[$i]);
        }
    }

    public function hasSome(Closure $fn): bool
    {
        for ($i = $this->firstIdx; $i < $this->lastIdx; $i++) {
            if ($fn($this->storage[$i])) {
                return true;
            }
        }
        return false;
    }

    public function getOne(Closure $fn): mixed
    {
        for ($i = $this->firstIdx; $i < $this->lastIdx; $i++) {
            $e = $this->storage[$i];
            if ($fn($e)) {
                return $e;
            }
        }
        return null;
    }

    public function first(): mixed
    {
        if ($this->isEmpty()) {
            return null;
        }
        return $this->storage[$this->firstIdx];
    }

    public function removeFirst(): mixed
    {
        if ($this->isEmpty()) {
            return null;
        }
        $this->firstIdx++;
        return $this->storage[$this->firstIdx - 1];
    }

    public function remove(mixed $obj): bool
    {
        if ($this->storage === null || $this->isEmpty()) {
            return false;
        }

        $newArray = array_fill(0, $this->capacity(), null);
        $newLast = 0;
        $found = false;

        $this->forEach(function (mixed $it) use ($obj, &$newArray, &$newLast, &$found): void {
            if ($it === $obj) {
                $found = true;
            } else {
                $newArray[$newLast] = $it;
                $newLast++;
            }
        });

        $this->storage = $newArray;
        $this->lastIdx = $newLast;
        $this->firstIdx = 0;
        return $found;
    }

    public function removeAll(): void
    {
        $this->firstIdx = 0;
        $this->lastIdx = 0;
        if ($this->storage !== null) {
            $this->storage = array_fill(0, count($this->storage), null);
        }
    }

    public function size(): int
    {
        return $this->lastIdx - $this->firstIdx;
    }

    public function capacity(): int
    {
        return $this->storage === null ? 0 : count($this->storage);
    }

    public function sort(?Closure $c): void
    {
        if ($this->size() > 0) {
            $this->sortRange($this->firstIdx, $this->lastIdx - 1, $c);
        }
    }

    private function sortRange(int $i, int $j, ?Closure $c): void
    {
        if ($c === null) {
            $this->defaultSort($i, $j);
        }

        $n = $j + 1 - $i;
        if ($n <= 1) {
            return;
        }

        $di = $this->storage[$i];
        $dj = $this->storage[$j];

        if ($c($di, $dj) > 0) {
            $this->swap($i, $j);
            $tt = $di;
            $di = $dj;
            $dj = $tt;
        }

        if ($n > 2) {
            $ij = intdiv($i + $j, 2);
            $dij = $this->storage[$ij];

            if ($c($di, $dij) <= 0) {
                if ($c($dij, $dj) > 0) {
                    $this->swap($j, $ij);
                    $dij = $dj;
                }
            } else {
                $this->swap($i, $ij);
                $dij = $di;
            }

            if ($n > 3) {
                $k = $i;
                $l = $j - 1;

                while (true) {
                    while ($k <= $l && $c($dij, $this->storage[$l]) <= 0) {
                        $l -= 1;
                    }

                    $k += 1;
                    while ($k <= $l && $c($this->storage[$k], $dij) <= 0) {
                        $k += 1;
                    }

                    if ($k > $l) {
                        break;
                    }
                    $this->swap($k, $l);
                }

                $this->sortRange($i, $l, $c);
                $this->sortRange($k, $j, $c);
            }
        }
    }

    // The suite leaves these two unwritten in every language: no program reaches them.
    private function swap(int $i, int $j): never
    {
        throw new NotImplemented();
    }

    private function defaultSort(int $i, int $j): never
    {
        throw new NotImplemented();
    }
}

class Set
{
    private readonly Vector $items;

    public function __construct(int $size = INITIAL_SIZE)
    {
        $this->items = new Vector($size);
    }

    public function size(): int
    {
        return $this->items->size();
    }

    public function forEach(Closure $fn): void
    {
        $this->items->forEach($fn);
    }

    public function hasSome(Closure $fn): bool
    {
        return $this->items->hasSome($fn);
    }

    public function getOne(Closure $fn): mixed
    {
        return $this->items->getOne($fn);
    }

    public function add(mixed $obj): void
    {
        if (!$this->contains($obj)) {
            $this->items->append($obj);
        }
    }

    public function collect(Closure $fn): Vector
    {
        $coll = new Vector();

        $this->forEach(function (mixed $e) use ($coll, $fn): void {
            $coll->append($fn($e));
        });
        return $coll;
    }

    // `==` is PHP's `equals`: for two numbers the same value, for two objects the same properties.
    public function contains(mixed $obj): bool
    {
        return $this->hasSome(fn (mixed $e): bool => $e == $obj);
    }

    public function removeAll(): void
    {
        $this->items->removeAll();
    }
}

final class IdentitySet extends Set
{
    public function contains(mixed $obj): bool
    {
        return $this->hasSome(fn (mixed $e): bool => $e === $obj);
    }
}

interface CustomHash
{
    public function customHash(): int;
}

class DictionaryEntry
{
    public function __construct(
        public readonly int $hash,
        public readonly ?CustomHash $key,
        public mixed $value,
        public ?DictionaryEntry $next,
    ) {
    }

    public function match(int $hash, ?CustomHash $key): bool
    {
        return $this->hash === $hash && $key == $this->key;
    }
}

class Dictionary
{
    private array $buckets;
    private int $size = 0;

    public function __construct(int $size = INITIAL_CAPACITY)
    {
        $this->buckets = array_fill(0, $size, null);
    }

    // The suite's hash is of 32 bits, with an unsigned shift.
    private static function hash(?CustomHash $key): int
    {
        if ($key === null) {
            return 0;
        }
        $hash = $key->customHash() & 0xFFFFFFFF;
        return $hash ^ ($hash >> 16);
    }

    public function size(): int
    {
        return $this->size;
    }

    public function isEmpty(): bool
    {
        return $this->size === 0;
    }

    private function getBucketIdx(int $hash): int
    {
        return (count($this->buckets) - 1) & $hash;
    }

    private function getBucket(int $hash): ?DictionaryEntry
    {
        return $this->buckets[$this->getBucketIdx($hash)];
    }

    public function at(?CustomHash $key): mixed
    {
        $hash = self::hash($key);
        $e = $this->getBucket($hash);

        while ($e !== null) {
            if ($e->match($hash, $key)) {
                return $e->value;
            }
            $e = $e->next;
        }
        return null;
    }

    public function containsKey(?CustomHash $key): bool
    {
        $hash = self::hash($key);
        $e = $this->getBucket($hash);

        while ($e !== null) {
            if ($e->match($hash, $key)) {
                return true;
            }
            $e = $e->next;
        }
        return false;
    }

    public function atPut(?CustomHash $key, mixed $value): void
    {
        $hash = self::hash($key);
        $i = $this->getBucketIdx($hash);

        $current = $this->buckets[$i];

        if ($current === null) {
            $this->buckets[$i] = $this->newEntry($key, $value, $hash);
            $this->size += 1;
        } else {
            $this->insertBucketEntry($key, $value, $hash, $current);
        }

        if ($this->size > count($this->buckets)) {
            $this->resize();
        }
    }

    protected function newEntry(?CustomHash $key, mixed $value, int $hash): DictionaryEntry
    {
        return new DictionaryEntry($hash, $key, $value, null);
    }

    private function insertBucketEntry(?CustomHash $key, mixed $value, int $hash, DictionaryEntry $head): void
    {
        $current = $head;

        while (true) {
            if ($current->match($hash, $key)) {
                $current->value = $value;
                return;
            }
            if ($current->next === null) {
                $this->size += 1;
                $current->next = $this->newEntry($key, $value, $hash);
                return;
            }
            $current = $current->next;
        }
    }

    private function resize(): void
    {
        $oldStorage = $this->buckets;
        $this->buckets = array_fill(0, count($oldStorage) * 2, null);
        $this->transferEntries($oldStorage);
    }

    private function transferEntries(array $oldStorage): void
    {
        $oldLength = count($oldStorage);
        for ($i = 0; $i < $oldLength; ++$i) {
            $current = $oldStorage[$i];
            if ($current !== null) {
                if ($current->next === null) {
                    $this->buckets[$current->hash & (count($this->buckets) - 1)] = $current;
                } else {
                    $this->splitBucket($oldLength, $i, $current);
                }
            }
        }
    }

    private function splitBucket(int $oldLength, int $i, DictionaryEntry $head): void
    {
        $loHead = null;
        $loTail = null;
        $hiHead = null;
        $hiTail = null;
        $current = $head;

        while ($current !== null) {
            if (($current->hash & $oldLength) === 0) {
                if ($loTail === null) {
                    $loHead = $current;
                } else {
                    $loTail->next = $current;
                }
                $loTail = $current;
            } else {
                if ($hiTail === null) {
                    $hiHead = $current;
                } else {
                    $hiTail->next = $current;
                }
                $hiTail = $current;
            }
            $current = $current->next;
        }

        if ($loTail !== null) {
            $loTail->next = null;
            $this->buckets[$i] = $loHead;
        }
        if ($hiTail !== null) {
            $hiTail->next = null;
            $this->buckets[$i + $oldLength] = $hiHead;
        }
    }

    public function removeAll(): void
    {
        $this->buckets = array_fill(0, count($this->buckets), null);
        $this->size = 0;
    }

    public function getKeys(): Vector
    {
        $keys = new Vector($this->size);
        $length = count($this->buckets);
        for ($i = 0; $i < $length; ++$i) {
            $current = $this->buckets[$i];
            while ($current !== null) {
                $keys->append($current->key);
                $current = $current->next;
            }
        }
        return $keys;
    }

    public function getValues(): Vector
    {
        $values = new Vector($this->size);
        $length = count($this->buckets);
        for ($i = 0; $i < $length; ++$i) {
            $current = $this->buckets[$i];
            while ($current !== null) {
                $values->append($current->value);
                $current = $current->next;
            }
        }
        return $values;
    }
}

final class IdEntry extends DictionaryEntry
{
    public function match(int $hash, ?CustomHash $key): bool
    {
        return $this->hash === $hash && $this->key === $key;
    }
}

class IdentityDictionary extends Dictionary
{
    protected function newEntry(?CustomHash $key, mixed $value, int $hash): DictionaryEntry
    {
        return new IdEntry($hash, $key, $value, null);
    }
}

final class Random
{
    private int $seed = 74755;

    public function next(): int
    {
        $this->seed = (($this->seed * 1309) + 13849) & 65535;
        return $this->seed;
    }
}
