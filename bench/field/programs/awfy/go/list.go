// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: MIT
//
// List, from Are We Fast Yet, in Go.
//
// Ported from benchmarks/Java/src/List.java of https://github.com/smarr/are-we-fast-yet at commit
// 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream license: MIT. This file is changed from those sources: it
// is a port to another language.
//
// The notices of those sources follow as they stand there, each under the files that carry it.
//
// In List.java:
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

//go:build !only || only_list

package main

// Element is one link of a list.
type Element struct {
	val  int
	next *Element
}

func (e *Element) sum() int {
	if e.next == nil {
		return e.val
	}
	return e.val + e.next.sum()
}

func (e *Element) length() int {
	if e.next == nil {
		return 1
	}
	return 1 + e.next.length()
}

// List is Takeuchi's function on linked lists.
type List struct {
	takCount int
}

func (l *List) benchmark() any {
	l.takCount = 0
	result := l.tak(l.makeList(15), l.makeList(10), l.makeList(6))
	return result.length() + result.sum()
}

func (l *List) makeList(length int) *Element {
	if length == 0 {
		return nil
	}
	return &Element{val: length, next: l.makeList(length - 1)}
}

func (l *List) isShorterThan(x *Element, y *Element) bool {
	xTail := x
	yTail := y

	for yTail != nil {
		if xTail == nil {
			return true
		}
		xTail = xTail.next
		yTail = yTail.next
	}
	return false
}

func (l *List) tak(x *Element, y *Element, z *Element) *Element {
	l.takCount++
	if l.isShorterThan(y, x) {
		return l.tak(l.tak(x.next, y, z), l.tak(y.next, z, x), l.tak(z.next, x, y))
	}
	return z
}

func (l *List) verifyResult(result any) bool {
	return 65 == result.(int) && 2809 == l.takCount
}

func (l *List) innerBenchmarkLoop(innerIterations int) bool {
	return defaultInnerBenchmarkLoop(l, innerIterations)
}

func init() {
	programs["List"] = func() Benchmark { return &List{} }
}
