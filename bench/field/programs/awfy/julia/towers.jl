# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: MIT
#
# Towers, from Are We Fast Yet, in Julia.
#
# Ported from benchmarks/Java/src/Towers.java of https://github.com/smarr/are-we-fast-yet at commit
# 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream license: MIT. This file is changed from those sources: it
# is a port to another language.
#
# The notices of those sources follow as they stand there, each under the files that carry it.
#
# In Towers.java:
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

mutable struct TowersDisk
    const size::Int
    next::Union{Nothing, TowersDisk}
end

TowersDisk(size::Int) = TowersDisk(size, nothing)

function pile_size(disk::TowersDisk)
    if disk.next === nothing
        return 1
    else
        return 1 + pile_size(disk.next)
    end
end

mutable struct Towers <: Benchmark
    piles::Vector{Union{Nothing, TowersDisk}}
    moves_done::Int
end

Towers() = Towers(Union{Nothing, TowersDisk}[], 0)

function push_disk(bench::Towers, disk::TowersDisk, pile::Int)
    top = bench.piles[pile]
    if !(top === nothing) && (disk.size >= top.size)
        error("Cannot put a big disk on a smaller one")
    end

    disk.next = top
    bench.piles[pile] = disk
    return nothing
end

function pop_disk_from(bench::Towers, pile::Int)
    top = bench.piles[pile]
    if top === nothing
        error("Attempting to remove a disk from an empty pile")
    end

    bench.piles[pile] = top.next
    top.next = nothing
    return top
end

function move_top_disk(bench::Towers, from_pile::Int, to_pile::Int)
    push_disk(bench, pop_disk_from(bench, from_pile), to_pile)
    bench.moves_done += 1
    return nothing
end

function build_tower_at(bench::Towers, pile::Int, disks::Int)
    for i in disks:-1:1
        push_disk(bench, TowersDisk(i), pile)
    end
    return nothing
end

# The three piles are 1, 2 and 3, so the pile that is neither of two is 6 less both.
function move_disks(bench::Towers, disks::Int, from_pile::Int, to_pile::Int)
    if disks == 1
        move_top_disk(bench, from_pile, to_pile)
    else
        other_pile = (6 - from_pile) - to_pile
        move_disks(bench, disks - 1, from_pile, other_pile)
        move_top_disk(bench, from_pile, to_pile)
        move_disks(bench, disks - 1, other_pile, to_pile)
    end
    return nothing
end

function benchmark(bench::Towers)
    bench.piles = Vector{Union{Nothing, TowersDisk}}(nothing, 3)
    build_tower_at(bench, 1, 13)
    bench.moves_done = 0
    move_disks(bench, 13, 1, 2)
    return bench.moves_done
end

verify_result(bench::Towers, result) =
    result == 8191 &&
    bench.piles[1] === nothing &&
    bench.piles[2] !== nothing &&
    pile_size(bench.piles[2]) == 13 &&
    bench.piles[3] === nothing
