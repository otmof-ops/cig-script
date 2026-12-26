<?php

// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: Apache-2.0 AND MIT
//
// Havlak, from Are We Fast Yet, in PHP.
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

declare(strict_types=1);

require_once __DIR__ . '/benchmark.php';
require_once __DIR__ . '/som.php';

final class Havlak extends Benchmark
{
    public function innerBenchmarkLoop(int $innerIterations): bool
    {
        return $this->verify(
            (new LoopTesterApp())->main($innerIterations, 50, 10 /* was 100 */, 10, 5),
            $innerIterations
        );
    }

    private function verify(array $r, int $innerIterations): bool
    {
        if ($innerIterations === 15000) {
            return $r[0] === 46602 && $r[1] === 5213;
        }
        if ($innerIterations === 1500) {
            return $r[0] === 6102 && $r[1] === 5213;
        }
        if ($innerIterations === 150) {
            return $r[0] === 2052 && $r[1] === 5213;
        }
        if ($innerIterations === 15) {
            return $r[0] === 1647 && $r[1] === 5213;
        }
        if ($innerIterations === 1) {
            return $r[0] === 1605 && $r[1] === 5213;
        }

        echo 'No verification result for ' . $innerIterations . " found\n";
        echo 'Result is: ' . $r[0] . ', ' . $r[1] . "\n";
        return false;
    }

    public function benchmark(): mixed
    {
        throw new RuntimeException('Should never be reached');
    }

    public function verifyResult(mixed $result): bool
    {
        throw new RuntimeException('Should never be reached');
    }
}

final class BasicBlock implements CustomHash
{
    private readonly Vector $inEdges;
    private readonly Vector $outEdges;

    public function __construct(private readonly int $name)
    {
        $this->inEdges = new Vector(2);
        $this->outEdges = new Vector(2);
    }

    public function getInEdges(): Vector
    {
        return $this->inEdges;
    }

    public function getOutEdges(): Vector
    {
        return $this->outEdges;
    }

    public function getNumPred(): int
    {
        return $this->inEdges->size();
    }

    public function addOutEdge(BasicBlock $to): void
    {
        $this->outEdges->append($to);
    }

    public function addInEdge(BasicBlock $from): void
    {
        $this->inEdges->append($from);
    }

    public function customHash(): int
    {
        return $this->name;
    }
}

final class BasicBlockEdge
{
    private readonly BasicBlock $from;
    private readonly BasicBlock $to;

    public function __construct(ControlFlowGraph $cfg, int $fromName, int $toName)
    {
        $this->from = $cfg->createNode($fromName);
        $this->to = $cfg->createNode($toName);

        $this->from->addOutEdge($this->to);
        $this->to->addInEdge($this->from);

        $cfg->addEdge($this);
    }
}

final class ControlFlowGraph
{
    private readonly Vector $basicBlockMap;
    private ?BasicBlock $startNode = null;
    private readonly Vector $edgeList;

    public function __construct()
    {
        $this->basicBlockMap = new Vector();
        $this->edgeList = new Vector();
    }

    public function createNode(int $name): BasicBlock
    {
        if ($this->basicBlockMap->at($name) !== null) {
            $node = $this->basicBlockMap->at($name);
        } else {
            $node = new BasicBlock($name);
            $this->basicBlockMap->atPut($name, $node);
        }

        if ($this->getNumNodes() === 1) {
            $this->startNode = $node;
        }
        return $node;
    }

    public function addEdge(BasicBlockEdge $edge): void
    {
        $this->edgeList->append($edge);
    }

    public function getNumNodes(): int
    {
        return $this->basicBlockMap->size();
    }

    public function getStartBasicBlock(): ?BasicBlock
    {
        return $this->startNode;
    }

    public function getBasicBlocks(): Vector
    {
        return $this->basicBlockMap;
    }
}

final class SimpleLoop
{
    private readonly IdentitySet $basicBlocks;
    private readonly IdentitySet $children;
    private ?SimpleLoop $parent = null;
    private readonly ?BasicBlock $header;

    private bool $isRoot = false;
    private int $nestingLevel = 0;
    private int $counter = 0;
    private int $depthLevel = 0;

    public function __construct(?BasicBlock $bb, private readonly bool $isReducible)
    {
        $this->basicBlocks = new IdentitySet();
        $this->children = new IdentitySet();

        if ($bb !== null) {
            $this->basicBlocks->add($bb);
        }

        $this->header = $bb;
    }

    public function addNode(BasicBlock $bb): void
    {
        $this->basicBlocks->add($bb);
    }

    private function addChildLoop(SimpleLoop $loop): void
    {
        $this->children->add($loop);
    }

    // Getters/Setters
    public function getChildren(): IdentitySet
    {
        return $this->children;
    }

    public function getParent(): ?SimpleLoop
    {
        return $this->parent;
    }

    public function getNestingLevel(): int
    {
        return $this->nestingLevel;
    }

    public function isRoot(): bool
    {
        return $this->isRoot;
    }

    public function setParent(SimpleLoop $parent): void
    {
        $this->parent = $parent;
        $this->parent->addChildLoop($this);
    }

    public function setIsRoot(): void
    {
        $this->isRoot = true;
    }

    public function setCounter(int $value): void
    {
        $this->counter = $value;
    }

    public function setNestingLevel(int $level): void
    {
        $this->nestingLevel = $level;
        if ($level === 0) {
            $this->setIsRoot();
        }
    }

    public function setDepthLevel(int $level): void
    {
        $this->depthLevel = $level;
    }
}

final class LoopStructureGraph
{
    private readonly SimpleLoop $root;
    private readonly Vector $loops;
    private int $loopCounter = 0;

    public function __construct()
    {
        $this->loops = new Vector();
        $this->root = new SimpleLoop(null, true);
        $this->root->setNestingLevel(0);
        $this->root->setCounter($this->loopCounter);
        $this->loopCounter += 1;
        $this->loops->append($this->root);
    }

    public function createNewLoop(?BasicBlock $bb, bool $isReducible): SimpleLoop
    {
        $loop = new SimpleLoop($bb, $isReducible);
        $loop->setCounter($this->loopCounter);
        $this->loopCounter += 1;
        $this->loops->append($loop);
        return $loop;
    }

    public function calculateNestingLevel(): void
    {
        // link up all 1st level loops to artificial root node.
        $this->loops->forEach(function (SimpleLoop $liter): void {
            if (!$liter->isRoot()) {
                if ($liter->getParent() === null) {
                    $liter->setParent($this->root);
                }
            }
        });

        // recursively traverse the tree and assign levels.
        $this->calculateNestingLevelRec($this->root, 0);
    }

    private function calculateNestingLevelRec(SimpleLoop $loop, int $depth): void
    {
        $loop->setDepthLevel($depth);
        $loop->getChildren()->forEach(function (SimpleLoop $liter) use ($loop, $depth): void {
            $this->calculateNestingLevelRec($liter, $depth + 1);

            $loop->setNestingLevel(max($loop->getNestingLevel(), 1 + $liter->getNestingLevel()));
        });
    }

    public function getNumLoops(): int
    {
        return $this->loops->size();
    }
}

final class UnionFindNode
{
    private ?UnionFindNode $parent = null;
    private ?BasicBlock $bb = null;
    private ?SimpleLoop $loop = null;
    private int $dfsNumber = 0;

    // Initialize this node.
    public function initNode(BasicBlock $bb, int $dfsNumber): void
    {
        $this->parent = $this;
        $this->bb = $bb;
        $this->dfsNumber = $dfsNumber;
        $this->loop = null;
    }

    // Union/Find Algorithm - The find routine.
    //
    // Implemented with Path Compression (inner loops are only
    // visited and collapsed once, however, deep nests would still
    // result in significant traversals).
    public function findSet(): UnionFindNode
    {
        $nodeList = new Vector();

        $node = $this;
        while ($node !== $node->parent) {
            if ($node->parent !== $node->parent->parent) {
                $nodeList->append($node);
            }
            $node = $node->parent;
        }

        // Path Compression, all nodes' parents point to the 1st level parent.
        $nodeList->forEach(fn (UnionFindNode $iter) => $iter->union($this->parent));
        return $node;
    }

    // Union/Find Algorithm - The union routine.
    //
    // Trivial. Assigning parent pointer is enough,
    // we rely on path compression.
    public function union(UnionFindNode $basicBlock): void
    {
        $this->parent = $basicBlock;
    }

    // Getters/Setters
    public function getBb(): ?BasicBlock
    {
        return $this->bb;
    }

    public function getLoop(): ?SimpleLoop
    {
        return $this->loop;
    }

    public function getDfsNumber(): int
    {
        return $this->dfsNumber;
    }

    public function setLoop(?SimpleLoop $loop): void
    {
        $this->loop = $loop;
    }
}

final class LoopTesterApp
{
    private readonly ControlFlowGraph $cfg;
    private readonly LoopStructureGraph $lsg;

    public function __construct()
    {
        $this->cfg = new ControlFlowGraph();
        $this->lsg = new LoopStructureGraph();
        $this->cfg->createNode(0);
    }

    // Create 4 basic blocks, corresponding to and if/then/else clause
    // with a CFG that looks like a diamond
    private function buildDiamond(int $start): int
    {
        $bb0 = $start;
        new BasicBlockEdge($this->cfg, $bb0, $bb0 + 1);
        new BasicBlockEdge($this->cfg, $bb0, $bb0 + 2);
        new BasicBlockEdge($this->cfg, $bb0 + 1, $bb0 + 3);
        new BasicBlockEdge($this->cfg, $bb0 + 2, $bb0 + 3);

        return $bb0 + 3;
    }

    // Connect two existing nodes
    private function buildConnect(int $start, int $end): void
    {
        new BasicBlockEdge($this->cfg, $start, $end);
    }

    // Form a straight connected sequence of n basic blocks
    private function buildStraight(int $start, int $n): int
    {
        for ($i = 0; $i < $n; $i++) {
            $this->buildConnect($start + $i, $start + $i + 1);
        }
        return $start + $n;
    }

    // Construct a simple loop with two diamonds in it
    private function buildBaseLoop(int $from): int
    {
        $header = $this->buildStraight($from, 1);
        $diamond1 = $this->buildDiamond($header);
        $d11 = $this->buildStraight($diamond1, 1);
        $diamond2 = $this->buildDiamond($d11);
        $footer = $this->buildStraight($diamond2, 1);
        $this->buildConnect($diamond2, $d11);
        $this->buildConnect($diamond1, $header);

        $this->buildConnect($footer, $from);
        $footer = $this->buildStraight($footer, 1);
        return $footer;
    }

    public function main(
        int $numDummyLoops,
        int $findLoopIterations,
        int $parLoops,
        int $pparLoops,
        int $ppparLoops,
    ): array {
        $this->constructSimpleCFG();
        $this->addDummyLoops($numDummyLoops);
        $this->constructCFG($parLoops, $pparLoops, $ppparLoops);

        // Performing Loop Recognition, 1 Iteration, then findLoopIteration
        $this->findLoops($this->lsg);
        for ($i = 0; $i < $findLoopIterations; $i++) {
            $this->findLoops(new LoopStructureGraph());
        }

        $this->lsg->calculateNestingLevel();
        return [$this->lsg->getNumLoops(), $this->cfg->getNumNodes()];
    }

    private function constructCFG(int $parLoops, int $pparLoops, int $ppparLoops): void
    {
        $n = 2;

        for ($parlooptrees = 0; $parlooptrees < $parLoops; $parlooptrees++) {
            $this->cfg->createNode($n + 1);
            $this->buildConnect(2, $n + 1);
            $n += 1;

            for ($i = 0; $i < $pparLoops; $i++) {
                $top = $n;
                $n = $this->buildStraight($n, 1);
                for ($j = 0; $j < $ppparLoops; $j++) {
                    $n = $this->buildBaseLoop($n);
                }
                $bottom = $this->buildStraight($n, 1);
                $this->buildConnect($n, $top);
                $n = $bottom;
            }
            $this->buildConnect($n, 1);
        }
    }

    private function addDummyLoops(int $numDummyLoops): void
    {
        for ($dummyloop = 0; $dummyloop < $numDummyLoops; $dummyloop++) {
            $this->findLoops($this->lsg);
        }
    }

    private function findLoops(LoopStructureGraph $loopStructure): void
    {
        $finder = new HavlakLoopFinder($this->cfg, $loopStructure);
        $finder->findLoops();
    }

    private function constructSimpleCFG(): void
    {
        $this->cfg->createNode(0);
        $this->buildBaseLoop(0);
        $this->cfg->createNode(1);
        new BasicBlockEdge($this->cfg, 0, 2);
    }
}

enum BasicBlockClass
{
    case BB_TOP;          // uninitialized
    case BB_NONHEADER;    // a regular BB
    case BB_REDUCIBLE;    // reducible loop
    case BB_SELF;         // single BB loop
    case BB_IRREDUCIBLE;  // irreducible loop
    case BB_DEAD;         // a dead BB
    case BB_LAST;         // Sentinel
}

final class HavlakLoopFinder
{
    // Marker for uninitialized nodes.
    private const UNVISITED = 2147483647;

    // Safeguard against pathological algorithm behavior.
    private const MAXNONBACKPREDS = (32 * 1024);

    private readonly Vector $nonBackPreds;
    private readonly Vector $backPreds;
    private readonly IdentityDictionary $number;
    private int $maxSize = 0;
    private array $header = [];
    private array $type = [];
    private array $last = [];
    private array $nodes = [];

    public function __construct(
        private readonly ControlFlowGraph $cfg,   // Control Flow Graph
        private readonly LoopStructureGraph $lsg, // Loop Structure Graph
    ) {
        $this->nonBackPreds = new Vector();
        $this->backPreds = new Vector();
        $this->number = new IdentityDictionary();
    }

    // As described in the paper, determine whether a node 'w' is a
    // "true" ancestor for node 'v'.
    //
    // Dominance can be tested quickly using a pre-order trick
    // for depth-first spanning trees. This is why DFS is the first
    // thing to run below.
    private function isAncestor(int $w, int $v): bool
    {
        return $w <= $v && $v <= $this->last[$w];
    }

    // DFS - Depth-First-Search
    //
    // DESCRIPTION:
    // Simple depth first traversal along out edges with node numbering.
    private function doDFS(BasicBlock $currentNode, int $current): int
    {
        $this->nodes[$current]->initNode($currentNode, $current);
        $this->number->atPut($currentNode, $current);

        $lastId = $current;
        $outerBlocks = $currentNode->getOutEdges();

        for ($i = 0; $i < $outerBlocks->size(); $i++) {
            $target = $outerBlocks->at($i);
            if ($this->number->at($target) === self::UNVISITED) {
                $lastId = $this->doDFS($target, $lastId + 1);
            }
        }

        $this->last[$current] = $lastId;
        return $lastId;
    }

    private function initAllNodes(): void
    {
        // Step a:
        //   - initialize all nodes as unvisited.
        //   - depth-first traversal and numbering.
        //   - unreached BB's are marked as dead.
        $this->cfg->getBasicBlocks()->forEach(fn (BasicBlock $bb) => $this->number->atPut($bb, self::UNVISITED));

        $this->doDFS($this->cfg->getStartBasicBlock(), 0);
    }

    private function identifyEdges(int $size): void
    {
        // Step b:
        //   - iterate over all nodes.
        //
        //   A backedge comes from a descendant in the DFS tree, and non-backedges
        //   from non-descendants (following Tarjan).
        //
        //   - check incoming edges 'v' and add them to either
        //     - the list of backedges (backPreds) or
        //     - the list of non-backedges (nonBackPreds)
        for ($w = 0; $w < $size; $w++) {
            $this->header[$w] = 0;
            $this->type[$w] = BasicBlockClass::BB_NONHEADER;

            $nodeW = $this->nodes[$w]->getBb();
            if ($nodeW === null) {
                $this->type[$w] = BasicBlockClass::BB_DEAD;
            } else {
                $this->processEdges($nodeW, $w);
            }
        }
    }

    private function processEdges(BasicBlock $nodeW, int $w): void
    {
        if ($nodeW->getNumPred() > 0) {
            $nodeW->getInEdges()->forEach(function (BasicBlock $nodeV) use ($w): void {
                $v = $this->number->at($nodeV);
                if ($v !== self::UNVISITED) {
                    if ($this->isAncestor($w, $v)) {
                        $this->backPreds->at($w)->append($v);
                    } else {
                        $this->nonBackPreds->at($w)->add($v);
                    }
                }
            });
        }
    }

    // Find loops and build loop forest using Havlak's algorithm, which
    // is derived from Tarjan. Variable names and step numbering has
    // been chosen to be identical to the nomenclature in Havlak's
    // paper (which, in turn, is similar to the one used by Tarjan).
    public function findLoops(): void
    {
        if ($this->cfg->getStartBasicBlock() === null) {
            return;
        }

        $size = $this->cfg->getNumNodes();

        $this->nonBackPreds->removeAll();
        $this->backPreds->removeAll();
        $this->number->removeAll();
        if ($size > $this->maxSize) {
            $this->header = array_fill(0, $size, 0);
            $this->type = array_fill(0, $size, null);
            $this->last = array_fill(0, $size, 0);
            $this->nodes = array_fill(0, $size, null);
            $this->maxSize = $size;
        }

        for ($i = 0; $i < $size; ++$i) {
            $this->nonBackPreds->append(new Set());
            $this->backPreds->append(new Vector());
            $this->nodes[$i] = new UnionFindNode();
        }

        $this->initAllNodes();
        $this->identifyEdges($size);

        // Start node is root of all other loops.
        $this->header[0] = 0;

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
        for ($w = $size - 1; $w >= 0; $w--) {
            // this is 'P' in Havlak's paper
            $nodePool = new Vector();

            $nodeW = $this->nodes[$w]->getBb();
            if ($nodeW !== null) {
                $this->stepD($w, $nodePool);

                // Copy nodePool to workList.
                $workList = new Vector();
                $nodePool->forEach(fn (UnionFindNode $niter) => $workList->append($niter));

                if ($nodePool->size() !== 0) {
                    $this->type[$w] = BasicBlockClass::BB_REDUCIBLE;
                }

                // work the list...
                while (!$workList->isEmpty()) {
                    $x = $workList->removeFirst();

                    // Step e:
                    //
                    // Step e represents the main difference from Tarjan's method.
                    // Chasing upwards from the sources of a node w's backedges. If
                    // there is a node y' that is not a descendant of w, w is marked
                    // the header of an irreducible loop, there is another entry
                    // into this loop that avoids w.

                    // The algorithm has degenerated. Break and
                    // return in this case.
                    $nonBackSize = $this->nonBackPreds->at($x->getDfsNumber())->size();
                    if ($nonBackSize > self::MAXNONBACKPREDS) {
                        return;
                    }
                    $this->stepEProcessNonBackPreds($w, $nodePool, $workList, $x);
                }

                // Collapse/Unionize nodes in a SCC to a single node
                // For every SCC found, create a loop descriptor and link it in.
                if (($nodePool->size() > 0) || ($this->type[$w] === BasicBlockClass::BB_SELF)) {
                    $loop = $this->lsg->createNewLoop($nodeW, $this->type[$w] !== BasicBlockClass::BB_IRREDUCIBLE);
                    $this->setLoopAttributes($w, $nodePool, $loop);
                }
            }
        } // Step c
    } // findLoops

    private function stepEProcessNonBackPreds(int $w, Vector $nodePool, Vector $workList, UnionFindNode $x): void
    {
        $this->nonBackPreds->at($x->getDfsNumber())->forEach(
            function (int $iter) use ($w, $nodePool, $workList): void {
                $y = $this->nodes[$iter];
                $ydash = $y->findSet();

                if (!$this->isAncestor($w, $ydash->getDfsNumber())) {
                    $this->type[$w] = BasicBlockClass::BB_IRREDUCIBLE;
                    $this->nonBackPreds->at($w)->add($ydash->getDfsNumber());
                } else {
                    if ($ydash->getDfsNumber() !== $w) {
                        if (!$nodePool->hasSome(fn (UnionFindNode $e): bool => $e === $ydash)) {
                            $workList->append($ydash);
                            $nodePool->append($ydash);
                        }
                    }
                }
            }
        );
    }

    private function setLoopAttributes(int $w, Vector $nodePool, SimpleLoop $loop): void
    {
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
        $this->nodes[$w]->setLoop($loop);

        $nodePool->forEach(function (UnionFindNode $node) use ($w, $loop): void {
            // Add nodes to loop descriptor.
            $this->header[$node->getDfsNumber()] = $w;
            $node->union($this->nodes[$w]);

            // Nested loops are not added, but linked together.
            if ($node->getLoop() !== null) {
                $node->getLoop()->setParent($loop);
            } else {
                $loop->addNode($node->getBb());
            }
        });
    }

    private function stepD(int $w, Vector $nodePool): void
    {
        $this->backPreds->at($w)->forEach(function (int $v) use ($w, $nodePool): void {
            if ($v !== $w) {
                $nodePool->append($this->nodes[$v]->findSet());
            } else {
                $this->type[$w] = BasicBlockClass::BB_SELF;
            }
        });
    }
}
