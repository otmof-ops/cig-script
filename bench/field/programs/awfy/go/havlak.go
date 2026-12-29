// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: Apache-2.0 AND MIT
//
// Havlak, from Are We Fast Yet, in Go.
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

//go:build !only || only_havlak

package main

import (
	"fmt"
	"math"
)

// Havlak finds the loops of a control-flow graph by Havlak's algorithm.
type Havlak struct{}

func (h *Havlak) innerBenchmarkLoop(innerIterations int) bool {
	return h.verify(newLoopTesterApp().main(innerIterations, 50, 10 /* was 100 */, 10, 5), innerIterations)
}

func (h *Havlak) verify(r []int, innerIterations int) bool {
	if innerIterations == 15000 {
		return r[0] == 46602 && r[1] == 5213
	}
	if innerIterations == 1500 {
		return r[0] == 6102 && r[1] == 5213
	}
	if innerIterations == 150 {
		return r[0] == 2052 && r[1] == 5213
	}
	if innerIterations == 15 {
		return r[0] == 1647 && r[1] == 5213
	}
	if innerIterations == 1 {
		return r[0] == 1605 && r[1] == 5213
	}

	fmt.Printf("No verification result for %d found\n", innerIterations)
	fmt.Printf("Result is: %d, %d\n", r[0], r[1])
	return false
}

func (h *Havlak) benchmark() any {
	panic("Should never be reached")
}

func (h *Havlak) verifyResult(_ any) bool {
	panic("Should never be reached")
}

// BasicBlock is a node of the control-flow graph.
type BasicBlock struct {
	inEdges  *Vector[*BasicBlock]
	outEdges *Vector[*BasicBlock]
	name     int
}

func newBasicBlock(name int) *BasicBlock {
	return &BasicBlock{
		name:     name,
		inEdges:  newVectorSized[*BasicBlock](2),
		outEdges: newVectorSized[*BasicBlock](2),
	}
}

func (b *BasicBlock) getNumPred() int {
	return b.inEdges.size()
}

func (b *BasicBlock) addOutEdge(to *BasicBlock) {
	b.outEdges.append(to)
}

func (b *BasicBlock) addInEdge(from *BasicBlock) {
	b.inEdges.append(from)
}

func (b *BasicBlock) customHash() int {
	return b.name
}

// BasicBlockEdge is an edge of the control-flow graph.
type BasicBlockEdge struct {
	from *BasicBlock
	to   *BasicBlock
}

func newBasicBlockEdge(cfg *ControlFlowGraph, fromName int, toName int) *BasicBlockEdge {
	e := &BasicBlockEdge{}
	e.from = cfg.createNode(fromName)
	e.to = cfg.createNode(toName)

	e.from.addOutEdge(e.to)
	e.to.addInEdge(e.from)

	cfg.addEdge(e)
	return e
}

// ControlFlowGraph holds the blocks and the edges.
type ControlFlowGraph struct {
	basicBlockMap *Vector[*BasicBlock]
	startNode     *BasicBlock
	edgeList      *Vector[*BasicBlockEdge]
}

func newControlFlowGraph() *ControlFlowGraph {
	return &ControlFlowGraph{
		startNode:     nil,
		basicBlockMap: newVector[*BasicBlock](),
		edgeList:      newVector[*BasicBlockEdge](),
	}
}

func (c *ControlFlowGraph) createNode(name int) *BasicBlock {
	var node *BasicBlock
	if c.basicBlockMap.at(name) != nil {
		node = c.basicBlockMap.at(name)
	} else {
		node = newBasicBlock(name)
		c.basicBlockMap.atPut(name, node)
	}

	if c.getNumNodes() == 1 {
		c.startNode = node
	}
	return node
}

func (c *ControlFlowGraph) addEdge(edge *BasicBlockEdge) {
	c.edgeList.append(edge)
}

func (c *ControlFlowGraph) getNumNodes() int {
	return c.basicBlockMap.size()
}

func (c *ControlFlowGraph) getStartBasicBlock() *BasicBlock {
	return c.startNode
}

func (c *ControlFlowGraph) getBasicBlocks() *Vector[*BasicBlock] {
	return c.basicBlockMap
}

// SimpleLoop is one loop that was found, with the loops inside it.
type SimpleLoop struct {
	basicBlocks  *IdentitySet[*BasicBlock]
	children     *IdentitySet[*SimpleLoop]
	parent       *SimpleLoop
	header       *BasicBlock
	isReducible  bool
	isRoot       bool
	nestingLevel int
	counter      int
	depthLevel   int
}

func newSimpleLoop(bb *BasicBlock, isReducible bool) *SimpleLoop {
	l := &SimpleLoop{
		isReducible:  isReducible,
		parent:       nil,
		isRoot:       false,
		nestingLevel: 0,
		depthLevel:   0,
		basicBlocks:  newIdentitySet[*BasicBlock](),
		children:     newIdentitySet[*SimpleLoop](),
	}

	if bb != nil {
		l.basicBlocks.add(bb)
	}

	l.header = bb
	return l
}

func (l *SimpleLoop) addNode(bb *BasicBlock) {
	l.basicBlocks.add(bb)
}

func (l *SimpleLoop) addChildLoop(loop *SimpleLoop) {
	l.children.add(loop)
}

func (l *SimpleLoop) setParent(parent *SimpleLoop) {
	l.parent = parent
	l.parent.addChildLoop(l)
}

func (l *SimpleLoop) setIsRoot() {
	l.isRoot = true
}

func (l *SimpleLoop) setNestingLevel(level int) {
	l.nestingLevel = level
	if level == 0 {
		l.setIsRoot()
	}
}

// LoopStructureGraph holds every loop that was found.
type LoopStructureGraph struct {
	root        *SimpleLoop
	loops       *Vector[*SimpleLoop]
	loopCounter int
}

func newLoopStructureGraph() *LoopStructureGraph {
	g := &LoopStructureGraph{
		loopCounter: 0,
		loops:       newVector[*SimpleLoop](),
		root:        newSimpleLoop(nil, true),
	}
	g.root.setNestingLevel(0)
	g.root.counter = g.loopCounter
	g.loopCounter++
	g.loops.append(g.root)
	return g
}

func (g *LoopStructureGraph) createNewLoop(bb *BasicBlock, isReducible bool) *SimpleLoop {
	loop := newSimpleLoop(bb, isReducible)
	loop.counter = g.loopCounter
	g.loopCounter++
	g.loops.append(loop)
	return loop
}

func (g *LoopStructureGraph) calculateNestingLevel() {
	// link up all 1st level loops to artificial root node.
	g.loops.forEach(func(liter *SimpleLoop) {
		if !liter.isRoot {
			if liter.parent == nil {
				liter.setParent(g.root)
			}
		}
	})

	// recursively traverse the tree and assign levels.
	g.calculateNestingLevelRec(g.root, 0)
}

func (g *LoopStructureGraph) calculateNestingLevelRec(loop *SimpleLoop, depth int) {
	loop.depthLevel = depth
	loop.children.forEach(func(liter *SimpleLoop) {
		g.calculateNestingLevelRec(liter, depth+1)

		loop.setNestingLevel(max(loop.nestingLevel, 1+liter.nestingLevel))
	})
}

func (g *LoopStructureGraph) getNumLoops() int {
	return g.loops.size()
}

// UnionFindNode is a node of the union-find tree the algorithm keeps over the blocks.
type UnionFindNode struct {
	parent    *UnionFindNode
	bb        *BasicBlock
	loop      *SimpleLoop
	dfsNumber int
}

// Initialize this node.
func (n *UnionFindNode) initNode(bb *BasicBlock, dfsNumber int) {
	n.parent = n
	n.bb = bb
	n.dfsNumber = dfsNumber
	n.loop = nil
}

// Union/Find Algorithm - The find routine.
//
// Implemented with Path Compression (inner loops are only
// visited and collapsed once, however, deep nests would still
// result in significant traversals).
func (n *UnionFindNode) findSet() *UnionFindNode {
	nodeList := newVector[*UnionFindNode]()

	node := n
	for node != node.parent {
		if node.parent != node.parent.parent {
			nodeList.append(node)
		}
		node = node.parent
	}

	// Path Compression, all nodes' parents point to the 1st level parent.
	nodeList.forEach(func(iter *UnionFindNode) { iter.union(n.parent) })
	return node
}

// Union/Find Algorithm - The union routine.
//
// Trivial. Assigning parent pointer is enough,
// we rely on path compression.
func (n *UnionFindNode) union(basicBlock *UnionFindNode) {
	n.parent = basicBlock
}

// LoopTesterApp builds the graph the suite tests with and runs the finder on it.
type LoopTesterApp struct {
	cfg *ControlFlowGraph
	lsg *LoopStructureGraph
}

func newLoopTesterApp() *LoopTesterApp {
	a := &LoopTesterApp{
		cfg: newControlFlowGraph(),
		lsg: newLoopStructureGraph(),
	}
	a.cfg.createNode(0)
	return a
}

// Create 4 basic blocks, corresponding to and if/then/else clause
// with a CFG that looks like a diamond
func (a *LoopTesterApp) buildDiamond(start int) int {
	bb0 := start
	newBasicBlockEdge(a.cfg, bb0, bb0+1)
	newBasicBlockEdge(a.cfg, bb0, bb0+2)
	newBasicBlockEdge(a.cfg, bb0+1, bb0+3)
	newBasicBlockEdge(a.cfg, bb0+2, bb0+3)

	return bb0 + 3
}

// Connect two existing nodes
func (a *LoopTesterApp) buildConnect(start int, end int) {
	newBasicBlockEdge(a.cfg, start, end)
}

// Form a straight connected sequence of n basic blocks
func (a *LoopTesterApp) buildStraight(start int, n int) int {
	for i := 0; i < n; i++ {
		a.buildConnect(start+i, start+i+1)
	}
	return start + n
}

// Construct a simple loop with two diamonds in it
func (a *LoopTesterApp) buildBaseLoop(from int) int {
	header := a.buildStraight(from, 1)
	diamond1 := a.buildDiamond(header)
	d11 := a.buildStraight(diamond1, 1)
	diamond2 := a.buildDiamond(d11)
	footer := a.buildStraight(diamond2, 1)
	a.buildConnect(diamond2, d11)
	a.buildConnect(diamond1, header)

	a.buildConnect(footer, from)
	footer = a.buildStraight(footer, 1)
	return footer
}

func (a *LoopTesterApp) main(
	numDummyLoops int,
	findLoopIterations int,
	parLoops int,
	pparLoops int,
	ppparLoops int,
) []int {
	a.constructSimpleCFG()
	a.addDummyLoops(numDummyLoops)
	a.constructCFG(parLoops, pparLoops, ppparLoops)

	// Performing Loop Recognition, 1 Iteration, then findLoopIteration
	a.findLoops(a.lsg)
	for i := 0; i < findLoopIterations; i++ {
		a.findLoops(newLoopStructureGraph())
	}

	a.lsg.calculateNestingLevel()
	return []int{a.lsg.getNumLoops(), a.cfg.getNumNodes()}
}

func (a *LoopTesterApp) constructCFG(parLoops int, pparLoops int, ppparLoops int) {
	n := 2

	for parlooptrees := 0; parlooptrees < parLoops; parlooptrees++ {
		a.cfg.createNode(n + 1)
		a.buildConnect(2, n+1)
		n++

		for i := 0; i < pparLoops; i++ {
			top := n
			n = a.buildStraight(n, 1)
			for j := 0; j < ppparLoops; j++ {
				n = a.buildBaseLoop(n)
			}
			bottom := a.buildStraight(n, 1)
			a.buildConnect(n, top)
			n = bottom
		}
		a.buildConnect(n, 1)
	}
}

func (a *LoopTesterApp) addDummyLoops(numDummyLoops int) {
	for dummyloop := 0; dummyloop < numDummyLoops; dummyloop++ {
		a.findLoops(a.lsg)
	}
}

func (a *LoopTesterApp) findLoops(loopStructure *LoopStructureGraph) {
	finder := newHavlakLoopFinder(a.cfg, loopStructure)
	finder.findLoops()
}

func (a *LoopTesterApp) constructSimpleCFG() {
	a.cfg.createNode(0)
	a.buildBaseLoop(0)
	a.cfg.createNode(1)
	newBasicBlockEdge(a.cfg, 0, 2)
}

// BasicBlockClass is what the finder has learned of a block.
type BasicBlockClass int

const (
	bbTop         BasicBlockClass = iota // uninitialized
	bbNonHeader                          // a regular BB
	bbReducible                          // reducible loop
	bbSelf                               // single BB loop
	bbIrreducible                        // irreducible loop
	bbDead                               // a dead BB
	bbLast                               // Sentinel
)

const (
	// Marker for uninitialized nodes.
	unvisited = math.MaxInt32

	// Safeguard against pathological algorithm behavior.
	maxNonBackPreds = 32 * 1024
)

// HavlakLoopFinder is the algorithm.
type HavlakLoopFinder struct {
	cfg *ControlFlowGraph   // Control Flow Graph
	lsg *LoopStructureGraph // Loop Structure Graph

	nonBackPreds *Vector[*Set[int]]
	backPreds    *Vector[*Vector[int]]
	number       *IdentityDictionary[*BasicBlock, int]
	maxSize      int
	header       []int
	types        []BasicBlockClass
	last         []int
	nodes        []*UnionFindNode
}

func newHavlakLoopFinder(cfg *ControlFlowGraph, lsg *LoopStructureGraph) *HavlakLoopFinder {
	return &HavlakLoopFinder{
		cfg:          cfg,
		lsg:          lsg,
		nonBackPreds: newVector[*Set[int]](),
		backPreds:    newVector[*Vector[int]](),
		number:       newIdentityDictionary[*BasicBlock, int](),
		maxSize:      0,
	}
}

// As described in the paper, determine whether a node 'w' is a
// "true" ancestor for node 'v'.
//
// Dominance can be tested quickly using a pre-order trick
// for depth-first spanning trees. This is why DFS is the first
// thing to run below.
func (f *HavlakLoopFinder) isAncestor(w int, v int) bool {
	return w <= v && v <= f.last[w]
}

// DFS - Depth-First-Search
//
// DESCRIPTION:
// Simple depth first traversal along out edges with node numbering.
func (f *HavlakLoopFinder) doDFS(currentNode *BasicBlock, current int) int {
	f.nodes[current].initNode(currentNode, current)
	f.number.atPut(currentNode, current)

	lastID := current
	outerBlocks := currentNode.outEdges

	for i := 0; i < outerBlocks.size(); i++ {
		target := outerBlocks.at(i)
		if f.number.at(target) == unvisited {
			lastID = f.doDFS(target, lastID+1)
		}
	}

	f.last[current] = lastID
	return lastID
}

func (f *HavlakLoopFinder) initAllNodes() {
	// Step a:
	//   - initialize all nodes as unvisited.
	//   - depth-first traversal and numbering.
	//   - unreached BB's are marked as dead.
	f.cfg.getBasicBlocks().forEach(func(bb *BasicBlock) { f.number.atPut(bb, unvisited) })

	f.doDFS(f.cfg.getStartBasicBlock(), 0)
}

func (f *HavlakLoopFinder) identifyEdges(size int) {
	// Step b:
	//   - iterate over all nodes.
	//
	//   A backedge comes from a descendant in the DFS tree, and non-backedges
	//   from non-descendants (following Tarjan).
	//
	//   - check incoming edges 'v' and add them to either
	//     - the list of backedges (backPreds) or
	//     - the list of non-backedges (nonBackPreds)
	for w := 0; w < size; w++ {
		f.header[w] = 0
		f.types[w] = bbNonHeader

		nodeW := f.nodes[w].bb
		if nodeW == nil {
			f.types[w] = bbDead
		} else {
			f.processEdges(nodeW, w)
		}
	}
}

func (f *HavlakLoopFinder) processEdges(nodeW *BasicBlock, w int) {
	if nodeW.getNumPred() > 0 {
		nodeW.inEdges.forEach(func(nodeV *BasicBlock) {
			v := f.number.at(nodeV)
			if v != unvisited {
				if f.isAncestor(w, v) {
					f.backPreds.at(w).append(v)
				} else {
					f.nonBackPreds.at(w).add(v)
				}
			}
		})
	}
}

// Find loops and build loop forest using Havlak's algorithm, which
// is derived from Tarjan. Variable names and step numbering has
// been chosen to be identical to the nomenclature in Havlak's
// paper (which, in turn, is similar to the one used by Tarjan).
func (f *HavlakLoopFinder) findLoops() {
	if f.cfg.getStartBasicBlock() == nil {
		return
	}

	size := f.cfg.getNumNodes()

	f.nonBackPreds.removeAll()
	f.backPreds.removeAll()
	f.number.removeAll()
	if size > f.maxSize {
		f.header = make([]int, size)
		f.types = make([]BasicBlockClass, size)
		f.last = make([]int, size)
		f.nodes = make([]*UnionFindNode, size)
		f.maxSize = size
	}

	for i := 0; i < size; i++ {
		f.nonBackPreds.append(newSet[int]())
		f.backPreds.append(newVector[int]())
		f.nodes[i] = &UnionFindNode{}
	}

	f.initAllNodes()
	f.identifyEdges(size)

	// Start node is root of all other loops.
	f.header[0] = 0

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
	for w := size - 1; w >= 0; w-- {
		// this is 'P' in Havlak's paper
		nodePool := newVector[*UnionFindNode]()

		nodeW := f.nodes[w].bb
		if nodeW != nil {
			f.stepD(w, nodePool)

			// Copy nodePool to workList.
			workList := newVector[*UnionFindNode]()
			nodePool.forEach(func(niter *UnionFindNode) { workList.append(niter) })

			if nodePool.size() != 0 {
				f.types[w] = bbReducible
			}

			// work the list...
			for !workList.isEmpty() {
				x := workList.removeFirst()

				// Step e:
				//
				// Step e represents the main difference from Tarjan's method.
				// Chasing upwards from the sources of a node w's backedges. If
				// there is a node y' that is not a descendant of w, w is marked
				// the header of an irreducible loop, there is another entry
				// into this loop that avoids w.

				// The algorithm has degenerated. Break and
				// return in this case.
				nonBackSize := f.nonBackPreds.at(x.dfsNumber).size()
				if nonBackSize > maxNonBackPreds {
					return
				}
				f.stepEProcessNonBackPreds(w, nodePool, workList, x)
			}

			// Collapse/Unionize nodes in a SCC to a single node
			// For every SCC found, create a loop descriptor and link it in.
			if (nodePool.size() > 0) || (f.types[w] == bbSelf) {
				loop := f.lsg.createNewLoop(nodeW, f.types[w] != bbIrreducible)
				f.setLoopAttributes(w, nodePool, loop)
			}
		}
	} // Step c
} // findLoops

func (f *HavlakLoopFinder) stepEProcessNonBackPreds(
	w int,
	nodePool *Vector[*UnionFindNode],
	workList *Vector[*UnionFindNode],
	x *UnionFindNode,
) {
	f.nonBackPreds.at(x.dfsNumber).forEach(func(iter int) {
		y := f.nodes[iter]
		ydash := y.findSet()

		if !f.isAncestor(w, ydash.dfsNumber) {
			f.types[w] = bbIrreducible
			f.nonBackPreds.at(w).add(ydash.dfsNumber)
		} else {
			if ydash.dfsNumber != w {
				if !nodePool.hasSome(func(e *UnionFindNode) bool { return e == ydash }) {
					workList.append(ydash)
					nodePool.append(ydash)
				}
			}
		}
	})
}

func (f *HavlakLoopFinder) setLoopAttributes(w int, nodePool *Vector[*UnionFindNode], loop *SimpleLoop) {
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
	f.nodes[w].loop = loop

	nodePool.forEach(func(node *UnionFindNode) {
		// Add nodes to loop descriptor.
		f.header[node.dfsNumber] = w
		node.union(f.nodes[w])

		// Nested loops are not added, but linked together.
		if node.loop != nil {
			node.loop.setParent(loop)
		} else {
			loop.addNode(node.bb)
		}
	})
}

func (f *HavlakLoopFinder) stepD(w int, nodePool *Vector[*UnionFindNode]) {
	f.backPreds.at(w).forEach(func(v int) {
		if v != w {
			nodePool.append(f.nodes[v].findSet())
		} else {
			f.types[w] = bbSelf
		}
	})
}

func init() {
	programs["Havlak"] = func() Benchmark { return &Havlak{} }
}
