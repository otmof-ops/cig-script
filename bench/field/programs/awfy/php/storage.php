<?php

// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: MIT
//
// Storage, from Are We Fast Yet, in PHP.
//
// Ported from benchmarks/Java/src/Storage.java of https://github.com/smarr/are-we-fast-yet at commit
// 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream license: MIT. This file is changed from those sources: it
// is a port to another language.
//
// The notices of those sources follow as they stand there, each under the files that carry it.
//
// In Storage.java:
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
require_once __DIR__ . '/som.php';

final class Storage extends Benchmark
{
    private int $count = 0;
    private int $leafSum = 0;

    public function benchmark(): mixed
    {
        $random = new Random();
        $this->count = 0;
        $this->leafSum = 0;
        $this->buildTreeDepth(7, $random);
        return $this->leafSum;
    }

    private function buildTreeDepth(int $depth, Random $random): array
    {
        $this->count++;
        if ($depth === 1) {
            $leaf = array_fill(0, $random->next() % 10 + 1, null);
            $this->leafSum += count($leaf);
            return $leaf;
        } else {
            $arr = array_fill(0, 4, null);
            for ($i = 0; $i < 4; $i++) {
                $arr[$i] = $this->buildTreeDepth($depth - 1, $random);
            }
            return $arr;
        }
    }

    public function verifyResult(mixed $result): bool
    {
        return $result === 22420 && $this->count === 5461;
    }
}
