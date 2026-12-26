// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: Apache-2.0 AND MIT
//
// Havlak, from Are We Fast Yet, in Rust.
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

use crate::benchmark::{Benchmark, Outcome};
use crate::som::{CustomHash, IdentityDictionary, IdentitySet, Set, Vector};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

// How the suite's shared objects are held here. A block and a loop are pointed at from many places and are
// changed after they are made: each is an `Rc` whose changing parts are cells. Blocks point at each other
// in cycles, and so do a loop and its children: the graph that holds them cuts those links when it is
// dropped, so that nothing is left behind. A union-find node lies in the finder's array and is named by its
// place there, which is the depth-first number the suite keeps in it anyway.

pub struct Havlak;

impl Havlak {
    pub fn new() -> Havlak {
        Havlak
    }

    fn verify(&self, r: [usize; 2], inner_iterations: i32) -> bool {
        match inner_iterations {
            15000 => r[0] == 46602 && r[1] == 5213,
            1500 => r[0] == 6102 && r[1] == 5213,
            150 => r[0] == 2052 && r[1] == 5213,
            15 => r[0] == 1647 && r[1] == 5213,
            1 => r[0] == 1605 && r[1] == 5213,
            _ => {
                println!("No verification result for {} found", inner_iterations);
                println!("Result is: {}, {}", r[0], r[1]);
                false
            }
        }
    }
}

impl Benchmark for Havlak {
    fn inner_benchmark_loop(&mut self, inner_iterations: i32) -> bool {
        let result =
            LoopTesterApp::new().main(inner_iterations as usize, 50, 10 /* was 100 */, 10, 5);
        self.verify(result, inner_iterations)
    }

    fn benchmark(&mut self) -> Outcome {
        panic!("Should never be reached");
    }

    fn verify_result(&mut self, _result: Outcome) -> bool {
        panic!("Should never be reached");
    }
}

struct BasicBlock {
    in_edges: RefCell<Vector<Rc<BasicBlock>>>,
    out_edges: RefCell<Vector<Rc<BasicBlock>>>,
    name: usize,
}

impl BasicBlock {
    fn new(name: usize) -> Rc<BasicBlock> {
        Rc::new(BasicBlock {
            name,
            in_edges: RefCell::new(Vector::with_size(2)),
            out_edges: RefCell::new(Vector::with_size(2)),
        })
    }

    fn get_num_pred(&self) -> usize {
        self.in_edges.borrow().size()
    }

    fn add_out_edge(&self, to: Rc<BasicBlock>) {
        self.out_edges.borrow_mut().append(to);
    }

    fn add_in_edge(&self, from: Rc<BasicBlock>) {
        self.in_edges.borrow_mut().append(from);
    }
}

impl CustomHash for BasicBlock {
    fn custom_hash(&self) -> i32 {
        self.name as i32
    }
}

struct BasicBlockEdge {
    from: Rc<BasicBlock>,
    to: Rc<BasicBlock>,
}

impl BasicBlockEdge {
    fn create(cfg: &mut ControlFlowGraph, from_name: usize, to_name: usize) {
        let from = cfg.create_node(from_name);
        let to = cfg.create_node(to_name);

        from.add_out_edge(to.clone());
        to.add_in_edge(from.clone());

        cfg.add_edge(BasicBlockEdge { from, to });
    }
}

struct ControlFlowGraph {
    basic_block_map: Vector<Rc<BasicBlock>>,
    start_node: Option<Rc<BasicBlock>>,
    edge_list: Vector<BasicBlockEdge>,
}

impl ControlFlowGraph {
    fn new() -> ControlFlowGraph {
        ControlFlowGraph {
            start_node: None,
            basic_block_map: Vector::new(),
            edge_list: Vector::new(),
        }
    }

    fn create_node(&mut self, name: usize) -> Rc<BasicBlock> {
        let node;
        if self.basic_block_map.at(name).is_some() {
            node = self.basic_block_map.at(name).expect("a block").clone();
        } else {
            node = BasicBlock::new(name);
            self.basic_block_map.at_put(name, node.clone());
        }

        if self.get_num_nodes() == 1 {
            self.start_node = Some(node.clone());
        }
        node
    }

    fn add_edge(&mut self, edge: BasicBlockEdge) {
        self.edge_list.append(edge);
    }

    fn get_num_nodes(&self) -> usize {
        self.basic_block_map.size()
    }

    fn get_start_basic_block(&self) -> Option<&Rc<BasicBlock>> {
        self.start_node.as_ref()
    }

    fn get_basic_blocks(&self) -> &Vector<Rc<BasicBlock>> {
        &self.basic_block_map
    }
}

impl Drop for ControlFlowGraph {
    fn drop(&mut self) {
        self.basic_block_map.for_each(|bb| {
            *bb.in_edges.borrow_mut() = Vector::new();
            *bb.out_edges.borrow_mut() = Vector::new();
        });
    }
}

struct SimpleLoop {
    basic_blocks: RefCell<IdentitySet<Rc<BasicBlock>>>,
    children: RefCell<IdentitySet<Rc<SimpleLoop>>>,
    parent: RefCell<Option<Rc<SimpleLoop>>>,
    header: Option<Rc<BasicBlock>>,
    is_reducible: bool,
    is_root: Cell<bool>,
    nesting_level: Cell<usize>,
    counter: Cell<usize>,
    depth_level: Cell<usize>,
}

impl SimpleLoop {
    fn new(bb: Option<Rc<BasicBlock>>, is_reducible: bool) -> Rc<SimpleLoop> {
        let simple_loop = SimpleLoop {
            is_reducible,
            parent: RefCell::new(None),
            is_root: Cell::new(false),
            nesting_level: Cell::new(0),
            depth_level: Cell::new(0),
            counter: Cell::new(0),
            basic_blocks: RefCell::new(IdentitySet::new()),
            children: RefCell::new(IdentitySet::new()),
            header: bb.clone(),
        };

        if let Some(bb) = bb {
            simple_loop.basic_blocks.borrow_mut().add(bb);
        }
        Rc::new(simple_loop)
    }

    fn add_node(&self, bb: Rc<BasicBlock>) {
        self.basic_blocks.borrow_mut().add(bb);
    }

    fn add_child_loop(&self, child: Rc<SimpleLoop>) {
        self.children.borrow_mut().add(child);
    }

    fn set_parent(this: &Rc<SimpleLoop>, parent: &Rc<SimpleLoop>) {
        *this.parent.borrow_mut() = Some(parent.clone());
        parent.add_child_loop(this.clone());
    }

    fn set_is_root(&self) {
        self.is_root.set(true);
    }

    fn set_nesting_level(&self, level: usize) {
        self.nesting_level.set(level);
        if level == 0 {
            self.set_is_root();
        }
    }
}

struct LoopStructureGraph {
    root: Rc<SimpleLoop>,
    loops: Vector<Rc<SimpleLoop>>,
    loop_counter: usize,
}

impl LoopStructureGraph {
    fn new() -> LoopStructureGraph {
        let mut lsg = LoopStructureGraph {
            loop_counter: 0,
            loops: Vector::new(),
            root: SimpleLoop::new(None, true),
        };
        lsg.root.set_nesting_level(0);
        lsg.root.counter.set(lsg.loop_counter);
        lsg.loop_counter += 1;
        lsg.loops.append(lsg.root.clone());
        lsg
    }

    fn create_new_loop(
        &mut self,
        bb: Option<Rc<BasicBlock>>,
        is_reducible: bool,
    ) -> Rc<SimpleLoop> {
        let simple_loop = SimpleLoop::new(bb, is_reducible);
        simple_loop.counter.set(self.loop_counter);
        self.loop_counter += 1;
        self.loops.append(simple_loop.clone());
        simple_loop
    }

    fn calculate_nesting_level(&self) {
        // link up all 1st level loops to artificial root node.
        self.loops.for_each(|liter| {
            if !liter.is_root.get() {
                if liter.parent.borrow().is_none() {
                    SimpleLoop::set_parent(liter, &self.root);
                }
            }
        });

        // recursively traverse the tree and assign levels.
        self.calculate_nesting_level_rec(&self.root, 0);
    }

    fn calculate_nesting_level_rec(&self, simple_loop: &Rc<SimpleLoop>, depth: usize) {
        simple_loop.depth_level.set(depth);
        simple_loop.children.borrow().for_each(|liter| {
            self.calculate_nesting_level_rec(liter, depth + 1);

            simple_loop.set_nesting_level(std::cmp::max(
                simple_loop.nesting_level.get(),
                1 + liter.nesting_level.get(),
            ));
        });
    }

    fn get_num_loops(&self) -> usize {
        self.loops.size()
    }
}

impl Drop for LoopStructureGraph {
    fn drop(&mut self) {
        self.loops.for_each(|simple_loop| {
            *simple_loop.parent.borrow_mut() = None;
            *simple_loop.children.borrow_mut() = IdentitySet::new();
        });
    }
}

struct UnionFindNode {
    parent: usize,
    bb: Option<Rc<BasicBlock>>,
    simple_loop: Option<Rc<SimpleLoop>>,
    dfs_number: usize,
}

impl UnionFindNode {
    fn new() -> Box<UnionFindNode> {
        Box::new(UnionFindNode {
            parent: 0,
            bb: None,
            simple_loop: None,
            dfs_number: 0,
        })
    }

    // Initialize this node.
    fn init_node(&mut self, bb: Rc<BasicBlock>, dfs_number: usize) {
        self.parent = dfs_number;
        self.bb = Some(bb);
        self.dfs_number = dfs_number;
        self.simple_loop = None;
    }

    // Union/Find Algorithm - The union routine.
    //
    // Trivial. Assigning parent pointer is enough,
    // we rely on path compression.
    fn union(&mut self, basic_block: usize) {
        self.parent = basic_block;
    }
}

// Union/Find Algorithm - The find routine.
//
// Implemented with Path Compression (inner loops are only
// visited and collapsed once, however, deep nests would still
// result in significant traversals).
fn find_set(nodes: &mut [Box<UnionFindNode>], this: usize) -> usize {
    let mut node_list: Vector<usize> = Vector::new();

    let mut node = this;
    while node != nodes[node].parent {
        let parent = nodes[node].parent;
        if parent != nodes[parent].parent {
            node_list.append(node);
        }
        node = parent;
    }

    // Path Compression, all nodes' parents point to the 1st level parent.
    node_list.for_each(|iter| {
        let parent = nodes[this].parent;
        nodes[*iter].union(parent);
    });
    node
}

struct LoopTesterApp {
    cfg: ControlFlowGraph,
    lsg: LoopStructureGraph,
}

impl LoopTesterApp {
    fn new() -> LoopTesterApp {
        let mut app = LoopTesterApp {
            cfg: ControlFlowGraph::new(),
            lsg: LoopStructureGraph::new(),
        };
        app.cfg.create_node(0);
        app
    }

    // Create 4 basic blocks, corresponding to and if/then/else clause
    // with a CFG that looks like a diamond
    fn build_diamond(&mut self, start: usize) -> usize {
        let bb0 = start;
        BasicBlockEdge::create(&mut self.cfg, bb0, bb0 + 1);
        BasicBlockEdge::create(&mut self.cfg, bb0, bb0 + 2);
        BasicBlockEdge::create(&mut self.cfg, bb0 + 1, bb0 + 3);
        BasicBlockEdge::create(&mut self.cfg, bb0 + 2, bb0 + 3);

        bb0 + 3
    }

    // Connect two existing nodes
    fn build_connect(&mut self, start: usize, end: usize) {
        BasicBlockEdge::create(&mut self.cfg, start, end);
    }

    // Form a straight connected sequence of n basic blocks
    fn build_straight(&mut self, start: usize, n: usize) -> usize {
        for i in 0..n {
            self.build_connect(start + i, start + i + 1);
        }
        start + n
    }

    // Construct a simple loop with two diamonds in it
    fn build_base_loop(&mut self, from: usize) -> usize {
        let header = self.build_straight(from, 1);
        let diamond1 = self.build_diamond(header);
        let d11 = self.build_straight(diamond1, 1);
        let diamond2 = self.build_diamond(d11);
        let mut footer = self.build_straight(diamond2, 1);
        self.build_connect(diamond2, d11);
        self.build_connect(diamond1, header);

        self.build_connect(footer, from);
        footer = self.build_straight(footer, 1);
        footer
    }

    fn main(
        &mut self,
        num_dummy_loops: usize,
        find_loop_iterations: usize,
        par_loops: usize,
        ppar_loops: usize,
        pppar_loops: usize,
    ) -> [usize; 2] {
        self.construct_simple_cfg();
        self.add_dummy_loops(num_dummy_loops);
        self.construct_cfg(par_loops, ppar_loops, pppar_loops);

        // Performing Loop Recognition, 1 Iteration, then findLoopIteration
        LoopTesterApp::find_loops(&self.cfg, &mut self.lsg);
        for _ in 0..find_loop_iterations {
            LoopTesterApp::find_loops(&self.cfg, &mut LoopStructureGraph::new());
        }

        self.lsg.calculate_nesting_level();
        [self.lsg.get_num_loops(), self.cfg.get_num_nodes()]
    }

    fn construct_cfg(&mut self, par_loops: usize, ppar_loops: usize, pppar_loops: usize) {
        let mut n = 2;

        for _ in 0..par_loops {
            self.cfg.create_node(n + 1);
            self.build_connect(2, n + 1);
            n += 1;

            for _ in 0..ppar_loops {
                let top = n;
                n = self.build_straight(n, 1);
                for _ in 0..pppar_loops {
                    n = self.build_base_loop(n);
                }
                let bottom = self.build_straight(n, 1);
                self.build_connect(n, top);
                n = bottom;
            }
            self.build_connect(n, 1);
        }
    }

    fn add_dummy_loops(&mut self, num_dummy_loops: usize) {
        for _ in 0..num_dummy_loops {
            LoopTesterApp::find_loops(&self.cfg, &mut self.lsg);
        }
    }

    fn find_loops(cfg: &ControlFlowGraph, loop_structure: &mut LoopStructureGraph) {
        let mut finder = HavlakLoopFinder::new(cfg, loop_structure);
        finder.find_loops();
    }

    fn construct_simple_cfg(&mut self) {
        self.cfg.create_node(0);
        self.build_base_loop(0);
        self.cfg.create_node(1);
        BasicBlockEdge::create(&mut self.cfg, 0, 2);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum BasicBlockClass {
    BbTop,         // uninitialized
    BbNonHeader,   // a regular BB
    BbReducible,   // reducible loop
    BbSelf,        // single BB loop
    BbIrreducible, // irreducible loop
    BbDead,        // a dead BB
    BbLast,        // Sentinel
}

// Marker for uninitialized nodes.
const UNVISITED: usize = i32::MAX as usize;

// Safeguard against pathological algorithm behavior.
const MAXNONBACKPREDS: usize = 32 * 1024;

struct HavlakLoopFinder<'a> {
    cfg: &'a ControlFlowGraph,       // Control Flow Graph
    lsg: &'a mut LoopStructureGraph, // Loop Structure Graph

    non_back_preds: Vector<Rc<RefCell<Set<usize>>>>,
    back_preds: Vector<Rc<RefCell<Vector<usize>>>>,
    number: IdentityDictionary<Rc<BasicBlock>, usize>,
    max_size: usize,
    header: Vec<usize>,
    types: Vec<BasicBlockClass>,
    last: Vec<usize>,
    nodes: Vec<Box<UnionFindNode>>,
}

impl<'a> HavlakLoopFinder<'a> {
    fn new(cfg: &'a ControlFlowGraph, lsg: &'a mut LoopStructureGraph) -> HavlakLoopFinder<'a> {
        HavlakLoopFinder {
            cfg,
            lsg,
            non_back_preds: Vector::new(),
            back_preds: Vector::new(),
            number: IdentityDictionary::new(),
            max_size: 0,
            header: Vec::new(),
            types: Vec::new(),
            last: Vec::new(),
            nodes: Vec::new(),
        }
    }

    // As described in the paper, determine whether a node 'w' is a
    // "true" ancestor for node 'v'.
    //
    // Dominance can be tested quickly using a pre-order trick
    // for depth-first spanning trees. This is why DFS is the first
    // thing to run below.
    fn is_ancestor(&self, w: usize, v: usize) -> bool {
        w <= v && v <= self.last[w]
    }

    // DFS - Depth-First-Search
    //
    // DESCRIPTION:
    // Simple depth first traversal along out edges with node numbering.
    fn do_dfs(&mut self, current_node: &Rc<BasicBlock>, current: usize) -> usize {
        self.nodes[current].init_node(current_node.clone(), current);
        self.number.at_put(current_node.clone(), current);

        let mut last_id = current;
        let outer_blocks = current_node.out_edges.borrow();

        for i in 0..outer_blocks.size() {
            let target = outer_blocks.at(i).expect("a block");
            if self.number.at(target) == Some(UNVISITED) {
                last_id = self.do_dfs(target, last_id + 1);
            }
        }

        self.last[current] = last_id;
        last_id
    }

    fn init_all_nodes(&mut self) {
        // Step a:
        //   - initialize all nodes as unvisited.
        //   - depth-first traversal and numbering.
        //   - unreached BB's are marked as dead.
        let number = &mut self.number;
        self.cfg
            .get_basic_blocks()
            .for_each(|bb| number.at_put(bb.clone(), UNVISITED));

        let start = self
            .cfg
            .get_start_basic_block()
            .expect("a start block")
            .clone();
        self.do_dfs(&start, 0);
    }

    fn identify_edges(&mut self, size: usize) {
        // Step b:
        //   - iterate over all nodes.
        //
        //   A backedge comes from a descendant in the DFS tree, and non-backedges
        //   from non-descendants (following Tarjan).
        //
        //   - check incoming edges 'v' and add them to either
        //     - the list of backedges (backPreds) or
        //     - the list of non-backedges (nonBackPreds)
        for w in 0..size {
            self.header[w] = 0;
            self.types[w] = BasicBlockClass::BbNonHeader;

            match self.nodes[w].bb.clone() {
                None => self.types[w] = BasicBlockClass::BbDead,
                Some(node_w) => self.process_edges(&node_w, w),
            }
        }
    }

    fn process_edges(&self, node_w: &Rc<BasicBlock>, w: usize) {
        if node_w.get_num_pred() > 0 {
            node_w.in_edges.borrow().for_each(|node_v| {
                let v = self.number.at(node_v).expect("a number");
                if v != UNVISITED {
                    if self.is_ancestor(w, v) {
                        self.back_preds
                            .at(w)
                            .expect("a list")
                            .borrow_mut()
                            .append(v);
                    } else {
                        self.non_back_preds
                            .at(w)
                            .expect("a set")
                            .borrow_mut()
                            .add(v);
                    }
                }
            });
        }
    }

    // Find loops and build loop forest using Havlak's algorithm, which
    // is derived from Tarjan. Variable names and step numbering has
    // been chosen to be identical to the nomenclature in Havlak's
    // paper (which, in turn, is similar to the one used by Tarjan).
    fn find_loops(&mut self) {
        if self.cfg.get_start_basic_block().is_none() {
            return;
        }

        let size = self.cfg.get_num_nodes();

        self.non_back_preds.remove_all();
        self.back_preds.remove_all();
        self.number.remove_all();
        if size > self.max_size {
            self.header = vec![0; size];
            self.types = vec![BasicBlockClass::BbTop; size];
            self.last = vec![0; size];
            self.nodes = Vec::with_capacity(size);
            self.max_size = size;
        }

        for _ in 0..size {
            self.non_back_preds
                .append(Rc::new(RefCell::new(Set::new())));
            self.back_preds.append(Rc::new(RefCell::new(Vector::new())));
            self.nodes.push(UnionFindNode::new());
        }

        self.init_all_nodes();
        self.identify_edges(size);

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
        for w in (0..size).rev() {
            // this is 'P' in Havlak's paper
            let mut node_pool: Vector<usize> = Vector::new();

            if let Some(node_w) = self.nodes[w].bb.clone() {
                self.step_d(w, &mut node_pool);

                // Copy nodePool to workList.
                let mut work_list: Vector<usize> = Vector::new();
                node_pool.for_each(|niter| work_list.append(*niter));

                if node_pool.size() != 0 {
                    self.types[w] = BasicBlockClass::BbReducible;
                }

                // work the list...
                while !work_list.is_empty() {
                    let x = work_list.remove_first().expect("a node");

                    // Step e:
                    //
                    // Step e represents the main difference from Tarjan's method.
                    // Chasing upwards from the sources of a node w's backedges. If
                    // there is a node y' that is not a descendant of w, w is marked
                    // the header of an irreducible loop, there is another entry
                    // into this loop that avoids w.

                    // The algorithm has degenerated. Break and
                    // return in this case.
                    let x_number = self.nodes[x].dfs_number;
                    let non_back_size = self
                        .non_back_preds
                        .at(x_number)
                        .expect("a set")
                        .borrow()
                        .size();
                    if non_back_size > MAXNONBACKPREDS {
                        return;
                    }
                    self.step_e_process_non_back_preds(w, &mut node_pool, &mut work_list, x);
                }

                // Collapse/Unionize nodes in a SCC to a single node
                // For every SCC found, create a loop descriptor and link it in.
                if (node_pool.size() > 0) || (self.types[w] == BasicBlockClass::BbSelf) {
                    let reducible = self.types[w] != BasicBlockClass::BbIrreducible;
                    let simple_loop = self.lsg.create_new_loop(Some(node_w), reducible);
                    self.set_loop_attributes(w, &node_pool, &simple_loop);
                }
            }
        } // Step c
    } // findLoops

    fn step_e_process_non_back_preds(
        &mut self,
        w: usize,
        node_pool: &mut Vector<usize>,
        work_list: &mut Vector<usize>,
        x: usize,
    ) {
        let x_number = self.nodes[x].dfs_number;
        let preds = self.non_back_preds.at(x_number).expect("a set").clone();
        preds.borrow().for_each(|iter| {
            let y = *iter;
            let ydash = find_set(&mut self.nodes, y);
            let ydash_number = self.nodes[ydash].dfs_number;

            if !self.is_ancestor(w, ydash_number) {
                self.types[w] = BasicBlockClass::BbIrreducible;
                self.non_back_preds
                    .at(w)
                    .expect("a set")
                    .borrow_mut()
                    .add(ydash_number);
            } else {
                if ydash_number != w {
                    if !node_pool.has_some(|e| *e == ydash) {
                        work_list.append(ydash);
                        node_pool.append(ydash);
                    }
                }
            }
        });
    }

    fn set_loop_attributes(
        &mut self,
        w: usize,
        node_pool: &Vector<usize>,
        simple_loop: &Rc<SimpleLoop>,
    ) {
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
        self.nodes[w].simple_loop = Some(simple_loop.clone());

        let nodes = &mut self.nodes;
        let header = &mut self.header;
        node_pool.for_each(|iter| {
            let node = &mut nodes[*iter];
            // Add nodes to loop descriptor.
            header[node.dfs_number] = w;
            node.union(w);

            // Nested loops are not added, but linked together.
            match &node.simple_loop {
                Some(inner) => SimpleLoop::set_parent(inner, simple_loop),
                None => simple_loop.add_node(node.bb.clone().expect("a block")),
            }
        });
    }

    fn step_d(&mut self, w: usize, node_pool: &mut Vector<usize>) {
        let preds = self.back_preds.at(w).expect("a list").clone();
        preds.borrow().for_each(|v| {
            if *v != w {
                node_pool.append(find_set(&mut self.nodes, *v));
            } else {
                self.types[w] = BasicBlockClass::BbSelf;
            }
        });
    }
}
