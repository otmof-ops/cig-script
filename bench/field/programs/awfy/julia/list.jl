# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: MIT
#
# List, from Are We Fast Yet, in Julia.
#
# Ported from benchmarks/Java/src/List.java of https://github.com/smarr/are-we-fast-yet at commit
# 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream license: MIT. This file is changed from those sources: it
# is a port to another language.
#
# The notices of those sources follow as they stand there, each under the files that carry it.
#
# In List.java:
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

struct Element
    val::Int
    next::Union{Nothing, Element}
end

function sum_of(e::Element)
    if e.next === nothing
        return e.val
    else
        return e.val + sum_of(e.next)
    end
end

function length_of(e::Element)
    if e.next === nothing
        return 1
    else
        return 1 + length_of(e.next)
    end
end

mutable struct List <: Benchmark
    tak_count::Int
end

List() = List(0)

function benchmark(bench::List)
    bench.tak_count = 0
    result = tak(bench, make_list(bench, 15), make_list(bench, 10), make_list(bench, 6))
    return length_of(result) + sum_of(result)
end

function make_list(bench::List, length::Int)
    if length == 0
        return nothing
    else
        return Element(length, make_list(bench, length - 1))
    end
end

function is_shorter_than(::List, x::Union{Nothing, Element}, y::Union{Nothing, Element})
    x_tail = x
    y_tail = y

    while y_tail !== nothing
        if x_tail === nothing
            return true
        end
        x_tail = x_tail.next
        y_tail = y_tail.next
    end
    return false
end

function tak(bench::List, x::Union{Nothing, Element}, y::Union{Nothing, Element}, z::Union{Nothing, Element})
    bench.tak_count += 1
    if is_shorter_than(bench, y, x)
        return tak(bench, tak(bench, x.next, y, z), tak(bench, y.next, z, x), tak(bench, z.next, x, y))
    else
        return z
    end
end

verify_result(bench::List, result) = 65 == result && 2809 == bench.tak_count
