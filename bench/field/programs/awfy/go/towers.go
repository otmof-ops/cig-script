// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: MIT
//
// Towers, from Are We Fast Yet, in Go.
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

//go:build !only || only_towers

package main

// TowersDisk is one disk, and the pile below it.
type TowersDisk struct {
	size int
	next *TowersDisk
}

func (d *TowersDisk) pileSize() int {
	if d.next == nil {
		return 1
	}
	return 1 + d.next.pileSize()
}

// Towers moves thirteen disks from one pile to another.
type Towers struct {
	piles     []*TowersDisk
	movesDone int
}

func (t *Towers) pushDisk(disk *TowersDisk, pile int) {
	top := t.piles[pile]
	if !(top == nil) && (disk.size >= top.size) {
		panic("Cannot put a big disk on a smaller one")
	}

	disk.next = top
	t.piles[pile] = disk
}

func (t *Towers) popDiskFrom(pile int) *TowersDisk {
	top := t.piles[pile]
	if top == nil {
		panic("Attempting to remove a disk from an empty pile")
	}

	t.piles[pile] = top.next
	top.next = nil
	return top
}

func (t *Towers) moveTopDisk(fromPile int, toPile int) {
	t.pushDisk(t.popDiskFrom(fromPile), toPile)
	t.movesDone++
}

func (t *Towers) buildTowerAt(pile int, disks int) {
	for i := disks; i > 0; i-- {
		t.pushDisk(&TowersDisk{size: i}, pile)
	}
}

func (t *Towers) moveDisks(disks int, fromPile int, toPile int) {
	if disks == 1 {
		t.moveTopDisk(fromPile, toPile)
	} else {
		otherPile := (3 - fromPile) - toPile
		t.moveDisks(disks-1, fromPile, otherPile)
		t.moveTopDisk(fromPile, toPile)
		t.moveDisks(disks-1, otherPile, toPile)
	}
}

func (t *Towers) benchmark() any {
	t.piles = make([]*TowersDisk, 3)
	t.buildTowerAt(0, 13)
	t.movesDone = 0
	t.moveDisks(13, 0, 1)
	return t.movesDone
}

func (t *Towers) verifyResult(result any) bool {
	return result.(int) == 8191 &&
		t.piles[0] == nil &&
		t.piles[1] != nil &&
		t.piles[1].pileSize() == 13 &&
		t.piles[2] == nil
}

func (t *Towers) innerBenchmarkLoop(innerIterations int) bool {
	return defaultInnerBenchmarkLoop(t, innerIterations)
}

func init() {
	programs["Towers"] = func() Benchmark { return &Towers{} }
}
