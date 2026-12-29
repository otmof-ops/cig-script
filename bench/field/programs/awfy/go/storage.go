// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: MIT
//
// Storage, from Are We Fast Yet, in Go.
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

//go:build !only || only_storage

package main

// Storage builds a tree of arrays, four wide and seven deep.
type Storage struct {
	count   int
	leafSum int
}

func (s *Storage) benchmark() any {
	random := newRandom()
	s.count = 0
	s.leafSum = 0
	s.buildTreeDepth(7, random)
	return s.leafSum
}

func (s *Storage) buildTreeDepth(depth int, random *Random) any {
	s.count++
	if depth == 1 {
		leaf := make([]any, random.next()%10+1)
		s.leafSum += len(leaf)
		return leaf
	}
	arr := make([]any, 4)
	for i := range arr {
		arr[i] = s.buildTreeDepth(depth-1, random)
	}
	return arr
}

func (s *Storage) verifyResult(result any) bool {
	return result.(int) == 22420 && s.count == 5461
}

func (s *Storage) innerBenchmarkLoop(innerIterations int) bool {
	return defaultInnerBenchmarkLoop(s, innerIterations)
}

func init() {
	programs["Storage"] = func() Benchmark { return &Storage{} }
}
