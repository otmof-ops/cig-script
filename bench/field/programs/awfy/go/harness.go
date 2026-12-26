// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: MIT
//
// The harness: one process, one job (NAME SIZE [ROUNDS]), from Are We Fast Yet, in Go.
//
// Ported from benchmarks/Java/src/Harness.java, benchmarks/Java/src/Run.java of
// https://github.com/smarr/are-we-fast-yet at commit 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream
// license: MIT. This file is changed from those sources: it is a port to another language.
//
// The notices of those sources follow as they stand there, each under the files that carry it.
//
// In Harness.java:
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

import (
	"fmt"
	"os"
	"strconv"
	"strings"
	"time"
)

var names = []string{
	"Bounce", "CD", "Havlak", "Json", "List", "Mandelbrot",
	"NBody", "Permute", "Queens", "Sieve", "Storage", "Towers",
}

func benchmarkFromName(name string) Benchmark {
	switch name {
	case "Bounce":
		return &Bounce{}
	case "CD":
		return &CD{}
	case "Havlak":
		return &Havlak{}
	case "Json":
		return &Json{}
	case "List":
		return &List{}
	case "Mandelbrot":
		return &Mandelbrot{}
	case "NBody":
		return &NBody{}
	case "Permute":
		return &Permute{}
	case "Queens":
		return &Queens{}
	case "Sieve":
		return &Sieve{}
	case "Storage":
		return &Storage{}
	case "Towers":
		return &Towers{}
	default:
		return nil
	}
}

func refuse(why string) {
	fmt.Fprintf(os.Stderr, "%s\nusage: awfy NAME SIZE [ROUNDS]\n  NAME is one of: %s\n", why, strings.Join(names, " "))
	os.Exit(2)
}

func count(text string, what string) int {
	value, err := strconv.Atoi(text)
	if err != nil || value < 1 || strings.TrimLeft(text, "0123456789") != "" {
		refuse(what + " is not a whole number above 0: " + text)
	}
	return value
}

// One round: the program's inner loop, timed by the monotonic clock. A panic in it (DeltaBlue and Towers
// report a wrong state that way, as the suite throws) is given back as its text.
func round(bench Benchmark, size int) (ok bool, problem string, took time.Duration) {
	start := time.Now()
	defer func() {
		if r := recover(); r != nil {
			took = time.Since(start)
			ok = false
			problem = fmt.Sprint(r)
		}
	}()
	ok = bench.innerBenchmarkLoop(size)
	took = time.Since(start)
	return ok, "", took
}

// What a failed run got: the program is asked once more, outside every timed round. A program that has its
// own inner loop does not answer here; it has said what it got itself.
func wrong(name string, size int, bench Benchmark, problem string) {
	got := "(its own loop does not give it back)"
	if problem != "" {
		got = "(" + problem + ")"
	} else {
		func() {
			defer func() { _ = recover() }()
			got = fmt.Sprint(bench.benchmark())
		}()
	}
	fmt.Printf("%s %d: wrong result %s\n", name, size, got)
	os.Exit(1)
}

func main() {
	args := os.Args[1:]
	if len(args) < 2 || len(args) > 3 {
		refuse("two or three words are needed")
	}
	name := args[0]
	bench := benchmarkFromName(name)
	if bench == nil {
		refuse("no program of the suite is named " + name)
	}
	size := count(args[1], "SIZE")
	timed := len(args) == 3
	rounds := 1
	if timed {
		rounds = count(args[2], "ROUNDS")
	}

	times := make([]time.Duration, rounds)
	for i := 0; i < rounds; i++ {
		ok, problem, took := round(bench, size)
		times[i] = took
		if !ok {
			wrong(name, size, bench, problem)
		}
	}

	fmt.Printf("%s %d: ok\n", name, size)
	if timed {
		var lines strings.Builder
		for i, took := range times {
			fmt.Fprintf(&lines, "round %d %d\n", i+1, took.Nanoseconds())
		}
		fmt.Fprint(os.Stderr, lines.String())
	}
}
