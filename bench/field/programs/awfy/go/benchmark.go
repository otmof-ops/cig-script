// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: MIT
//
// The Benchmark class, from Are We Fast Yet, in Go.
//
// Ported from benchmarks/Java/src/Benchmark.java of https://github.com/smarr/are-we-fast-yet at commit
// 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream license: MIT. This file is changed from those sources: it
// is a port to another language.
//
// The notices of those sources follow as they stand there, each under the files that carry it.
//
// In Benchmark.java:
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

package main

// Benchmark is the suite's abstract class of that name. Go has no class to inherit the inner loop from, so
// the interface has all three methods, and a program that does not write its own loop calls
// defaultInnerBenchmarkLoop from it.
type Benchmark interface {
	benchmark() any
	verifyResult(result any) bool
	innerBenchmarkLoop(innerIterations int) bool
}

func defaultInnerBenchmarkLoop(b Benchmark, innerIterations int) bool {
	for i := 0; i < innerIterations; i++ {
		if !b.verifyResult(b.benchmark()) {
			return false
		}
	}
	return true
}
