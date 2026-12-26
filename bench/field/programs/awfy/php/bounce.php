<?php

// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: MIT
//
// Bounce, from Are We Fast Yet, in PHP.
//
// Ported from benchmarks/Java/src/Bounce.java of https://github.com/smarr/are-we-fast-yet at commit
// 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream license: MIT. This file is changed from those sources: it
// is a port to another language.
//
// The notices of those sources follow as they stand there, each under the files that carry it.
//
// In Bounce.java:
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

final class Ball
{
    private int $x;
    private int $y;
    private int $xVel;
    private int $yVel;

    public function __construct(Random $random)
    {
        $this->x = $random->next() % 500;
        $this->y = $random->next() % 500;
        $this->xVel = ($random->next() % 300) - 150;
        $this->yVel = ($random->next() % 300) - 150;
    }

    public function bounce(): bool
    {
        $xLimit = 500;
        $yLimit = 500;
        $bounced = false;

        $this->x += $this->xVel;
        $this->y += $this->yVel;
        if ($this->x > $xLimit) {
            $this->x = $xLimit;
            $this->xVel = -abs($this->xVel);
            $bounced = true;
        }
        if ($this->x < 0) {
            $this->x = 0;
            $this->xVel = abs($this->xVel);
            $bounced = true;
        }
        if ($this->y > $yLimit) {
            $this->y = $yLimit;
            $this->yVel = -abs($this->yVel);
            $bounced = true;
        }
        if ($this->y < 0) {
            $this->y = 0;
            $this->yVel = abs($this->yVel);
            $bounced = true;
        }
        return $bounced;
    }
}

final class Bounce extends Benchmark
{
    public function benchmark(): mixed
    {
        $random = new Random();

        $ballCount = 100;
        $bounces = 0;
        $balls = array_fill(0, $ballCount, null);
        for ($i = 0; $i < $ballCount; $i++) {
            $balls[$i] = new Ball($random);
        }

        for ($i = 0; $i < 50; $i++) {
            foreach ($balls as $ball) {
                if ($ball->bounce()) {
                    $bounces += 1;
                }
            }
        }
        return $bounces;
    }

    public function verifyResult(mixed $result): bool
    {
        return 1331 === $result;
    }
}
