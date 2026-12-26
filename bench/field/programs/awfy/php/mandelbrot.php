<?php

// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: BSD-3-Clause
//
// Mandelbrot, from Are We Fast Yet, in PHP.
//
// Ported from benchmarks/Java/src/Mandelbrot.java of https://github.com/smarr/are-we-fast-yet at commit
// 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream license: the revised BSD license below. This file is
// changed from those sources: it is a port to another language.
//
// The notices of those sources follow as they stand there, each under the files that carry it.
//
// In Mandelbrot.java:
//
// This benchmark has been modified based on the SOM benchmark.
//
// Copyright (C) 2004-2013 Brent Fulgham
//
// All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//
//   * Redistributions of source code must retain the above copyright notice,
//     this list of conditions and the following disclaimer.
//
//   * Redistributions in binary form must reproduce the above copyright notice,
//     this list of conditions and the following disclaimer in the documentation
//     and/or other materials provided with the distribution.
//
//   * Neither the name of "The Computer Language Benchmarks Game" nor the name
//     of "The Computer Language Shootout Benchmarks" nor the names of its
//     contributors may be used to endorse or promote products derived from this
//     software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE LIABLE
// FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
// DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
// SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
// CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
// OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
// OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

declare(strict_types=1);

require_once __DIR__ . '/benchmark.php';

final class Mandelbrot extends Benchmark
{
    public function innerBenchmarkLoop(int $innerIterations): bool
    {
        return $this->verify($this->mandelbrot($innerIterations), $innerIterations);
    }

    public function benchmark(): mixed
    {
        throw new RuntimeException('Should never be reached');
    }

    public function verifyResult(mixed $result): bool
    {
        throw new RuntimeException('Should never be reached');
    }

    private function verify(int $result, int $innerIterations): bool
    {
        if ($innerIterations === 1) {
            return $result === 128;
        }
        if ($innerIterations === 30) {
            return $result === 13243;
        }
        if ($innerIterations === 50) {
            return $result === 37233;
        }
        if ($innerIterations === 80) {
            return $result === 84972;
        }
        if ($innerIterations === 130) {
            return $result === 232154;
        }
        if ($innerIterations === 220) {
            return $result === 639352;
        }
        if ($innerIterations === 370) {
            return $result === 1785368;
        }
        if ($innerIterations === 500) {
            return $result === 3233055;
        }
        if ($innerIterations === 600) {
            return $result === 4605659;
        }
        if ($innerIterations === 750) {
            return $result === 7201862;
        }
        if ($innerIterations === 1000) {
            return $result === 12761391;
        }
        if ($innerIterations === 1700) {
            return $result === 36933170;
        }
        if ($innerIterations === 2800) {
            return $result === 99817673;
        }

        echo 'No verification result for ' . $innerIterations . " found\n";
        echo 'Result is: ' . $result . "\n";
        return false;
    }

    private function mandelbrot(int $size): int
    {
        $sum = 0;
        $byteAcc = 0;
        $bitNum = 0;

        $y = 0;

        while ($y < $size) {
            $ci = (2.0 * $y / $size) - 1.0;
            $x = 0;

            while ($x < $size) {
                $zrzr = 0.0;
                $zi = 0.0;
                $zizi = 0.0;
                $cr = (2.0 * $x / $size) - 1.5;

                $z = 0;
                $notDone = true;
                $escape = 0;
                while ($notDone && $z < 50) {
                    $zr = $zrzr - $zizi + $cr;
                    $zi = 2.0 * $zr * $zi + $ci;

                    // preserve recalculation
                    $zrzr = $zr * $zr;
                    $zizi = $zi * $zi;

                    if ($zrzr + $zizi > 4.0) {
                        $notDone = false;
                        $escape = 1;
                    }
                    $z += 1;
                }

                $byteAcc = ($byteAcc << 1) + $escape;
                $bitNum += 1;

                // Code is very similar for these cases, but using separate blocks
                // ensures we skip the shifting when it's unnecessary, which is most cases.
                if ($bitNum === 8) {
                    $sum += $byteAcc;
                    $byteAcc = 0;
                    $bitNum = 0;
                } elseif ($x === $size - 1) {
                    $byteAcc <<= (8 - $bitNum);
                    $sum += $byteAcc;
                    $byteAcc = 0;
                    $bitNum = 0;
                }
                $x += 1;
            }
            $y += 1;
        }

        return $sum;
    }
}
