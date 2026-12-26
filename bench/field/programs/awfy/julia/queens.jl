# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: MIT
#
# Queens, from Are We Fast Yet, in Julia.
#
# Ported from benchmarks/Java/src/Queens.java of https://github.com/smarr/are-we-fast-yet at commit
# 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream license: MIT. This file is changed from those sources: it
# is a port to another language.
#
# The notices of those sources follow as they stand there, each under the files that carry it.
#
# In Queens.java:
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

mutable struct Queens <: Benchmark
    free_maxs::Vector{Bool}
    free_rows::Vector{Bool}
    free_mins::Vector{Bool}
    queen_rows::Vector{Int}
    count::Int
    checksum::Int
end

Queens() = Queens(Bool[], Bool[], Bool[], Int[], 0, 0)

function benchmark(bench::Queens)
    bench.count = 0
    bench.checksum = 0
    result = true
    for _ in 1:10
        result = result && queens(bench)
    end
    return result
end

function queens(bench::Queens)
    bench.free_rows = fill(true, 8)
    bench.free_maxs = fill(true, 16)
    bench.free_mins = fill(true, 16)
    bench.queen_rows = fill(-1, 8)

    result = place_queen(bench, 1)
    bench.checksum = ((((bench.checksum * 31) + bench.queen_rows[1]) * 31) + bench.queen_rows[8]) & 65535
    return result
end

# Rows and columns are counted from 1 here; a queen's column is written down as the suite counts it, from
# 0, so that the checksum is the suite's.
function place_queen(bench::Queens, c::Int)
    bench.count += 1
    for r in 1:8
        if get_row_column(bench, r, c)
            bench.queen_rows[r] = c - 1
            set_row_column(bench, r, c, false)

            if c == 8
                return true
            end

            if place_queen(bench, c + 1)
                return true
            end
            set_row_column(bench, r, c, true)
        end
    end
    return false
end

get_row_column(bench::Queens, r::Int, c::Int) =
    bench.free_rows[r] && bench.free_maxs[c + r - 1] && bench.free_mins[c - r + 8]

function set_row_column(bench::Queens, r::Int, c::Int, v::Bool)
    bench.free_rows[r] = v
    bench.free_maxs[c + r - 1] = v
    bench.free_mins[c - r + 8] = v
    return nothing
end

verify_result(bench::Queens, result) = result && 1130 == bench.count && 20884 == bench.checksum
