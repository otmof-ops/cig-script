<?php

// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: MIT
//
// List, from Are We Fast Yet, in PHP.
//
// Ported from benchmarks/Java/src/List.java of https://github.com/smarr/are-we-fast-yet at commit
// 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream license: MIT. This file is changed from those sources: it
// is a port to another language.
//
// The notices of those sources follow as they stand there, each under the files that carry it.
//
// In List.java:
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

require_once __DIR__ . '/benchmark.php';

final class Element
{
    public function __construct(private readonly int $val, private readonly ?Element $next)
    {
    }

    public function sum(): int
    {
        if ($this->next === null) {
            return $this->val;
        } else {
            return $this->val + $this->next->sum();
        }
    }

    public function length(): int
    {
        if ($this->next === null) {
            return 1;
        } else {
            return 1 + $this->next->length();
        }
    }

    public function getNext(): ?Element
    {
        return $this->next;
    }
}

// `list` is a word of PHP's own, so the suite's class List has this name here.
final class ListBenchmark extends Benchmark
{
    private int $takCount = 0;

    public function benchmark(): mixed
    {
        $this->takCount = 0;
        $result = $this->tak($this->makeList(15), $this->makeList(10), $this->makeList(6));
        return $result->length() + $result->sum();
    }

    private function makeList(int $length): ?Element
    {
        if ($length === 0) {
            return null;
        } else {
            return new Element($length, $this->makeList($length - 1));
        }
    }

    private function isShorterThan(?Element $x, ?Element $y): bool
    {
        $xTail = $x;
        $yTail = $y;

        while ($yTail !== null) {
            if ($xTail === null) {
                return true;
            }
            $xTail = $xTail->getNext();
            $yTail = $yTail->getNext();
        }
        return false;
    }

    private function tak(?Element $x, ?Element $y, ?Element $z): ?Element
    {
        $this->takCount += 1;
        if ($this->isShorterThan($y, $x)) {
            return $this->tak(
                $this->tak($x->getNext(), $y, $z),
                $this->tak($y->getNext(), $z, $x),
                $this->tak($z->getNext(), $x, $y)
            );
        } else {
            return $z;
        }
    }

    public function verifyResult(mixed $result): bool
    {
        return 65 === $result && 2809 === $this->takCount;
    }
}
