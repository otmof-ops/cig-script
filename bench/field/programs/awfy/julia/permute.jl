# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: MIT
#
# Permute, from Are We Fast Yet, in Julia.
#
# Ported from benchmarks/Java/src/Permute.java of https://github.com/smarr/are-we-fast-yet at commit
# 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream license: MIT. This file is changed from those sources: it
# is a port to another language.
#
# The notices of those sources follow as they stand there, each under the files that carry it.
#
# In Permute.java:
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

mutable struct Permute <: Benchmark
    count::Int
    checksum::Int
    v::Vector{Int}
end

Permute() = Permute(0, 0, Int[])

function benchmark(bench::Permute)
    bench.count = 0
    bench.checksum = 0
    bench.v = [0, 1, 2, 3, 4, 5, 6]
    permute(bench, 7)
    return bench.checksum
end

function permute(bench::Permute, n::Int)
    bench.count += 1
    if n != 1
        permute(bench, n - 1)
        for i in (n - 1):-1:1
            swap(bench, n, i)
            permute(bench, n - 1)
            swap(bench, n, i)
        end
    else
        bench.checksum = ((bench.checksum * 31) + bench.v[1]) & 65535
    end
    return nothing
end

function swap(bench::Permute, i::Int, j::Int)
    tmp = bench.v[i]
    bench.v[i] = bench.v[j]
    bench.v[j] = tmp
    return nothing
end

verify_result(bench::Permute, result) = result == 720 && bench.count == 8660
