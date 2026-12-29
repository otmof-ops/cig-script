// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: MIT
//
// Bounce, from Are We Fast Yet, in Go.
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

//go:build !only || only_bounce

package main

// Ball is one ball in a box of 500 by 500.
type Ball struct {
	x    int
	y    int
	xVel int
	yVel int
}

func newBall(random *Random) *Ball {
	b := &Ball{}
	b.x = random.next() % 500
	b.y = random.next() % 500
	b.xVel = (random.next() % 300) - 150
	b.yVel = (random.next() % 300) - 150
	return b
}

func abs(value int) int {
	if value < 0 {
		return -value
	}
	return value
}

func (b *Ball) bounce() bool {
	xLimit := 500
	yLimit := 500
	bounced := false

	b.x += b.xVel
	b.y += b.yVel
	if b.x > xLimit {
		b.x = xLimit
		b.xVel = -abs(b.xVel)
		bounced = true
	}
	if b.x < 0 {
		b.x = 0
		b.xVel = abs(b.xVel)
		bounced = true
	}
	if b.y > yLimit {
		b.y = yLimit
		b.yVel = -abs(b.yVel)
		bounced = true
	}
	if b.y < 0 {
		b.y = 0
		b.yVel = abs(b.yVel)
		bounced = true
	}
	return bounced
}

// Bounce lets a hundred balls move for fifty steps and counts the bounces.
type Bounce struct{}

func (b *Bounce) benchmark() any {
	random := newRandom()

	ballCount := 100
	bounces := 0
	balls := make([]*Ball, ballCount)
	for i := range balls {
		balls[i] = newBall(random)
	}

	for i := 0; i < 50; i++ {
		for _, ball := range balls {
			if ball.bounce() {
				bounces++
			}
		}
	}
	return bounces
}

func (b *Bounce) verifyResult(result any) bool {
	return 1331 == result.(int)
}

func (b *Bounce) innerBenchmarkLoop(innerIterations int) bool {
	return defaultInnerBenchmarkLoop(b, innerIterations)
}

func init() {
	programs["Bounce"] = func() Benchmark { return &Bounce{} }
}
