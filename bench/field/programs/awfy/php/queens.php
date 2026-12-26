<?php

// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: MIT
//
// Queens, from Are We Fast Yet, in PHP.
//
// Ported from benchmarks/Java/src/Queens.java of https://github.com/smarr/are-we-fast-yet at commit
// 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream license: MIT. This file is changed from those sources: it
// is a port to another language.
//
// The notices of those sources follow as they stand there, each under the files that carry it.
//
// In Queens.java:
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

final class Queens extends Benchmark
{
    private array $freeMaxs = [];
    private array $freeRows = [];
    private array $freeMins = [];
    private array $queenRows = [];
    private int $count = 0;
    private int $checksum = 0;

    public function benchmark(): mixed
    {
        $this->count = 0;
        $this->checksum = 0;
        $result = true;
        for ($i = 0; $i < 10; $i++) {
            $result = $result && $this->queens();
        }
        return $result;
    }

    private function queens(): bool
    {
        $this->freeRows = array_fill(0, 8, true);
        $this->freeMaxs = array_fill(0, 16, true);
        $this->freeMins = array_fill(0, 16, true);
        $this->queenRows = array_fill(0, 8, -1);

        $result = $this->placeQueen(0);
        $this->checksum = (((($this->checksum * 31) + $this->queenRows[0]) * 31) + $this->queenRows[7]) & 65535;
        return $result;
    }

    private function placeQueen(int $c): bool
    {
        $this->count++;
        for ($r = 0; $r < 8; $r++) {
            if ($this->getRowColumn($r, $c)) {
                $this->queenRows[$r] = $c;
                $this->setRowColumn($r, $c, false);

                if ($c === 7) {
                    return true;
                }

                if ($this->placeQueen($c + 1)) {
                    return true;
                }
                $this->setRowColumn($r, $c, true);
            }
        }
        return false;
    }

    private function getRowColumn(int $r, int $c): bool
    {
        return $this->freeRows[$r] && $this->freeMaxs[$c + $r] && $this->freeMins[$c - $r + 7];
    }

    private function setRowColumn(int $r, int $c, bool $v): void
    {
        $this->freeRows[$r] = $v;
        $this->freeMaxs[$c + $r] = $v;
        $this->freeMins[$c - $r + 7] = $v;
    }

    public function verifyResult(mixed $result): bool
    {
        return $result && 1130 === $this->count && 20884 === $this->checksum;
    }
}
