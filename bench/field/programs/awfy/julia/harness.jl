# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: MIT
#
# The harness: one process, one job (NAME SIZE [ROUNDS]), from Are We Fast Yet, in Julia.
#
# Ported from benchmarks/Java/src/Harness.java, benchmarks/Java/src/Run.java of
# https://github.com/smarr/are-we-fast-yet at commit 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream
# license: MIT. This file is changed from those sources: it is a port to another language.
#
# The notices of those sources follow as they stand there, each under the files that carry it.
#
# In Harness.java:
#
# This code is based on the SOM class library.
#
# Copyright (c) 2001-2016 see AUTHORS.md file
#
# Permission is hereby granted, free of charge, to any person obtaining a copy
# of this software and associated documentation files (the 'Software'), to deal
# in the Software without restriction, including without limitation the rights
# to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
# copies of the Software, and to permit persons to whom the Software is
# furnished to do so, subject to the following conditions:
#
# The above copyright notice and this permission notice shall be included in
# all copies or substantial portions of the Software.
#
# THE SOFTWARE IS PROVIDED 'AS IS', WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
# IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
# FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
# AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
# LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
# OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
# THE SOFTWARE.

include("benchmark.jl")

const NAMES = [
    "Bounce", "CD", "Havlak", "Json", "List", "Mandelbrot",
    "NBody", "Permute", "Queens", "Sieve", "Storage", "Towers",
]

function refuse(why::String)
    print(stderr, why, "\nusage: harness.jl NAME SIZE [ROUNDS]\n  NAME is one of: ", join(NAMES, " "), "\n")
    exit(2)
end

function count_of(text::AbstractString, what::String)
    value = occursin(r"^[0-9]{1,9}$", text) ? parse(Int, text) : 0
    if value < 1
        refuse(what * " is not a whole number above 0: " * text)
    end
    return value
end

# What a failed run got: the program is asked once more, outside every timed round. A program that has its
# own inner loop does not answer here; it has said what it got itself.
function wrong(name::AbstractString, size::Int, bench::Benchmark, problem)
    got = "(its own loop does not give it back)"
    if problem !== nothing
        got = "(" * sprint(showerror, problem) * ")"
    else
        try
            answer = benchmark(bench)
            if answer isa Union{Integer, AbstractFloat, Bool, AbstractString}
                got = string(answer)
            end
        catch
            # kept as it is
        end
    end
    print(stdout, name, " ", size, ": wrong result ", got, "\n")
    flush(stdout)
    exit(1)
end

function run_rounds(name::AbstractString, bench::Benchmark, size::Int, rounds::Int, timed::Bool)
    times = zeros(UInt64, rounds)
    for round in 1:rounds
        ok = false
        failure = nothing
        start = time_ns()
        try
            ok = inner_benchmark_loop(bench, size)
        catch problem
            failure = problem
        end
        times[round] = time_ns() - start
        if failure !== nothing
            wrong(name, size, bench, failure)
        end
        if !ok
            wrong(name, size, bench, nothing)
        end
    end

    print(stdout, name, " ", size, ": ok\n")
    flush(stdout)
    if timed
        lines = IOBuffer()
        for round in 1:rounds
            print(lines, "round ", round, " ", Int(times[round]), "\n")
        end
        print(stderr, String(take!(lines)))
    end
end

if length(ARGS) < 2 || length(ARGS) > 3
    refuse("two or three words are needed")
end
if !(ARGS[1] in NAMES)
    refuse("no program of the suite is named " * ARGS[1])
end
const SIZE = count_of(ARGS[2], "SIZE")
const TIMED = length(ARGS) == 3
const ROUNDS = TIMED ? count_of(ARGS[3], "ROUNDS") : 1

# Only the program that is named is loaded. Its file defines a type named as the suite's class.
include(lowercase(ARGS[1]) * ".jl")

run_rounds(ARGS[1], getfield(Main, Symbol(ARGS[1]))(), SIZE, ROUNDS, TIMED)
