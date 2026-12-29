// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: MIT
//
// Queens, from Are We Fast Yet, in Go.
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

//go:build !only || only_queens

package main

// Queens places eight queens, ten times.
type Queens struct {
	freeMaxs  []bool
	freeRows  []bool
	freeMins  []bool
	queenRows []int
	count     int
	checksum  int
}

func (q *Queens) benchmark() any {
	q.count = 0
	q.checksum = 0
	result := true
	for i := 0; i < 10; i++ {
		result = result && q.queens()
	}
	return result
}

func filledBools(size int) []bool {
	flags := make([]bool, size)
	for i := range flags {
		flags[i] = true
	}
	return flags
}

func (q *Queens) queens() bool {
	q.freeRows = filledBools(8)
	q.freeMaxs = filledBools(16)
	q.freeMins = filledBools(16)
	q.queenRows = make([]int, 8)
	for i := range q.queenRows {
		q.queenRows[i] = -1
	}

	result := q.placeQueen(0)
	q.checksum = ((((q.checksum * 31) + q.queenRows[0]) * 31) + q.queenRows[7]) & 65535
	return result
}

func (q *Queens) placeQueen(c int) bool {
	q.count++
	for r := 0; r < 8; r++ {
		if q.getRowColumn(r, c) {
			q.queenRows[r] = c
			q.setRowColumn(r, c, false)

			if c == 7 {
				return true
			}

			if q.placeQueen(c + 1) {
				return true
			}
			q.setRowColumn(r, c, true)
		}
	}
	return false
}

func (q *Queens) getRowColumn(r int, c int) bool {
	return q.freeRows[r] && q.freeMaxs[c+r] && q.freeMins[c-r+7]
}

func (q *Queens) setRowColumn(r int, c int, v bool) {
	q.freeRows[r] = v
	q.freeMaxs[c+r] = v
	q.freeMins[c-r+7] = v
}

func (q *Queens) verifyResult(result any) bool {
	return result.(bool) && 1130 == q.count && 20884 == q.checksum
}

func (q *Queens) innerBenchmarkLoop(innerIterations int) bool {
	return defaultInnerBenchmarkLoop(q, innerIterations)
}

func init() {
	programs["Queens"] = func() Benchmark { return &Queens{} }
}
