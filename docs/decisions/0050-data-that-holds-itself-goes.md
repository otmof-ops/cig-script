<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0050: Data that holds itself goes when nobody can ask for it

- Status: accepted
- Date: 2026-12-31
- Issue: otmof-ops/cig-script#408, for otmof-ops/cig-script#388 (peak memory, and long runs)
- Related: [`src/held/rings.rs`](../../src/held/rings.rs), which is nearly all of it; [0027](0027-a-function-kept-by-itself-goes-with-its-call.md), the same for functions; [0036](0036-a-list-and-a-map-are-one-block.md), where the bits lie

## Context

A tree whose nodes name their parent, a list that is walked both ways, a graph: in each of them somebody holds whoever holds it. cig frees a value when its last holder goes, and none of these ever loses that. 0027 finds what holds itself through a function and left the rest in memory until the run ended, because looking at every map that loses a holder would have been a price for every program.

What that came to, as peak memory after one, three and nine rounds of the same work: `havlak` of Are We Fast Yet 113, 279 and 771 MB, `cd` 51, 124 and 352. Two records that name each other, made a million times: 165 MB. A script that runs for days and keeps one tree with parents grows until it is stopped. Python, PHP, JavaScript, Lua and Ruby all let such data go.

## The decision

### 1. The store that closes a ring writes one of it down

**A ring of lists and maps has a link that was made last.** If the block it leads from had been made with that link in it, the link that leads to this block would be younger still. So the last one was made by a store into a list or a map that was there: a field, an item, a `push`. At that moment what was stored led to the receiver.

So a store of a list or a map asks whether what it stores leads to the receiver. If it does, one of the two goes on a list, once, and stays there until it goes: the ring goes through both. **So each ring has one on the list.** A store of anything else asks nothing, and neither does a holder that goes.

The question is answered right there, by walking what is stored: 24 values, in it and in one other list or map. Mostly it was made a moment before and lies in the cache. Three things end the walk sooner:

- **Whoever is on the list ends a way.** A ring that comes by there has one on the list. So a thousand rows that name the table they're in write nobody down, once the table is.
- **What's too large to be walked** may lead anywhere, and so one of the two is written down.
- **A function that captured something** may lead anywhere too, and tomorrow somewhere else. One that captured nothing leads nowhere. That's what a class mostly has in it, the map that all objects of a kind name.

**Objects of one shape mostly lead as far as each other.** So if one of them was too large, or led back to the receiver, the next seven of its shape are taken to be so as well, and aren't walked. The eighth is. Whoever is written down in vain that way is looked at later, and stays. In `json` of Are We Fast Yet that answers most of the questions that were left, which are all about objects with two or three lists in them.

**Which of the two goes on the list** makes no difference to the ring, and much to the list. A table gets a thousand rows that lead back to it, so it's the one, once for all. An object with eight fields or fewer is the receiver of a few stores, and what it's given is mostly the receiver of the next one: a list that is made longer at its end has half as many on the list that way. And what is too large to be walked goes on the list itself, since it may be given to a thousand others.

### 2. Nobody is walked twice

What was walked says so. The two highest bits of a block's state say where it leads, as far as anybody found out:

- **`LEAF`:** nothing lies in it but null, bools, numbers and texts.
- **`CLOSED`:** it leads to nothing but leaves and others that are closed, and to no function that captured something, on any way that doesn't come by one that is on the list.
- **`WRITTEN`:** it's on the list.
- **Nothing,** which is what a new block says.

One bit more is about the other direction. **`INSIDE`,** of a leaf or a closed one and of no other: something closed may lead to it, or did.

**So what says anything at all closes no ring where it's put into one that says nothing.** Were there a way from the one to the other, it would come by one that is on the list, or the other would be closed too. So a row that is put into a second table, a list that is sorted, a disk that goes to another tower: each is a comparison of two words, and machine code makes it by itself.

What a leaf or a closed one says has to stay so when something is put into it. Mostly nobody counts on it, because nothing closed leads there, and then it says nothing any more. If something closed does, the given is walked, and what the receiver says is made right, or it goes on the list. Whoever has to be asked about again and again is written down for that: after 256 values that were walked for stores, the receiver of the last one is. That costs about as much as the walks did.

**Much is known without a walk:**

- A literal says at birth that it's a leaf, or that it's closed, if everything in it is. An object with an empty list in it doesn't say so. That list will get more, and each time it would have to be asked who counts on it.
- An object says at birth that it's closed if it's made of numbers, texts and its class, once the class says so too and is `INSIDE`: then nothing has to be written to the class.
- A receiver that has one holder, the variable that it's in, has nobody that could lead to it. Whatever it said of where it leads it says no more.
- Nor has the list of an object that is being put together: `node.kids.push(made(n))`, where nobody but the variable has `node`, and nobody but `node` the list. That's how a tree is made from its leaves upward. Machine code asks how many have either, and `node` whether the list still lies there, and it does the same for `doc.body.parts.push(part(n))`, from the variable on down. The interpreter looks for `node` among the variables of the function.
- In machine code: what was read out of the receiver, and still lies there, closes no ring at another place of it. That's each step of a sort or a heap. And of two things that the same code made a moment ago nobody else has either.

**Machine code asks the two blocks by itself,** and calls the runtime where they don't answer. In the usual case that's three instructions for a receiver that's on the list or that says nothing, three for what is stored, and six for a receiver that nobody else may have. While a value is on its way from one place to another, both have it with one holder between them (cig-compile's decision 0054). A look goes by holders, so it's counted for both as long as the runtime is asked.

### 3. A look counts who holds whom

It takes the holds on each of the list, and takes off one for each that it comes across in what the others hold. Whoever isn't on the list is gone into **as soon as every hold on it was come across, and not before.**

- **Nothing is missed.** If one of a ring weren't gone into, a hold on it would come from another that wasn't either, and so on, in a circle. And each circle has one on the list.
- **Nothing beside the ring is walked.** What a variable or a table holds too has a hold that isn't come across, and the look stops there.
- **A hold that isn't come across counts as one from somewhere else,** whoever has it. Those that have one stay, with all that they lead to. The rest is held by nothing but itself. So whatever the look can't see makes it keep more, and never less.
- Functions and shared variables that nobody but one of these has are gone through on the way: an object with methods is an object like any other. Of others the look knows nothing, and what they hold stays.
- Where the store that brought the look on tells of one that the script surely has, that one and all that it leads to are marked first. Nobody counts who holds those, and so a large structure that is being made is gone into once and not twice.

The numbers lie in the blocks themselves, in the word that says who reads or changes a list or a map just now. Nobody does while a look runs.

What goes, goes without counting down among itself: only who is held from in there and isn't part of it loses a holder.

### 4. When there is a look

- **When 4,000 more were written down, at those and the 4,000 before them.** Most rings die young: the trees that `cd` makes for one frame. If a look finds next to nothing, one batch goes by without any, then three, then seven, up to 63. So a program that makes one large tree and keeps it pays for a handful of these.
- **When what is written down has three times as much memory as the last look at all of it left, and 32 MB more at least, at all of it.** How much a ring has with all that only it has is known from the last look.
- **When 32 MB were taken for long lists since the last look, at the last 4,000 or as many as there are.** A ring of two can have a list of a million numbers in it.
- **By the count of steps, at all of it:** first after a million steps, and after a look that finds nothing when the run has taken twice as many. It goes through no more than one value for each four hundred steps since the last. A script that lets go of a large graph and then computes for an hour has no other store that would ask.

**So the last ring goes after at most as many steps as the run had taken when it was dropped,** or four hundred for each value that the look goes through, where that is more. That's what holds for the interpreter. Machine code isn't stopped for it: a program that was built has no way back into the middle of a loop, and the first form of this made Mandelbrot take 11 times as long. There the count is asked when the interpreter runs something the next time. A loop that asks the runtime for nothing at all, for an hour, keeps the last ring for that hour.

A look runs from its first step to its last with nothing between, and it goes by what the script does and not by a timer. The same script looks at the same things at the same places on every run and every machine, on the same engine. (Machine code knows of more stores that they close nothing, so its looks come at other places than the bytecode's. No script can see that.)

### 5. Who dies on the list

Its contents go at once, as ever. Its memory has to stay while the list leads there, unless it's struck out. There's no room in a block for its place on the list, and it needn't have one: **what is let go of as one goes in the order in which it was written down,** a document for example, or in the opposite one. So the next one is looked for behind the last that was struck out, then where one was passed by on the way there, and at the list's end: seven places. A document of a thousand lists is off the list when it's gone, all but a few. Whoever isn't found keeps its block, empty, until the next look, or until there are more of these than of the living.

## What it costs

@TABLE@

- **A large structure that is made in one go and stays** is looked at when it has 32 MB, 96, 288 and so on. So each block of it is looked at between 0.5 and 1.5 times, however large it gets, and 0.9 times on average. @TREE@
- **The longest pause where nothing goes** is a look at all of it: @PAUSE@ It comes as seldom as the structure triples.

## What stays until the run ends

What 0027 says of functions: what holds itself through more than a look at a function goes through. And whatever holds itself through a function or a shared variable that several have, if no function leads the search of 0027 there.

## What else there was

- **A mark on both blocks of each such store, and a question wherever a marked one loses a holder.** This is how it began. It misses rings. The variable's own hold can be what is stored: `o.w.back = o`, where nobody reads `o` again. Then nothing is let go of afterwards. And whoever loses its last outside holder may be a third one that no such store had touched. PHP asks at every holder that goes and doesn't leave the thing without any. That's complete, and every program pays for it.
- **To go into whoever has the fewest holds missing first, with a limit,** so that a look at one of a small ring would stop there. It finds a ring of two in no time and one of a thousand never, and each that stays costs its limit again. Looked at together, everyone is gone into once.
- **To write the receiver down for whatever holds something itself,** with no walk at the store. Then a table of documents is on the list, and a look later goes through all of them, out of the cache: 150,000 documents of forty values took 2.03 times as long, and take @DOCS@ with the walk.
- **To write the receiver down as well where the given is too large to be walked.** A thousand objects that name the one they belong to are a thousand on the list, and the walk is made a thousand times.
- **To walk through functions that captured something,** by what they captured for good. Such an object is walked at each store, where the receiver would have been written down once: 1.18 of the instructions of `json`, for 1.06. To pass by those that captured nothing cost as much (1.14), until an object could say at birth that it leads nowhere. Now it's @JSON@.
- **A bit for each shape** that says whether its objects ever led to anything but objects of the same shape. A disk of `towers` leads to disks and never to the pile that it's put on. So the pile needn't be asked about. But it's on the list after its first few moves, and one look at its head says so, which is as much as reading the bit. With both questions about the pile left out altogether `towers` takes 1.08 of the cycles, for 1.10.
- **To walk 64 values, or eight lists and maps.** What closes a ring mostly names the receiver itself or something that has it. A walk that hasn't found it by then is in a large structure, and ends with no answer either. To write somebody down once takes no more than going into two or three. With eight, a graph of a hundred thousand nodes took @GRAPH8@ of the cycles for @GRAPH2@.
- **To keep right what every receiver says.** A list of groups that was a leaf when it was empty had to be asked about at each row. Nobody counted on it.
- **To walk at each store and say nothing afterwards.** Each disk of `towers` has the one below it, and each move walked the pile: 1.18 of the instructions.
- **To call for blocks from memory some steps before they're read,** as collectors do that trace. It brought nothing here: the blocks lie mostly in the order in which they were made.
- **To let every empty block of the list go at once** by a place in each block that says where it is on the list. There is no room for one in a list's head, and it would be written each time the list is put in order.
- **A look in slices,** so that no pause is long (otmof-ops/cig-script#388, idea I311). The numbers of a look would have to lie elsewhere than in the word that says who has a block open, since scripts go on in between. And whoever takes something out of a list or a map would have to ask whether the look has come by there: what was counted in there may be held by a variable by now, and by nothing else. Who puts something in needn't say so. So the price is a question wherever a list or a map is taken out of another or written over, on all engines, also when no look is under way.

## How it's held

@HELD@
