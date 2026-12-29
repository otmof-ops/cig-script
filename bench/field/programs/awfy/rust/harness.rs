// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: MIT
//
// The harness: one process, one job (NAME SIZE [ROUNDS]), from Are We Fast Yet, in Rust.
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

// All twelve programs are in a plain build, and one with `--cfg only --cfg only_sieve`, the way anybody builds a
// program of theirs.
#![allow(dead_code)]
#![allow(unexpected_cfgs)]

mod benchmark;
#[cfg(any(not(only), only_bounce))]
mod bounce;
#[cfg(any(not(only), only_cd))]
mod cd;
#[cfg(any(not(only), only_havlak))]
mod havlak;
#[cfg(any(not(only), only_json))]
mod json;
#[cfg(any(not(only), only_list))]
mod list;
#[cfg(any(not(only), only_mandelbrot))]
mod mandelbrot;
#[cfg(any(not(only), only_nbody))]
mod nbody;
#[cfg(any(not(only), only_permute))]
mod permute;
#[cfg(any(not(only), only_queens))]
mod queens;
#[cfg(any(not(only), only_sieve))]
mod sieve;
mod som;
#[cfg(any(not(only), only_storage))]
mod storage;
#[cfg(any(not(only), only_towers))]
mod towers;

use benchmark::Benchmark;
use std::any::Any;
use std::io::Write;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::time::Instant;

const NAMES: [&str; 12] = [
    "Bounce",
    "CD",
    "Havlak",
    "Json",
    "List",
    "Mandelbrot",
    "NBody",
    "Permute",
    "Queens",
    "Sieve",
    "Storage",
    "Towers",
];

fn benchmark_from_name(name: &str) -> Option<Box<dyn Benchmark>> {
    match name {
        #[cfg(any(not(only), only_bounce))]
        "Bounce" => Some(Box::new(bounce::Bounce::new())),
        #[cfg(any(not(only), only_cd))]
        "CD" => Some(Box::new(cd::CD::new())),
        #[cfg(any(not(only), only_havlak))]
        "Havlak" => Some(Box::new(havlak::Havlak::new())),
        #[cfg(any(not(only), only_json))]
        "Json" => Some(Box::new(json::Json::new())),
        #[cfg(any(not(only), only_list))]
        "List" => Some(Box::new(list::List::new())),
        #[cfg(any(not(only), only_mandelbrot))]
        "Mandelbrot" => Some(Box::new(mandelbrot::Mandelbrot::new())),
        #[cfg(any(not(only), only_nbody))]
        "NBody" => Some(Box::new(nbody::NBody::new())),
        #[cfg(any(not(only), only_permute))]
        "Permute" => Some(Box::new(permute::Permute::new())),
        #[cfg(any(not(only), only_queens))]
        "Queens" => Some(Box::new(queens::Queens::new())),
        #[cfg(any(not(only), only_sieve))]
        "Sieve" => Some(Box::new(sieve::Sieve::new())),
        #[cfg(any(not(only), only_storage))]
        "Storage" => Some(Box::new(storage::Storage::new())),
        #[cfg(any(not(only), only_towers))]
        "Towers" => Some(Box::new(towers::Towers::new())),
        _ => None,
    }
}

fn refuse(why: &str) -> ! {
    eprintln!(
        "{}\nusage: harness NAME SIZE [ROUNDS]\n  NAME is one of: {}",
        why,
        NAMES.join(" ")
    );
    std::process::exit(2);
}

fn count(text: &str, what: &str) -> i32 {
    let digits = !text.is_empty() && text.len() <= 9 && text.bytes().all(|b| b.is_ascii_digit());
    let value = if digits {
        text.parse::<i32>().unwrap_or(0)
    } else {
        0
    };
    if value < 1 {
        refuse(&format!("{} is not a whole number above 0: {}", what, text));
    }
    value
}

fn text_of(panic: &Box<dyn Any + Send>) -> String {
    if let Some(text) = panic.downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = panic.downcast_ref::<String>() {
        text.clone()
    } else {
        "a panic".to_string()
    }
}

// What a failed run got: the program is asked once more, outside every timed round. A program that has its
// own inner loop does not answer here; it has said what it got itself.
fn wrong(name: &str, size: i32, bench: &mut Box<dyn Benchmark>, problem: Option<String>) -> ! {
    let mut got = "(its own loop does not give it back)".to_string();
    if let Some(text) = problem {
        got = format!("({})", text);
    } else if let Ok(answer) = catch_unwind(AssertUnwindSafe(|| bench.benchmark())) {
        if let Some(value) = answer.downcast_ref::<i32>() {
            got = value.to_string();
        } else if let Some(value) = answer.downcast_ref::<bool>() {
            got = value.to_string();
        }
    }
    println!("{} {}: wrong result {}", name, size, got);
    let _ = std::io::stdout().flush();
    std::process::exit(1);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 2 || args.len() > 3 {
        refuse("two or three words are needed");
    }
    let name = args[0].as_str();
    let mut bench = match benchmark_from_name(name) {
        Some(bench) => bench,
        None => refuse(&format!("no program of the suite is named {}", name)),
    };
    let size = count(&args[1], "SIZE");
    let timed = args.len() == 3;
    let rounds = if timed { count(&args[2], "ROUNDS") } else { 1 };

    // A panic in a round (the suite throws where a state cannot be) is given back as its text, not printed
    // as a trace.
    std::panic::set_hook(Box::new(|_| {}));

    let mut times: Vec<u128> = Vec::with_capacity(rounds as usize);
    for _ in 0..rounds {
        let start = Instant::now();
        let outcome = catch_unwind(AssertUnwindSafe(|| bench.inner_benchmark_loop(size)));
        times.push(start.elapsed().as_nanos());
        match outcome {
            Ok(true) => {}
            Ok(false) => wrong(name, size, &mut bench, None),
            Err(panic) => wrong(name, size, &mut bench, Some(text_of(&panic))),
        }
    }

    println!("{} {}: ok", name, size);
    let _ = std::io::stdout().flush();
    if timed {
        let mut lines = String::new();
        for (round, took) in times.iter().enumerate() {
            lines.push_str(&format!("round {} {}\n", round + 1, took));
        }
        eprint!("{}", lines);
    }
}
