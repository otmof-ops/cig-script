# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: Apache-2.0 AND MIT
#
# Havlak, from Are We Fast Yet, in Julia.
#
# Ported from benchmarks/Java/src/Havlak.java, benchmarks/Java/src/havlak/*.java of
# https://github.com/smarr/are-we-fast-yet at commit 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream
# license: Apache-2.0 for the loop finder (Google Inc.), MIT for the benchmark class. This file is changed from
# those sources: it is a port to another language.
#
# The notices of those sources follow as they stand there, each under the files that carry it.
#
# In Havlak.java:
#
# Copyright (c) 2001-2016 Stefan Marr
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
#
# In BasicBlock.java, BasicBlockEdge.java, ControlFlowGraph.java, HavlakLoopFinder.java,
# LoopStructureGraph.java, LoopTesterApp.java, SimpleLoop.java:
#
# Copyright 2011 Google Inc.
#
# Licensed under the Apache License, Version 2.0 (the "License");
# you may not use this file except in compliance with the License.
# You may obtain a copy of the License at
#
#     http://www.apache.org/licenses/LICENSE-2.0
#
# Unless required by applicable law or agreed to in writing, software
# distributed under the License is distributed on an "AS IS" BASIS,
# WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
# See the License for the specific language governing permissions and
# limitations under the License.

include("som.jl")

# Blocks are named from 1 and the depth-first numbers start at 1, as Julia counts (the suite's Lua does the
# same); the suite's Java names and numbers them from 0.

struct Havlak <: Benchmark end

inner_benchmark_loop(bench::Havlak, inner_iterations::Int) =
    verify(bench, main!(LoopTesterApp(), inner_iterations, 50, 10 #= was 100 =#, 10, 5), inner_iterations)

function verify(::Havlak, r::Vector{Int}, inner_iterations::Int)
    if inner_iterations == 15000
        return r[1] == 46602 && r[2] == 5213
    end
    if inner_iterations == 1500
        return r[1] == 6102 && r[2] == 5213
    end
    if inner_iterations == 150
        return r[1] == 2052 && r[2] == 5213
    end
    if inner_iterations == 15
        return r[1] == 1647 && r[2] == 5213
    end
    if inner_iterations == 1
        return r[1] == 1605 && r[2] == 5213
    end

    println("No verification result for ", inner_iterations, " found")
    println("Result is: ", r[1], ", ", r[2])
    return false
end

benchmark(::Havlak) = error("Should never be reached")

verify_result(::Havlak, result) = error("Should never be reached")

# A block is an object with an identity of its own (it is a key by identity), so the type is mutable.
mutable struct BasicBlock
    const in_edges::SomVector{BasicBlock}
    const out_edges::SomVector{BasicBlock}
    const name::Int
end

BasicBlock(name::Int) = BasicBlock(SomVector{BasicBlock}(2), SomVector{BasicBlock}(2), name)

get_num_pred(bb::BasicBlock) = length(bb.in_edges)

add_out_edge!(bb::BasicBlock, to::BasicBlock) = append!(bb.out_edges, to)

add_in_edge!(bb::BasicBlock, from::BasicBlock) = append!(bb.in_edges, from)

custom_hash(bb::BasicBlock) = bb.name

struct BasicBlockEdge
    from::BasicBlock
    to::BasicBlock
end

mutable struct ControlFlowGraph
    const basic_block_map::SomVector{BasicBlock}
    start_node::Union{Nothing, BasicBlock}
    const edge_list::SomVector{BasicBlockEdge}
end

ControlFlowGraph() = ControlFlowGraph(SomVector{BasicBlock}(), nothing, SomVector{BasicBlockEdge}())

function new_edge!(cfg::ControlFlowGraph, from_name::Int, to_name::Int)
    from = create_node!(cfg, from_name)
    to = create_node!(cfg, to_name)
    edge = BasicBlockEdge(from, to)

    add_out_edge!(from, to)
    add_in_edge!(to, from)

    add_edge!(cfg, edge)
    return edge
end

function create_node!(cfg::ControlFlowGraph, name::Int)
    if at(cfg.basic_block_map, name) !== nothing
        node = at(cfg.basic_block_map, name)
    else
        node = BasicBlock(name)
        at_put!(cfg.basic_block_map, name, node)
    end

    if get_num_nodes(cfg) == 1
        cfg.start_node = node
    end
    return node
end

add_edge!(cfg::ControlFlowGraph, edge::BasicBlockEdge) = append!(cfg.edge_list, edge)

get_num_nodes(cfg::ControlFlowGraph) = length(cfg.basic_block_map)

get_start_basic_block(cfg::ControlFlowGraph) = cfg.start_node

get_basic_blocks(cfg::ControlFlowGraph) = cfg.basic_block_map

mutable struct SimpleLoop
    const basic_blocks::IdentitySet{BasicBlock}
    const children::IdentitySet{SimpleLoop}
    parent::Union{Nothing, SimpleLoop}
    const header::Union{Nothing, BasicBlock}
    const is_reducible::Bool
    is_root::Bool
    nesting_level::Int
    counter::Int
    depth_level::Int
end

function SimpleLoop(bb::Union{Nothing, BasicBlock}, is_reducible::Bool)
    loop = SimpleLoop(IdentitySet{BasicBlock}(), IdentitySet{SimpleLoop}(), nothing, bb, is_reducible, false, 0, 0, 0)

    if bb !== nothing
        add!(loop.basic_blocks, bb)
    end
    return loop
end

add_node!(loop::SimpleLoop, bb::BasicBlock) = add!(loop.basic_blocks, bb)

add_child_loop!(loop::SimpleLoop, child::SimpleLoop) = add!(loop.children, child)

function set_parent!(loop::SimpleLoop, parent::SimpleLoop)
    loop.parent = parent
    add_child_loop!(parent, loop)
    return nothing
end

function set_is_root!(loop::SimpleLoop)
    loop.is_root = true
    return nothing
end

function set_nesting_level!(loop::SimpleLoop, level::Int)
    loop.nesting_level = level
    if level == 0
        set_is_root!(loop)
    end
    return nothing
end

mutable struct LoopStructureGraph
    const root::SimpleLoop
    const loops::SomVector{SimpleLoop}
    loop_counter::Int
end

function LoopStructureGraph()
    lsg = LoopStructureGraph(SimpleLoop(nothing, true), SomVector{SimpleLoop}(), 0)
    set_nesting_level!(lsg.root, 0)
    lsg.root.counter = lsg.loop_counter
    lsg.loop_counter += 1
    append!(lsg.loops, lsg.root)
    return lsg
end

function create_new_loop!(lsg::LoopStructureGraph, bb::Union{Nothing, BasicBlock}, is_reducible::Bool)
    loop = SimpleLoop(bb, is_reducible)
    loop.counter = lsg.loop_counter
    lsg.loop_counter += 1
    append!(lsg.loops, loop)
    return loop
end

function calculate_nesting_level!(lsg::LoopStructureGraph)
    # link up all 1st level loops to artificial root node.
    for_each(lsg.loops) do liter
        if !liter.is_root
            if liter.parent === nothing
                set_parent!(liter, lsg.root)
            end
        end
    end

    # recursively traverse the tree and assign levels.
    calculate_nesting_level_rec!(lsg, lsg.root, 0)
    return nothing
end

function calculate_nesting_level_rec!(lsg::LoopStructureGraph, loop::SimpleLoop, depth::Int)
    loop.depth_level = depth
    for_each(loop.children) do liter
        calculate_nesting_level_rec!(lsg, liter, depth + 1)

        set_nesting_level!(loop, max(loop.nesting_level, 1 + liter.nesting_level))
    end
    return nothing
end

get_num_loops(lsg::LoopStructureGraph) = length(lsg.loops)

mutable struct UnionFindNode
    parent::Union{Nothing, UnionFindNode}
    bb::Union{Nothing, BasicBlock}
    loop::Union{Nothing, SimpleLoop}
    dfs_number::Int
end

UnionFindNode() = UnionFindNode(nothing, nothing, nothing, 0)

# Initialize this node.
function init_node!(node::UnionFindNode, bb::BasicBlock, dfs_number::Int)
    node.parent = node
    node.bb = bb
    node.dfs_number = dfs_number
    node.loop = nothing
    return nothing
end

# Union/Find Algorithm - The find routine.
#
# Implemented with Path Compression (inner loops are only
# visited and collapsed once, however, deep nests would still
# result in significant traversals).
function find_set!(self::UnionFindNode)
    node_list = SomVector{UnionFindNode}()

    node = self
    while node !== node.parent
        if node.parent !== node.parent.parent
            append!(node_list, node)
        end
        node = node.parent
    end

    # Path Compression, all nodes' parents point to the 1st level parent.
    for_each(iter -> union_with!(iter, self.parent), node_list)
    return node
end

# Union/Find Algorithm - The union routine.
#
# Trivial. Assigning parent pointer is enough,
# we rely on path compression.
function union_with!(node::UnionFindNode, basic_block::UnionFindNode)
    node.parent = basic_block
    return nothing
end

struct LoopTesterApp
    cfg::ControlFlowGraph
    lsg::LoopStructureGraph
end

function LoopTesterApp()
    app = LoopTesterApp(ControlFlowGraph(), LoopStructureGraph())
    create_node!(app.cfg, 1)
    return app
end

# Create 4 basic blocks, corresponding to and if/then/else clause
# with a CFG that looks like a diamond
function build_diamond!(app::LoopTesterApp, start::Int)
    bb0 = start
    new_edge!(app.cfg, bb0, bb0 + 1)
    new_edge!(app.cfg, bb0, bb0 + 2)
    new_edge!(app.cfg, bb0 + 1, bb0 + 3)
    new_edge!(app.cfg, bb0 + 2, bb0 + 3)

    return bb0 + 3
end

# Connect two existing nodes
function build_connect!(app::LoopTesterApp, start::Int, end_::Int)
    new_edge!(app.cfg, start, end_)
    return nothing
end

# Form a straight connected sequence of n basic blocks
function build_straight!(app::LoopTesterApp, start::Int, n::Int)
    for i in 0:(n - 1)
        build_connect!(app, start + i, start + i + 1)
    end
    return start + n
end

# Construct a simple loop with two diamonds in it
function build_base_loop!(app::LoopTesterApp, from::Int)
    header = build_straight!(app, from, 1)
    diamond1 = build_diamond!(app, header)
    d11 = build_straight!(app, diamond1, 1)
    diamond2 = build_diamond!(app, d11)
    footer = build_straight!(app, diamond2, 1)
    build_connect!(app, diamond2, d11)
    build_connect!(app, diamond1, header)

    build_connect!(app, footer, from)
    footer = build_straight!(app, footer, 1)
    return footer
end

function main!(
    app::LoopTesterApp,
    num_dummy_loops::Int,
    find_loop_iterations::Int,
    par_loops::Int,
    ppar_loops::Int,
    pppar_loops::Int,
)
    construct_simple_cfg!(app)
    add_dummy_loops!(app, num_dummy_loops)
    construct_cfg!(app, par_loops, ppar_loops, pppar_loops)

    # Performing Loop Recognition, 1 Iteration, then findLoopIteration
    find_loops!(app, app.lsg)
    for _ in 1:find_loop_iterations
        find_loops!(app, LoopStructureGraph())
    end

    calculate_nesting_level!(app.lsg)
    return [get_num_loops(app.lsg), get_num_nodes(app.cfg)]
end

function construct_cfg!(app::LoopTesterApp, par_loops::Int, ppar_loops::Int, pppar_loops::Int)
    n = 3

    for _ in 1:par_loops
        create_node!(app.cfg, n + 1)
        build_connect!(app, 3, n + 1)
        n += 1

        for _ in 1:ppar_loops
            top = n
            n = build_straight!(app, n, 1)
            for _ in 1:pppar_loops
                n = build_base_loop!(app, n)
            end
            bottom = build_straight!(app, n, 1)
            build_connect!(app, n, top)
            n = bottom
        end
        build_connect!(app, n, 2)
    end
    return nothing
end

function add_dummy_loops!(app::LoopTesterApp, num_dummy_loops::Int)
    for _ in 1:num_dummy_loops
        find_loops!(app, app.lsg)
    end
    return nothing
end

function find_loops!(app::LoopTesterApp, loop_structure::LoopStructureGraph)
    finder = HavlakLoopFinder(app.cfg, loop_structure)
    find_loops!(finder)
    return nothing
end

function construct_simple_cfg!(app::LoopTesterApp)
    create_node!(app.cfg, 1)
    build_base_loop!(app, 1)
    create_node!(app.cfg, 2)
    new_edge!(app.cfg, 1, 3)
    return nothing
end

@enum BasicBlockClass begin
    BB_TOP          # uninitialized
    BB_NONHEADER    # a regular BB
    BB_REDUCIBLE    # reducible loop
    BB_SELF         # single BB loop
    BB_IRREDUCIBLE  # irreducible loop
    BB_DEAD         # a dead BB
    BB_LAST         # Sentinel
end

# Marker for uninitialized nodes.
const UNVISITED = 2147483647

# Safeguard against pathological algorithm behavior.
const MAXNONBACKPREDS = 32 * 1024

mutable struct HavlakLoopFinder
    const cfg::ControlFlowGraph   # Control Flow Graph
    const lsg::LoopStructureGraph # Loop Structure Graph

    const non_back_preds::SomVector{SomSet{Int}}
    const back_preds::SomVector{SomVector{Int}}
    const number::IdentityDictionary{BasicBlock, Int}
    max_size::Int
    header::Vector{Int}
    type::Vector{BasicBlockClass}
    last::Vector{Int}
    nodes::Vector{UnionFindNode}
end

HavlakLoopFinder(cfg::ControlFlowGraph, lsg::LoopStructureGraph) = HavlakLoopFinder(
    cfg,
    lsg,
    SomVector{SomSet{Int}}(),
    SomVector{SomVector{Int}}(),
    IdentityDictionary{BasicBlock, Int}(),
    0,
    Int[],
    BasicBlockClass[],
    Int[],
    UnionFindNode[],
)

# As described in the paper, determine whether a node 'w' is a
# "true" ancestor for node 'v'.
#
# Dominance can be tested quickly using a pre-order trick
# for depth-first spanning trees. This is why DFS is the first
# thing to run below.
is_ancestor(f::HavlakLoopFinder, w::Int, v::Int) = w <= v && v <= f.last[w]

# DFS - Depth-First-Search
#
# DESCRIPTION:
# Simple depth first traversal along out edges with node numbering.
function do_dfs!(f::HavlakLoopFinder, current_node::BasicBlock, current::Int)
    init_node!(f.nodes[current], current_node, current)
    at_put!(f.number, current_node, current)

    last_id = current
    outer_blocks = current_node.out_edges

    for i in 1:length(outer_blocks)
        target = at(outer_blocks, i)
        if at(f.number, target) == UNVISITED
            last_id = do_dfs!(f, target, last_id + 1)
        end
    end

    f.last[current] = last_id
    return last_id
end

function init_all_nodes!(f::HavlakLoopFinder)
    # Step a:
    #   - initialize all nodes as unvisited.
    #   - depth-first traversal and numbering.
    #   - unreached BB's are marked as dead.
    for_each(bb -> at_put!(f.number, bb, UNVISITED), get_basic_blocks(f.cfg))

    do_dfs!(f, get_start_basic_block(f.cfg), 1)
    return nothing
end

function identify_edges!(f::HavlakLoopFinder, size::Int)
    # Step b:
    #   - iterate over all nodes.
    #
    #   A backedge comes from a descendant in the DFS tree, and non-backedges
    #   from non-descendants (following Tarjan).
    #
    #   - check incoming edges 'v' and add them to either
    #     - the list of backedges (backPreds) or
    #     - the list of non-backedges (nonBackPreds)
    for w in 1:size
        f.header[w] = 1
        f.type[w] = BB_NONHEADER

        node_w = f.nodes[w].bb
        if node_w === nothing
            f.type[w] = BB_DEAD
        else
            process_edges!(f, node_w, w)
        end
    end
    return nothing
end

function process_edges!(f::HavlakLoopFinder, node_w::BasicBlock, w::Int)
    if get_num_pred(node_w) > 0
        for_each(node_w.in_edges) do node_v
            v = at(f.number, node_v)
            if v != UNVISITED
                if is_ancestor(f, w, v)
                    append!(at(f.back_preds, w), v)
                else
                    add!(at(f.non_back_preds, w), v)
                end
            end
        end
    end
    return nothing
end

# Find loops and build loop forest using Havlak's algorithm, which
# is derived from Tarjan. Variable names and step numbering has
# been chosen to be identical to the nomenclature in Havlak's
# paper (which, in turn, is similar to the one used by Tarjan).
function find_loops!(f::HavlakLoopFinder)
    if get_start_basic_block(f.cfg) === nothing
        return nothing
    end

    size = get_num_nodes(f.cfg)

    remove_all!(f.non_back_preds)
    remove_all!(f.back_preds)
    remove_all!(f.number)
    if size > f.max_size
        f.header = zeros(Int, size)
        f.type = fill(BB_TOP, size)
        f.last = zeros(Int, size)
        f.nodes = Vector{UnionFindNode}(undef, size)
        f.max_size = size
    end

    for i in 1:size
        append!(f.non_back_preds, SomSet{Int}())
        append!(f.back_preds, SomVector{Int}())
        f.nodes[i] = UnionFindNode()
    end

    init_all_nodes!(f)
    identify_edges!(f, size)

    # Start node is root of all other loops.
    f.header[1] = 1

    # Step c:
    #
    # The outer loop, unchanged from Tarjan. It does nothing except
    # for those nodes which are the destinations of backedges.
    # For a header node w, we chase backward from the sources of the
    # backedges adding nodes to the set P, representing the body of
    # the loop headed by w.
    #
    # By running through the nodes in reverse of the DFST preorder,
    # we ensure that inner loop headers will be processed before the
    # headers for surrounding loops.
    for w in size:-1:1
        # this is 'P' in Havlak's paper
        node_pool = SomVector{UnionFindNode}()

        node_w = f.nodes[w].bb
        if node_w !== nothing
            step_d!(f, w, node_pool)

            # Copy nodePool to workList.
            work_list = SomVector{UnionFindNode}()
            for_each(niter -> append!(work_list, niter), node_pool)

            if length(node_pool) != 0
                f.type[w] = BB_REDUCIBLE
            end

            # work the list...
            while !isempty(work_list)
                x = remove_first!(work_list)

                # Step e:
                #
                # Step e represents the main difference from Tarjan's method.
                # Chasing upwards from the sources of a node w's backedges. If
                # there is a node y' that is not a descendant of w, w is marked
                # the header of an irreducible loop, there is another entry
                # into this loop that avoids w.

                # The algorithm has degenerated. Break and
                # return in this case.
                non_back_size = length(at(f.non_back_preds, x.dfs_number))
                if non_back_size > MAXNONBACKPREDS
                    return nothing
                end
                step_e_process_non_back_preds!(f, w, node_pool, work_list, x)
            end

            # Collapse/Unionize nodes in a SCC to a single node
            # For every SCC found, create a loop descriptor and link it in.
            if (length(node_pool) > 0) || (f.type[w] == BB_SELF)
                loop = create_new_loop!(f.lsg, node_w, f.type[w] != BB_IRREDUCIBLE)
                set_loop_attributes!(f, w, node_pool, loop)
            end
        end
    end # Step c
    return nothing
end # find_loops!

function step_e_process_non_back_preds!(
    f::HavlakLoopFinder,
    w::Int,
    node_pool::SomVector{UnionFindNode},
    work_list::SomVector{UnionFindNode},
    x::UnionFindNode,
)
    for_each(at(f.non_back_preds, x.dfs_number)) do iter
        y = f.nodes[iter]
        ydash = find_set!(y)

        if !is_ancestor(f, w, ydash.dfs_number)
            f.type[w] = BB_IRREDUCIBLE
            add!(at(f.non_back_preds, w), ydash.dfs_number)
        else
            if ydash.dfs_number != w
                if !has_some(e -> e === ydash, node_pool)
                    append!(work_list, ydash)
                    append!(node_pool, ydash)
                end
            end
        end
    end
    return nothing
end

function set_loop_attributes!(f::HavlakLoopFinder, w::Int, node_pool::SomVector{UnionFindNode}, loop::SimpleLoop)
    # At this point, one can set attributes to the loop, such as:
    #
    # the bottom node:
    #    iter  = backPreds[w].begin();
    #    loop bottom is: nodes[iter].node);
    #
    # the number of backedges:
    #    backPreds[w].size()
    #
    # whether this loop is reducible:
    #    type[w] != BasicBlockClass.BB_IRREDUCIBLE
    f.nodes[w].loop = loop

    for_each(node_pool) do node
        # Add nodes to loop descriptor.
        f.header[node.dfs_number] = w
        union_with!(node, f.nodes[w])

        # Nested loops are not added, but linked together.
        if node.loop !== nothing
            set_parent!(node.loop, loop)
        else
            add_node!(loop, node.bb)
        end
    end
    return nothing
end

function step_d!(f::HavlakLoopFinder, w::Int, node_pool::SomVector{UnionFindNode})
    for_each(at(f.back_preds, w)) do v
        if v != w
            append!(node_pool, find_set!(f.nodes[v]))
        else
            f.type[w] = BB_SELF
        end
    end
    return nothing
end
