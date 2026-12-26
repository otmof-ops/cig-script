<?php

// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: MIT
//
// Towers, from Are We Fast Yet, in PHP.
//
// Ported from benchmarks/Java/src/Towers.java of https://github.com/smarr/are-we-fast-yet at commit
// 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream license: MIT. This file is changed from those sources: it
// is a port to another language.
//
// The notices of those sources follow as they stand there, each under the files that carry it.
//
// In Towers.java:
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

final class TowersDisk
{
    private ?TowersDisk $next = null;

    public function __construct(private readonly int $size)
    {
    }

    public function getSize(): int
    {
        return $this->size;
    }

    public function getNext(): ?TowersDisk
    {
        return $this->next;
    }

    public function setNext(?TowersDisk $value): void
    {
        $this->next = $value;
    }

    public function pileSize(): int
    {
        if ($this->next === null) {
            return 1;
        } else {
            return 1 + $this->next->pileSize();
        }
    }
}

final class Towers extends Benchmark
{
    private array $piles = [];
    private int $movesDone = 0;

    private function pushDisk(TowersDisk $disk, int $pile): void
    {
        $top = $this->piles[$pile];
        if (!($top === null) && ($disk->getSize() >= $top->getSize())) {
            throw new RuntimeException('Cannot put a big disk on a smaller one');
        }

        $disk->setNext($top);
        $this->piles[$pile] = $disk;
    }

    private function popDiskFrom(int $pile): TowersDisk
    {
        $top = $this->piles[$pile];
        if ($top === null) {
            throw new RuntimeException('Attempting to remove a disk from an empty pile');
        }

        $this->piles[$pile] = $top->getNext();
        $top->setNext(null);
        return $top;
    }

    private function moveTopDisk(int $fromPile, int $toPile): void
    {
        $this->pushDisk($this->popDiskFrom($fromPile), $toPile);
        $this->movesDone++;
    }

    private function buildTowerAt(int $pile, int $disks): void
    {
        for ($i = $disks; $i > 0; $i--) {
            $this->pushDisk(new TowersDisk($i), $pile);
        }
    }

    private function moveDisks(int $disks, int $fromPile, int $toPile): void
    {
        if ($disks === 1) {
            $this->moveTopDisk($fromPile, $toPile);
        } else {
            $otherPile = (3 - $fromPile) - $toPile;
            $this->moveDisks($disks - 1, $fromPile, $otherPile);
            $this->moveTopDisk($fromPile, $toPile);
            $this->moveDisks($disks - 1, $otherPile, $toPile);
        }
    }

    public function benchmark(): mixed
    {
        $this->piles = array_fill(0, 3, null);
        $this->buildTowerAt(0, 13);
        $this->movesDone = 0;
        $this->moveDisks(13, 0, 1);
        return $this->movesDone;
    }

    public function verifyResult(mixed $result): bool
    {
        return $result === 8191
            && $this->piles[0] === null
            && $this->piles[1] !== null
            && $this->piles[1]->pileSize() === 13
            && $this->piles[2] === null;
    }
}
