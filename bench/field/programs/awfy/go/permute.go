// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: MIT
//
// Permute, from Are We Fast Yet, in Go.
//
// Ported from benchmarks/Java/src/Permute.java of https://github.com/smarr/are-we-fast-yet at commit
// 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream license: MIT. This file is changed from those sources: it
// is a port to another language.
//
// The notices of those sources follow as they stand there, each under the files that carry it.
//
// In Permute.java:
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

//go:build !only || only_permute

package main

// Permute makes every order of seven numbers.
type Permute struct {
	count    int
	checksum int
	v        []int
}

func (p *Permute) benchmark() any {
	p.count = 0
	p.checksum = 0
	p.v = []int{0, 1, 2, 3, 4, 5, 6}
	p.permute(7)
	return p.checksum
}

func (p *Permute) permute(n int) {
	p.count++
	if n != 1 {
		p.permute(n - 1)
		for i := n - 2; i >= 0; i-- {
			p.swap(n-1, i)
			p.permute(n - 1)
			p.swap(n-1, i)
		}
	} else {
		p.checksum = ((p.checksum * 31) + p.v[0]) & 65535
	}
}

func (p *Permute) swap(i int, j int) {
	tmp := p.v[i]
	p.v[i] = p.v[j]
	p.v[j] = tmp
}

func (p *Permute) verifyResult(result any) bool {
	return result.(int) == 720 && p.count == 8660
}

func (p *Permute) innerBenchmarkLoop(innerIterations int) bool {
	return defaultInnerBenchmarkLoop(p, innerIterations)
}

func init() {
	programs["Permute"] = func() Benchmark { return &Permute{} }
}
