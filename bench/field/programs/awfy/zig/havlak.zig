// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: Apache-2.0 AND MIT
//
// Havlak, from Are We Fast Yet, in Zig.
//
// Ported from benchmarks/Java/src/Havlak.java, benchmarks/Java/src/havlak/*.java of
// https://github.com/smarr/are-we-fast-yet at commit 18be3568b637d26f84fb6b2d2aa108436cd7cfb9. Upstream
// license: Apache-2.0 for the loop finder (Google Inc.), MIT for the benchmark class. This file is changed from
// those sources: it is a port to another language.
//
// The notices of those sources follow as they stand there, each under the files that carry it.
//
// In Havlak.java:
//
// Copyright (c) 2001-2016 Stefan Marr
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
//
// In BasicBlock.java, BasicBlockEdge.java, ControlFlowGraph.java, HavlakLoopFinder.java,
// LoopStructureGraph.java, LoopTesterApp.java, SimpleLoop.java:
//
// Copyright 2011 Google Inc.
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

const std = @import("std");
const memory = @import("memory.zig");
const som = @import("som.zig");
const Vector = som.Vector;
const Set = som.Set;
const IdentitySet = som.IdentitySet;
const IdentityDictionary = som.IdentityDictionary;

// Who frees what, as in the suite's C++: the control-flow graph owns its blocks and edges, a loop structure
// graph owns its loops, and a loop finder owns everything it makes for one search (its union-find nodes,
// its sets and lists of predecessors, its arrays).

pub const Havlak = struct {
    pub fn innerBenchmarkLoop(self: *Havlak, inner_iterations: i32) bool {
        var app = LoopTesterApp.init();
        defer app.deinit();
        const r = app.main(@intCast(inner_iterations), 50, 10, 10, 5); // was 100
        return self.verify(r, inner_iterations);
    }

    fn verify(self: *Havlak, r: [2]usize, inner_iterations: i32) bool {
        _ = self;
        return switch (inner_iterations) {
            15000 => r[0] == 46602 and r[1] == 5213,
            1500 => r[0] == 6102 and r[1] == 5213,
            150 => r[0] == 2052 and r[1] == 5213,
            15 => r[0] == 1647 and r[1] == 5213,
            1 => r[0] == 1605 and r[1] == 5213,
            else => blk: {
                std.debug.print("No verification result for {d} found\nResult is: {d}, {d}\n", .{ inner_iterations, r[0], r[1] });
                break :blk false;
            },
        };
    }
};

const BasicBlock = struct {
    in_edges: Vector(*BasicBlock),
    out_edges: Vector(*BasicBlock),
    name: usize,

    fn create(name: usize) *BasicBlock {
        const bb = memory.create(BasicBlock);
        bb.* = .{
            .name = name,
            .in_edges = Vector(*BasicBlock).initSized(2),
            .out_edges = Vector(*BasicBlock).initSized(2),
        };
        return bb;
    }

    fn destroy(self: *BasicBlock) void {
        self.in_edges.deinit();
        self.out_edges.deinit();
        memory.destroy(self);
    }

    fn getNumPred(self: *const BasicBlock) usize {
        return self.in_edges.size();
    }

    fn addOutEdge(self: *BasicBlock, to: *BasicBlock) void {
        self.out_edges.append(to);
    }

    fn addInEdge(self: *BasicBlock, from: *BasicBlock) void {
        self.in_edges.append(from);
    }

    pub fn customHash(self: *const BasicBlock) i32 {
        return @intCast(self.name);
    }
};

const BasicBlockEdge = struct {
    from: *BasicBlock,
    to: *BasicBlock,

    fn create(cfg: *ControlFlowGraph, from_name: usize, to_name: usize) *BasicBlockEdge {
        const from = cfg.createNode(from_name);
        const to = cfg.createNode(to_name);
        const edge = memory.create(BasicBlockEdge);
        edge.* = .{ .from = from, .to = to };

        from.addOutEdge(to);
        to.addInEdge(from);

        cfg.addEdge(edge);
        return edge;
    }
};

const ControlFlowGraph = struct {
    basic_block_map: Vector(*BasicBlock) = .{},
    start_node: ?*BasicBlock = null,
    edge_list: Vector(*BasicBlockEdge) = .{},

    const BlockDestroyer = struct {
        pub fn apply(_: BlockDestroyer, bb: *BasicBlock) void {
            bb.destroy();
        }
    };

    const EdgeDestroyer = struct {
        pub fn apply(_: EdgeDestroyer, edge: *BasicBlockEdge) void {
            memory.destroy(edge);
        }
    };

    fn deinit(self: *ControlFlowGraph) void {
        self.basic_block_map.forEach(BlockDestroyer{});
        self.basic_block_map.deinit();
        self.edge_list.forEach(EdgeDestroyer{});
        self.edge_list.deinit();
    }

    fn createNode(self: *ControlFlowGraph, name: usize) *BasicBlock {
        var node: *BasicBlock = undefined;
        if (self.basic_block_map.at(name) != null) {
            node = self.basic_block_map.at(name).?;
        } else {
            node = BasicBlock.create(name);
            self.basic_block_map.atPut(name, node);
        }

        if (self.getNumNodes() == 1) self.start_node = node;
        return node;
    }

    fn addEdge(self: *ControlFlowGraph, edge: *BasicBlockEdge) void {
        self.edge_list.append(edge);
    }

    fn getNumNodes(self: *const ControlFlowGraph) usize {
        return self.basic_block_map.size();
    }

    fn getStartBasicBlock(self: *const ControlFlowGraph) ?*BasicBlock {
        return self.start_node;
    }

    fn getBasicBlocks(self: *ControlFlowGraph) *Vector(*BasicBlock) {
        return &self.basic_block_map;
    }
};

const SimpleLoop = struct {
    basic_blocks: IdentitySet(*BasicBlock),
    children: IdentitySet(*SimpleLoop),
    parent: ?*SimpleLoop = null,
    header: ?*BasicBlock,
    is_reducible: bool,
    is_root: bool = false,
    nesting_level: usize = 0,
    counter: usize = 0,
    depth_level: usize = 0,

    fn create(bb: ?*BasicBlock, is_reducible: bool) *SimpleLoop {
        const loop = memory.create(SimpleLoop);
        loop.* = .{
            .is_reducible = is_reducible,
            .basic_blocks = IdentitySet(*BasicBlock).init(),
            .children = IdentitySet(*SimpleLoop).init(),
            .header = bb,
        };
        if (bb) |block| loop.basic_blocks.add(block);
        return loop;
    }

    fn destroy(self: *SimpleLoop) void {
        self.basic_blocks.deinit();
        self.children.deinit();
        memory.destroy(self);
    }

    fn addNode(self: *SimpleLoop, bb: *BasicBlock) void {
        self.basic_blocks.add(bb);
    }

    fn addChildLoop(self: *SimpleLoop, loop: *SimpleLoop) void {
        self.children.add(loop);
    }

    fn setParent(self: *SimpleLoop, parent: *SimpleLoop) void {
        self.parent = parent;
        parent.addChildLoop(self);
    }

    fn setIsRoot(self: *SimpleLoop) void {
        self.is_root = true;
    }

    fn setNestingLevel(self: *SimpleLoop, level: usize) void {
        self.nesting_level = level;
        if (level == 0) self.setIsRoot();
    }
};

const LoopStructureGraph = struct {
    root: *SimpleLoop,
    loops: Vector(*SimpleLoop) = .{},
    loop_counter: usize = 0,

    fn init() LoopStructureGraph {
        var graph: LoopStructureGraph = .{ .root = SimpleLoop.create(null, true) };
        graph.root.setNestingLevel(0);
        graph.root.counter = graph.loop_counter;
        graph.loop_counter += 1;
        graph.loops.append(graph.root);
        return graph;
    }

    const LoopDestroyer = struct {
        pub fn apply(_: LoopDestroyer, loop: *SimpleLoop) void {
            loop.destroy();
        }
    };

    fn deinit(self: *LoopStructureGraph) void {
        self.loops.forEach(LoopDestroyer{});
        self.loops.deinit();
    }

    fn createNewLoop(self: *LoopStructureGraph, bb: ?*BasicBlock, is_reducible: bool) *SimpleLoop {
        const loop = SimpleLoop.create(bb, is_reducible);
        loop.counter = self.loop_counter;
        self.loop_counter += 1;
        self.loops.append(loop);
        return loop;
    }

    const LinkToRoot = struct {
        root: *SimpleLoop,

        pub fn apply(c: LinkToRoot, liter: *SimpleLoop) void {
            if (!liter.is_root) {
                if (liter.parent == null) liter.setParent(c.root);
            }
        }
    };

    fn calculateNestingLevel(self: *LoopStructureGraph) void {
        // link up all 1st level loops to artificial root node.
        self.loops.forEach(LinkToRoot{ .root = self.root });

        // recursively traverse the tree and assign levels.
        self.calculateNestingLevelRec(self.root, 0);
    }

    const Nest = struct {
        graph: *LoopStructureGraph,
        loop: *SimpleLoop,
        depth: usize,

        pub fn apply(c: Nest, liter: *SimpleLoop) void {
            c.graph.calculateNestingLevelRec(liter, c.depth + 1);

            c.loop.setNestingLevel(@max(c.loop.nesting_level, 1 + liter.nesting_level));
        }
    };

    fn calculateNestingLevelRec(self: *LoopStructureGraph, loop: *SimpleLoop, depth: usize) void {
        loop.depth_level = depth;
        loop.children.forEach(Nest{ .graph = self, .loop = loop, .depth = depth });
    }

    fn getNumLoops(self: *const LoopStructureGraph) usize {
        return self.loops.size();
    }
};

const UnionFindNode = struct {
    parent: *UnionFindNode = undefined,
    bb: ?*BasicBlock = null,
    loop: ?*SimpleLoop = null,
    dfs_number: usize = 0,

    // Initialize this node.
    fn initNode(self: *UnionFindNode, bb: *BasicBlock, dfs_number: usize) void {
        self.parent = self;
        self.bb = bb;
        self.dfs_number = dfs_number;
        self.loop = null;
    }

    const Compress = struct {
        node: *UnionFindNode,

        pub fn apply(c: Compress, iter: *UnionFindNode) void {
            iter.unite(c.node.parent);
        }
    };

    // Union/Find Algorithm - The find routine.
    //
    // Implemented with Path Compression (inner loops are only
    // visited and collapsed once, however, deep nests would still
    // result in significant traversals).
    fn findSet(self: *UnionFindNode) *UnionFindNode {
        var node_list: Vector(*UnionFindNode) = .{};
        defer node_list.deinit();

        var node = self;
        while (node != node.parent) {
            if (node.parent != node.parent.parent) node_list.append(node);
            node = node.parent;
        }

        // Path Compression, all nodes' parents point to the 1st level parent.
        node_list.forEach(Compress{ .node = self });
        return node;
    }

    // Union/Find Algorithm - The union routine (`union` is a word of Zig's own).
    //
    // Trivial. Assigning parent pointer is enough,
    // we rely on path compression.
    fn unite(self: *UnionFindNode, basic_block: *UnionFindNode) void {
        self.parent = basic_block;
    }
};

const LoopTesterApp = struct {
    cfg: ControlFlowGraph,
    lsg: LoopStructureGraph,

    fn init() LoopTesterApp {
        var app: LoopTesterApp = .{ .cfg = .{}, .lsg = LoopStructureGraph.init() };
        _ = app.cfg.createNode(0);
        return app;
    }

    fn deinit(self: *LoopTesterApp) void {
        self.lsg.deinit();
        self.cfg.deinit();
    }

    // Create 4 basic blocks, corresponding to and if/then/else clause
    // with a CFG that looks like a diamond
    fn buildDiamond(self: *LoopTesterApp, start: usize) usize {
        const bb0 = start;
        _ = BasicBlockEdge.create(&self.cfg, bb0, bb0 + 1);
        _ = BasicBlockEdge.create(&self.cfg, bb0, bb0 + 2);
        _ = BasicBlockEdge.create(&self.cfg, bb0 + 1, bb0 + 3);
        _ = BasicBlockEdge.create(&self.cfg, bb0 + 2, bb0 + 3);

        return bb0 + 3;
    }

    // Connect two existing nodes
    fn buildConnect(self: *LoopTesterApp, start: usize, end: usize) void {
        _ = BasicBlockEdge.create(&self.cfg, start, end);
    }

    // Form a straight connected sequence of n basic blocks
    fn buildStraight(self: *LoopTesterApp, start: usize, n: usize) usize {
        var i: usize = 0;
        while (i < n) : (i += 1) {
            self.buildConnect(start + i, start + i + 1);
        }
        return start + n;
    }

    // Construct a simple loop with two diamonds in it
    fn buildBaseLoop(self: *LoopTesterApp, from: usize) usize {
        const header = self.buildStraight(from, 1);
        const diamond1 = self.buildDiamond(header);
        const d11 = self.buildStraight(diamond1, 1);
        const diamond2 = self.buildDiamond(d11);
        var footer = self.buildStraight(diamond2, 1);
        self.buildConnect(diamond2, d11);
        self.buildConnect(diamond1, header);

        self.buildConnect(footer, from);
        footer = self.buildStraight(footer, 1);
        return footer;
    }

    fn main(
        self: *LoopTesterApp,
        num_dummy_loops: usize,
        find_loop_iterations: usize,
        par_loops: usize,
        ppar_loops: usize,
        pppar_loops: usize,
    ) [2]usize {
        self.constructSimpleCFG();
        self.addDummyLoops(num_dummy_loops);
        self.constructCFG(par_loops, ppar_loops, pppar_loops);

        // Performing Loop Recognition, 1 Iteration, then findLoopIteration
        self.findLoops(&self.lsg);
        var i: usize = 0;
        while (i < find_loop_iterations) : (i += 1) {
            var fresh = LoopStructureGraph.init();
            self.findLoops(&fresh);
            fresh.deinit();
        }

        self.lsg.calculateNestingLevel();
        return .{ self.lsg.getNumLoops(), self.cfg.getNumNodes() };
    }

    fn constructCFG(self: *LoopTesterApp, par_loops: usize, ppar_loops: usize, pppar_loops: usize) void {
        var n: usize = 2;

        var parlooptrees: usize = 0;
        while (parlooptrees < par_loops) : (parlooptrees += 1) {
            _ = self.cfg.createNode(n + 1);
            self.buildConnect(2, n + 1);
            n += 1;

            var i: usize = 0;
            while (i < ppar_loops) : (i += 1) {
                const top = n;
                n = self.buildStraight(n, 1);
                var j: usize = 0;
                while (j < pppar_loops) : (j += 1) {
                    n = self.buildBaseLoop(n);
                }
                const bottom = self.buildStraight(n, 1);
                self.buildConnect(n, top);
                n = bottom;
            }
            self.buildConnect(n, 1);
        }
    }

    fn addDummyLoops(self: *LoopTesterApp, num_dummy_loops: usize) void {
        var dummyloop: usize = 0;
        while (dummyloop < num_dummy_loops) : (dummyloop += 1) {
            self.findLoops(&self.lsg);
        }
    }

    fn findLoops(self: *LoopTesterApp, loop_structure: *LoopStructureGraph) void {
        var finder = HavlakLoopFinder.init(&self.cfg, loop_structure);
        defer finder.deinit();
        finder.findLoops();
    }

    fn constructSimpleCFG(self: *LoopTesterApp) void {
        _ = self.cfg.createNode(0);
        _ = self.buildBaseLoop(0);
        _ = self.cfg.createNode(1);
        _ = BasicBlockEdge.create(&self.cfg, 0, 2);
    }
};

const BasicBlockClass = enum {
    bb_top, // uninitialized
    bb_nonheader, // a regular BB
    bb_reducible, // reducible loop
    bb_self, // single BB loop
    bb_irreducible, // irreducible loop
    bb_dead, // a dead BB
    bb_last, // Sentinel
};

// Marker for uninitialized nodes.
const UNVISITED: usize = std.math.maxInt(i32);

// Safeguard against pathological algorithm behavior.
const MAXNONBACKPREDS: usize = 32 * 1024;

const HavlakLoopFinder = struct {
    cfg: *ControlFlowGraph, // Control Flow Graph
    lsg: *LoopStructureGraph, // Loop Structure Graph

    non_back_preds: Vector(*Set(usize)) = .{},
    back_preds: Vector(*Vector(usize)) = .{},
    number: IdentityDictionary(*BasicBlock, usize),
    max_size: usize = 0,
    made: usize = 0,
    header: []usize = &.{},
    types: []BasicBlockClass = &.{},
    last: []usize = &.{},
    nodes: []*UnionFindNode = &.{},

    fn init(cfg: *ControlFlowGraph, lsg: *LoopStructureGraph) HavlakLoopFinder {
        return .{ .cfg = cfg, .lsg = lsg, .number = IdentityDictionary(*BasicBlock, usize).init() };
    }

    const SetDestroyer = struct {
        pub fn apply(_: SetDestroyer, set: *Set(usize)) void {
            set.deinit();
            memory.destroy(set);
        }
    };

    const ListDestroyer = struct {
        pub fn apply(_: ListDestroyer, list: *Vector(usize)) void {
            list.deinit();
            memory.destroy(list);
        }
    };

    fn deinit(self: *HavlakLoopFinder) void {
        self.non_back_preds.forEach(SetDestroyer{});
        self.non_back_preds.deinit();
        self.back_preds.forEach(ListDestroyer{});
        self.back_preds.deinit();
        self.number.deinit();
        for (self.nodes[0..self.made]) |node| memory.destroy(node);
        if (self.max_size != 0) {
            memory.free(self.header);
            memory.free(self.types);
            memory.free(self.last);
            memory.free(self.nodes);
        }
    }

    // As described in the paper, determine whether a node 'w' is a
    // "true" ancestor for node 'v'.
    //
    // Dominance can be tested quickly using a pre-order trick
    // for depth-first spanning trees. This is why DFS is the first
    // thing to run below.
    fn isAncestor(self: *const HavlakLoopFinder, w: usize, v: usize) bool {
        return w <= v and v <= self.last[w];
    }

    // DFS - Depth-First-Search
    //
    // DESCRIPTION:
    // Simple depth first traversal along out edges with node numbering.
    fn doDFS(self: *HavlakLoopFinder, current_node: *BasicBlock, current: usize) usize {
        self.nodes[current].initNode(current_node, current);
        self.number.atPut(current_node, current);

        var last_id = current;
        const outer_blocks = &current_node.out_edges;

        var i: usize = 0;
        while (i < outer_blocks.size()) : (i += 1) {
            const target = outer_blocks.at(i).?;
            if (self.number.at(target).? == UNVISITED) {
                last_id = self.doDFS(target, last_id + 1);
            }
        }

        self.last[current] = last_id;
        return last_id;
    }

    const MarkUnvisited = struct {
        finder: *HavlakLoopFinder,

        pub fn apply(c: MarkUnvisited, bb: *BasicBlock) void {
            c.finder.number.atPut(bb, UNVISITED);
        }
    };

    fn initAllNodes(self: *HavlakLoopFinder) void {
        // Step a:
        //   - initialize all nodes as unvisited.
        //   - depth-first traversal and numbering.
        //   - unreached BB's are marked as dead.
        self.cfg.getBasicBlocks().forEach(MarkUnvisited{ .finder = self });

        _ = self.doDFS(self.cfg.getStartBasicBlock().?, 0);
    }

    fn identifyEdges(self: *HavlakLoopFinder, size: usize) void {
        // Step b:
        //   - iterate over all nodes.
        //
        //   A backedge comes from a descendant in the DFS tree, and non-backedges
        //   from non-descendants (following Tarjan).
        //
        //   - check incoming edges 'v' and add them to either
        //     - the list of backedges (backPreds) or
        //     - the list of non-backedges (nonBackPreds)
        var w: usize = 0;
        while (w < size) : (w += 1) {
            self.header[w] = 0;
            self.types[w] = .bb_nonheader;

            if (self.nodes[w].bb) |node_w| {
                self.processEdges(node_w, w);
            } else {
                self.types[w] = .bb_dead;
            }
        }
    }

    const SortEdge = struct {
        finder: *HavlakLoopFinder,
        w: usize,

        pub fn apply(c: SortEdge, node_v: *BasicBlock) void {
            const f = c.finder;
            const v = f.number.at(node_v).?;
            if (v != UNVISITED) {
                if (f.isAncestor(c.w, v)) {
                    f.back_preds.at(c.w).?.append(v);
                } else {
                    f.non_back_preds.at(c.w).?.add(v);
                }
            }
        }
    };

    fn processEdges(self: *HavlakLoopFinder, node_w: *BasicBlock, w: usize) void {
        if (node_w.getNumPred() > 0) {
            node_w.in_edges.forEach(SortEdge{ .finder = self, .w = w });
        }
    }

    const CopyTo = struct {
        work_list: *Vector(*UnionFindNode),

        pub fn apply(c: CopyTo, niter: *UnionFindNode) void {
            c.work_list.append(niter);
        }
    };

    // Find loops and build loop forest using Havlak's algorithm, which
    // is derived from Tarjan. Variable names and step numbering has
    // been chosen to be identical to the nomenclature in Havlak's
    // paper (which, in turn, is similar to the one used by Tarjan).
    fn findLoops(self: *HavlakLoopFinder) void {
        if (self.cfg.getStartBasicBlock() == null) return;

        const size = self.cfg.getNumNodes();

        self.non_back_preds.removeAll();
        self.back_preds.removeAll();
        self.number.removeAll();
        if (size > self.max_size) {
            self.header = memory.alloc(usize, size);
            self.types = memory.alloc(BasicBlockClass, size);
            self.last = memory.alloc(usize, size);
            self.nodes = memory.alloc(*UnionFindNode, size);
            self.max_size = size;
        }

        var i: usize = 0;
        while (i < size) : (i += 1) {
            const set = memory.create(Set(usize));
            set.* = Set(usize).init();
            self.non_back_preds.append(set);
            const list = memory.create(Vector(usize));
            list.* = .{};
            self.back_preds.append(list);
            const node = memory.create(UnionFindNode);
            node.* = .{};
            self.nodes[i] = node;
            self.made = i + 1;
        }

        self.initAllNodes();
        self.identifyEdges(size);

        // Start node is root of all other loops.
        self.header[0] = 0;

        // Step c:
        //
        // The outer loop, unchanged from Tarjan. It does nothing except
        // for those nodes which are the destinations of backedges.
        // For a header node w, we chase backward from the sources of the
        // backedges adding nodes to the set P, representing the body of
        // the loop headed by w.
        //
        // By running through the nodes in reverse of the DFST preorder,
        // we ensure that inner loop headers will be processed before the
        // headers for surrounding loops.
        var w = size;
        while (w > 0) {
            w -= 1;
            // this is 'P' in Havlak's paper
            var node_pool: Vector(*UnionFindNode) = .{};
            defer node_pool.deinit();

            if (self.nodes[w].bb) |node_w| {
                self.stepD(w, &node_pool);

                // Copy nodePool to workList.
                var work_list: Vector(*UnionFindNode) = .{};
                defer work_list.deinit();
                node_pool.forEach(CopyTo{ .work_list = &work_list });

                if (node_pool.size() != 0) self.types[w] = .bb_reducible;

                // work the list...
                while (!work_list.isEmpty()) {
                    const x = work_list.removeFirst().?;

                    // Step e:
                    //
                    // Step e represents the main difference from Tarjan's method.
                    // Chasing upwards from the sources of a node w's backedges. If
                    // there is a node y' that is not a descendant of w, w is marked
                    // the header of an irreducible loop, there is another entry
                    // into this loop that avoids w.

                    // The algorithm has degenerated. Break and
                    // return in this case.
                    const non_back_size = self.non_back_preds.at(x.dfs_number).?.size();
                    if (non_back_size > MAXNONBACKPREDS) return;
                    self.stepEProcessNonBackPreds(w, &node_pool, &work_list, x);
                }

                // Collapse/Unionize nodes in a SCC to a single node
                // For every SCC found, create a loop descriptor and link it in.
                if ((node_pool.size() > 0) or (self.types[w] == .bb_self)) {
                    const loop = self.lsg.createNewLoop(node_w, self.types[w] != .bb_irreducible);
                    self.setLoopAttributes(w, &node_pool, loop);
                }
            }
        } // Step c
    } // findLoops

    const IsNode = struct {
        node: *UnionFindNode,

        pub fn check(c: IsNode, e: *UnionFindNode) bool {
            return e == c.node;
        }
    };

    const StepE = struct {
        finder: *HavlakLoopFinder,
        w: usize,
        node_pool: *Vector(*UnionFindNode),
        work_list: *Vector(*UnionFindNode),

        pub fn apply(c: StepE, iter: usize) void {
            const f = c.finder;
            const y = f.nodes[iter];
            const ydash = y.findSet();

            if (!f.isAncestor(c.w, ydash.dfs_number)) {
                f.types[c.w] = .bb_irreducible;
                f.non_back_preds.at(c.w).?.add(ydash.dfs_number);
            } else {
                if (ydash.dfs_number != c.w) {
                    if (!c.node_pool.hasSome(IsNode{ .node = ydash })) {
                        c.work_list.append(ydash);
                        c.node_pool.append(ydash);
                    }
                }
            }
        }
    };

    fn stepEProcessNonBackPreds(
        self: *HavlakLoopFinder,
        w: usize,
        node_pool: *Vector(*UnionFindNode),
        work_list: *Vector(*UnionFindNode),
        x: *UnionFindNode,
    ) void {
        self.non_back_preds.at(x.dfs_number).?.forEach(
            StepE{ .finder = self, .w = w, .node_pool = node_pool, .work_list = work_list },
        );
    }

    const SetAttributes = struct {
        finder: *HavlakLoopFinder,
        w: usize,
        loop: *SimpleLoop,

        pub fn apply(c: SetAttributes, node: *UnionFindNode) void {
            // Add nodes to loop descriptor.
            c.finder.header[node.dfs_number] = c.w;
            node.unite(c.finder.nodes[c.w]);

            // Nested loops are not added, but linked together.
            if (node.loop) |inner| {
                inner.setParent(c.loop);
            } else {
                c.loop.addNode(node.bb.?);
            }
        }
    };

    fn setLoopAttributes(self: *HavlakLoopFinder, w: usize, node_pool: *Vector(*UnionFindNode), loop: *SimpleLoop) void {
        // At this point, one can set attributes to the loop, such as:
        //
        // the bottom node:
        //    iter  = backPreds[w].begin();
        //    loop bottom is: nodes[iter].node);
        //
        // the number of backedges:
        //    backPreds[w].size()
        //
        // whether this loop is reducible:
        //    type[w] != BasicBlockClass.BB_IRREDUCIBLE
        self.nodes[w].loop = loop;

        node_pool.forEach(SetAttributes{ .finder = self, .w = w, .loop = loop });
    }

    const StepD = struct {
        finder: *HavlakLoopFinder,
        w: usize,
        node_pool: *Vector(*UnionFindNode),

        pub fn apply(c: StepD, v: usize) void {
            if (v != c.w) {
                c.node_pool.append(c.finder.nodes[v].findSet());
            } else {
                c.finder.types[c.w] = .bb_self;
            }
        }
    };

    fn stepD(self: *HavlakLoopFinder, w: usize, node_pool: *Vector(*UnionFindNode)) void {
        self.back_preds.at(w).?.forEach(StepD{ .finder = self, .w = w, .node_pool = node_pool });
    }
};
