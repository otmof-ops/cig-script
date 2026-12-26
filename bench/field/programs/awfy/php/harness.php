<?php

// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: MIT
//
// The harness: one process, one job (NAME SIZE [ROUNDS]), from Are We Fast Yet, in PHP.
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

declare(strict_types=1);

// A big graph (Havlak) needs more than PHP's default limit of memory; the limit of the run is the launcher's.
ini_set('memory_limit', '-1');

require_once __DIR__ . '/benchmark.php';

const NAMES = [
    'Bounce', 'CD', 'Havlak', 'Json', 'List', 'Mandelbrot',
    'NBody', 'Permute', 'Queens', 'Sieve', 'Storage', 'Towers',
];

function refuse(string $why): never
{
    fwrite(STDERR, $why . "\nusage: harness.php NAME SIZE [ROUNDS]\n  NAME is one of: " . implode(' ', NAMES) . "\n");
    exit(2);
}

function countOf(string $text, string $what): int
{
    if (preg_match('/^[0-9]{1,9}$/', $text) !== 1 || (int) $text < 1) {
        refuse($what . ' is not a whole number above 0: ' . $text);
    }
    return (int) $text;
}

// What a failed run got: the program is asked once more, outside every timed round. A program that has its
// own inner loop does not answer here; it has said what it got itself.
function wrong(string $name, int $size, Benchmark $bench, ?Throwable $error): never
{
    $got = '(its own loop does not give it back)';
    if ($error !== null) {
        $got = '(' . $error->getMessage() . ')';
    } else {
        try {
            $answer = $bench->benchmark();
            if (is_int($answer) || is_float($answer) || is_string($answer)) {
                $got = (string) $answer;
            } elseif (is_bool($answer)) {
                $got = $answer ? 'true' : 'false';
            }
        } catch (Throwable $ignored) {
            // kept as it is
        }
    }
    fwrite(STDOUT, $name . ' ' . $size . ': wrong result ' . $got . "\n");
    exit(1);
}

function main(array $args): void
{
    if (count($args) < 2 || count($args) > 3) {
        refuse('two or three words are needed');
    }
    $name = $args[0];
    if (!in_array($name, NAMES, true)) {
        refuse('no program of the suite is named ' . $name);
    }
    $size = countOf($args[1], 'SIZE');
    $timed = count($args) === 3;
    $rounds = $timed ? countOf($args[2], 'ROUNDS') : 1;

    // `list` is a word of PHP's own, so the class of the List program is ListBenchmark.
    require_once __DIR__ . '/' . strtolower($name) . '.php';
    $class = $name === 'List' ? 'ListBenchmark' : $name;
    $bench = new $class();

    $times = [];
    for ($round = 0; $round < $rounds; $round++) {
        $ok = false;
        $failure = null;
        $start = hrtime(true);
        try {
            $ok = $bench->innerBenchmarkLoop($size);
        } catch (Throwable $error) {
            $failure = $error;
        }
        $times[] = hrtime(true) - $start;
        if ($failure !== null) {
            wrong($name, $size, $bench, $failure);
        }
        if (!$ok) {
            wrong($name, $size, $bench, null);
        }
    }

    fwrite(STDOUT, $name . ' ' . $size . ": ok\n");
    if ($timed) {
        $lines = '';
        foreach ($times as $round => $took) {
            $lines .= 'round ' . ($round + 1) . ' ' . $took . "\n";
        }
        fwrite(STDERR, $lines);
    }
}

main(array_slice($argv, 1));
