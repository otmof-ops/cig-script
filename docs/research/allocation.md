# Allocation, reuse and the drop

What a list costs cig to make, read and free, which designs of other runtimes
take that cost away, and what a drop that cannot overflow the stack looks like
in safe Rust. It is research R6 of
[#339](https://github.com/otmof-ops/cig-script/issues/339), and it serves
[#302](https://github.com/otmof-ops/cig-script/issues/302),
[#351](https://github.com/otmof-ops/cig-script/issues/351) and cig-compile#35.

## Status

- **Read.** cig-script at `97ad202` and cig-compile at `3b95e5c`; line numbers
  are those trees'. CPython `v3.15.2`, QuickJS-ng `v0.18.0`, Lean 4 `v4.35.0`,
  Koka `v3.2.9`.
- **Measured.** `97ad202` built as a release is (static musl on mimalloc,
  rustc 1.99.1), on the bytecode VM with native code off. A figure is user
  instructions: the least of eleven `perf stat` runs, callgrind for the split
  by function, and probes on the allocator's entries for the blocks. The rows
  and the script that makes every figure are in [data/calls/](data/calls/).
- **Being built.** Step A, the guarded drop, for #351.
- **The rules every answer is held to.** A script sees the same behavior on
  every engine. `src/vm/` is safe Rust. A loop variable is fresh each turn.
  Memory is counted and freed at once. The VM and native code share one value
  layout.

## The answer

1. **`trees` is a call benchmark with a list in it.** A node costs 2,305
   instructions to build, check and drop. Its two calls are about 1,560 of
   them (68%). The allocator is 98 to 118 (4.3% to 5.1%), and all of making
   and freeing 166 to 185 (7.2% to 8.0%). #339 files `trees` under allocation;
   its loss is under [calls.md](calls.md).
2. **A list is two blocks of 48 bytes,** and a node makes two and frees two.
   Of 6.5 drops called a node, one frees anything.
3. **A list nested 4,218,750 deep aborts cig when it is dropped,** on both
   engines. That is step A, and it is a fix and not a speed-up.
4. **Steps B and C are worth a few percent of `trees` each,** and do not close
   its 1.66 times.

## The question

`bench/compute/trees.cig` makes 674,478 two-element lists and frees them all:
trees of depth 13 and 12, then 4,096, 1,024, 256, 64 and 16 trees of depth 4,
6, 8, 10 and 12. #339 gives cig 1.66 times Lua 5.4.6's time on the bytecode,
1.59 warmed and 1.68 compiled, and CPython is faster than cig too. What does
each list cost, and which designs remove that cost without changing anything a
script can see?

## What cig does at `97ad202`

### The list

- `List` is `Rc<RefCell<Vec<Value>>>` (`src/value.rs:19`), and a `Value` is 24
  bytes, tag at 0 and payload at 8 (`src/value.rs:44-59`).
- A two-element list is two blocks of 48 bytes. One holds the strong count,
  the weak count, the `RefCell`'s borrow flag and the `Vec`'s header. The
  other is the buffer of two values. Measured: `trees` asks for 1,348,962
  blocks of 48 bytes, two a list and six at its start, and frees 1,334,445.
- An element is three dereferences away: the register's payload, the first
  block, the buffer.

### The instructions

| what | where | what it does |
|---|---|---|
| lowering of `[a, b]` | `src/lower/bc/mod.rs:2504-2511` | `newlist r, n`, then one `appendlist r, x` an element |
| `newlist` | `src/vm/mod.rs:6234-6238` | `Value::list(Vec::with_capacity(B))`: both blocks allocated; the old content of `R(A)` dropped |
| `appendlist` | `src/vm/mod.rs:6244-6251` | clones `R(B)`, a count up for anything counted, then `try_borrow_mut` and `push` with its capacity test; `R(B)` keeps its own reference |
| `getindex` | `src/vm/mod.rs:1168-1179`, `1276-1290`; second tier `6068-6081` | `try_borrow`, a bounds test, a clone of the element into `R(A)` |
| `overwrite` | `src/vm/mod.rs:6389-6398` | one test of the old value's kind: null, bool, int and float are forgotten with no call, anything else is dropped |
| `ret` | `src/vm/mod.rs:4719-4720`, `4781-4791` | moves the result out of its register and stores it in the caller's `R(A)` |
| frame entry | `src/vm/mod.rs:4564-4571` | sets the callee's registers past its parameters to null through `overwrite`: where most stale references are counted down |
| `for` over a list | `fast_iterprep`, the `iternext` arm of `fast`, `src/vm/mod.rs` | `iterprep` copies every item into the loop's own list, and `iternext` copies each one again into the loop's variable. Since #339's shared losses the copy is written over the list the loop's last run left (below, experiment 7) |
| `list.push` | `src/stdlib/methods.rs:379-383`; native helper `src/vm/mod.rs:1451-1479` | always writes in place, and returns a clone of the list |
| drop of a list | no `impl Drop` in `src/value.rs` | the compiler's glue: count down; at zero drop each element, free the buffer, free the block |

**The bytecode says nothing about liveness.** The lowering computes every
value's last use (`src/lower/bc/mod.rs:1492-1544`) and uses it only to hand
the register back to its allocator (`1546-1559`). No instruction says its
operand dies, and a dead register keeps its value until something writes over
it (`docs/BYTECODE.md:741-748`; [lua.md](lua.md), entry 17). The verifier
already refuses a read of a register before a write
(`docs/BYTECODE.md:731-733`).

### Can a script tell when a list is freed?

Not by anything found.

- **No value is a file.** `Value`'s kinds are null, bool, int, float, string,
  list, map, function, builtin, module and chain (`src/value.rs:30-42`).
- **No value has a drop a program can see.** `docs/BYTECODE.md:743-748` states
  it as contract. The one `impl Drop` in `src/` that a value can reach is
  `Scope`'s (`src/interp/env.rs:120-140`), which nulls its slots and returns
  the array to a pool. The journal's `Drop` (`src/burn/journal.rs:623`) is on
  the journal.
- **No weak reference, and no count a script can read.** A search of `src/`
  for `Weak<` and `Rc::downgrade` finds one comment, and `Rc::strong_count`
  appears only in the VM's tests.
- **No address.** `Rc::as_ptr` is used at `src/value.rs:280-281`, `298-299`
  and `src/stdlib/json.rs:73`, `86`, each time as a key that never leaves the
  walk. `src/` has no `{:p}`, and a function prints as `<pull name>` or
  `<pack>` (`value.rs:401-406`).
- **No count of live bytes.** `max_alloc()` is read by `check_alloc`, which
  tests one request (`src/value.rs:551-562`), and by a printout. So a value
  freed earlier or later cannot move `E514`.

### The deep value

A list nested by `xs = [xs]` aborts the process when it is dropped: `thread
'cig' has overflowed its stack`, `SIGABRT`. Both engines pass at 4,187,500
levels and fail at 4,218,750, with no step budget. The cause is the derived
drop of `Value`
(`docs/research/studies/05-reference-counting-lean-koka-lobster.md` in
otmof-ops/cig-compile, entry 12, which measured 1.25.0 fine at 4,000,000 and
aborting at 4,500,000 after 9,000,000 steps, inside the default budget of
10,000,000).

The two engines drop it at different moments. The tree-walker dies at `xs =
null`. The VM runs that statement and the next and dies when the run ends: the
literal `[xs]` is built in a register of its own and copied into `xs`'s, and
nothing writes that register again.

| walk on a value's depth | where | bound today |
|---|---|---|
| drop of a list, map, function, cell, chain | the compiler's glue; `Cell` is `Rc<RefCell<Value>>` (`src/vm/mod.rs:462`); `Chain` holds values (`src/value.rs:62-72`); `Function` holds a scope (`src/value.rs:75-82`) | none: the stack |
| `Scope::drop` | `src/interp/env.rs:120-140` | none |
| equality | `equals_in`, `src/value.rs:265-318` | none on depth; `seen` is searched linearly at each level, so time grows with the square of the depth |
| display | `write_repr`, `src/value.rs:364-418` | 512 levels of lists and maps, then `…` |
| sort order of containers | `compare` falls to `repr()`, `src/stdlib/methods.rs:535-545` | 512, through display |
| JSON out | `from_value_in`, `src/stdlib/json.rs:52-92` | cycles refused; no depth bound in the lines read |
| JSON in | `to_value`, `src/stdlib/json.rs:22-43` | as deep as the parser lets a document be |
| canonical JSON | `write_canonical`, `src/pass.rs:752` | none by its signature |
| the hash walk under `cigpass1-global` | `feed`, `src/pass.rs:811-813` | 256 |
| copy | `l_copy`, `src/stdlib/methods.rs:692-694`; the `iterprep` snapshot | shallow: no recursion |

## What a node costs

Three small programs build a tree of depth `d` and keep it, build and check
it, and build and drop it. A figure is the difference of two depths over the
nodes added (32,768 from 14 to 15, 65,536 from 15 to 16; the two agree to
0.1).

| phase | instructions a node | blocks made | freed | by function |
|---|---:|---:|---:|---|
| build | 1,155 | 2 (48 + 48 bytes) | 0 | `run_fast` 526, `run_fast_frames` 328 (the one call a node), `fast_call` 203 (`newlist` and two `appendlist`), the allocator 54 at its two entries and 73 with its page work, a drop 22 |
| check | 1,038 | 0 | 0 | `run_fast` 637, `run_fast_frames` 328 (one call a node), drops 28, `equals_in` 25, `Value::clone` 22 |
| drop | 112 | 0 | 2 | the list's `drop_slow` 46, `mi_free` 44, `drop_glue<Value>` 20 |
| all three | 2,305 | 2 | 2 | |

- **`trees` whole** is 1,555,277,042 instructions, 2,306 a list. Over the
  whole run the allocator is 4.4%, `run_fast_frames` 28.3% and `run_fast`
  50.3%.
- **The two calls a node** are 656 in `run_fast_frames` and their share of
  `run_fast`. At the 781 of a call in `fib` ([calls.md](calls.md)) that is
  about 1,560, 68% of a node.
- **The allocator** is 98 a node at its three entries
  (`_mi_theap_malloc_zero`, `mi_malloc`, `mi_free`), 4.3%, and 118 with the
  work on new pages that a tree kept alive causes, 5.1%. #302's census had it
  at 13.3%, before mimalloc was asked the direct way (decision 0006).
- **Making and freeing,** the build's allocator and the whole drop, is 166 to
  185, 7.2% to 8.0%.
- **Counts that cancel.** The build calls `drop_glue<Value>` twice a node and
  frees nothing. The check calls `Value::clone` twice and `drop_glue` 2.5
  times, and frees nothing: each `t[0]` counts the child up and the register's
  old value down. The drop calls it twice and one frees. Of 6.5 drops called a
  node, one frees something. The counts inlined into the loop are not in this.
- **The frame's null fill** was about 157 instructions a call in `trees`, 7.5%
  ([lua.md](lua.md), entry 17). It is 0.85% of the run now.
- **Earlier counts of a list literal:** `[null, null]` was 633 instructions on
  the VM ([lua.md](lua.md), entry 19), or 614 against 450 for `luajit -joff`
  ([luajit.md](luajit.md), B6).

## What the others do

**1. CPython 3.15: a list literal steals its elements.**
`_PyList_FromStackRefStealOnSuccess` (`Objects/listobject.c:3313-3330`) makes
the list at its final size and moves each stack reference into it. No count
goes up and none comes down. **Take,** as one instruction, `listof A, B, C`
(step B).

**2. CPython: a list is a header and an items array, and freed headers are
kept.** `PyList_New` pops a header from a free list or allocates one, then
allocates the items array (`Objects/listobject.c:261-300`). `list_dealloc`
counts the items down from the back, frees the array and pushes the header
back (`576-599`). The list keeps at most 80 headers
(`Include/internal/pycore_freelist_state.h:13`), linked through each object's
first word (`36-44`), in the interpreter state or, on the free-threaded build,
the thread state (`Include/internal/pycore_freelist.h:17-31`). **Reject for
the released builds, adapt where the system allocator is used.** A freed tree
overflows 80 entries at once. In safe Rust the list would be a thread-local
reached from a `Drop`, and its pop and push are not clearly cheaper than
mimalloc's.

**3. CPython: a tuple is one block, with a free list a length.** `tuple_alloc`
pops from `tuples[size-1]` for sizes 1 to 20, else allocates header and items
together (`Objects/tupleobject.c:37-62`). `tuple_dealloc` pushes the block
back, up to 2,000 a size (`255-283`, `1301-1308`;
`pycore_freelist_state.h:11-12`). **Adapt the one block; reject the lists by
size,** for entry 2's reason. cig's form is a list whose first two elements
live in the counted block (step C).

**4. CPython: pymalloc.** Size classes step by 16 bytes up to 512
(`Include/internal/pycore_obmalloc.h:138`, `163`). An allocation pops the
pool's `freeblock` and a free pushes onto it (`Objects/obmalloc.c:2494-2525`,
`2766-2791`). **Reject: cig has this.** mimalloc's page free list is the same
shape, reached the direct way
(`docs/decisions/0006-mimalloc-asked-the-ordinary-way.md`). CPython's
two-element items array is 16 bytes where cig's is 48: that is the value's
size ([values.md](values.md)).

**5. CPython: a deep free is deferred only near the stack's end.**
`_Py_Dealloc` reads the stack margin. Under 2 it puts the object on
`tstate->delete_later` and returns (`Objects/object.c:3294-3305`,
`3179-3198`). At 4 or more the list is drained in a loop (`3203-3217`,
`3348-3350`). A shallow free pays one margin test. **Adapt.** cig counts depth
in a thread-local instead of reading the stack (step A). It is the cheapest of
the four designs for a shallow value.

**6. QuickJS-ng: arrays.** `JS_NewArrayFrom` makes the object, grows its
fast-array buffer and copies the values in, taking ownership
(`quickjs.c:6391-6415`). The object also has a property array, freed apart
(`quickjs.c:7068`). **Reject the layout:** it is heavier than cig's. The move
is entry 1's.

**7. QuickJS-ng: zero-count objects freed without recursion.**
`js_free_value_rt` moves an object whose count reached zero onto
`rt->gc_zero_ref_count_list` and starts `free_zero_refcount` only when no
drain is running (`quickjs.c:7163-7174`). That function loops on the list's
head (`7113-7128`), and a child that reaches zero during the loop is only
queued. The link is the list node every object has for the cycle collector.
**Adapt the flag, reject the link.** A link word in every block costs memory,
and queueing every freed container costs a push each.

**8. Lean 4: small objects and the drop loop.** Small objects are sized in
steps of 8 bytes up to 4,096 (`src/include/lean/lean.h:32-33`, `486-487`),
through mimalloc when built with `LEAN_MIMALLOC` (`16`, `509-510`).
`lean_dec_ref_cold` is a loop: delete one object, pop the next from `todo`
(`src/runtime/object.cpp:455-471`). `todo` is threaded through the dead
objects' header words (`281-332`), which is why the build refuses HWASAN and
ARM MTE (`294-309`). **Take the loop, reject the header link:** writing a link
into a freed header is raw memory.

**9. Koka: the drop walks down and back up with no stack.**
`kk_block_drop_free_recx` stores the parent in the child block's first field
and the resume index in its header (`kklib/src/refcount.c:367-448`), with
shortcuts for a one-field block and a list node (`383-402`). Large vectors
still recurse (`351-364`). The older routine recursed to a fixed depth first
(`MAX_RECURSE_DEPTH (100)`, `559-619`). **Reject the pointer reversal,** which
is not safe Rust. **Adapt the depth limit,** which is entry 5's counter.

**10. Perceus reuse, Lean's reset and reuse** (Reinking et al., PLDI 2021;
Lorenzen and Leijen, ICFP 2022). Study 05 in cig-compile, entries 6 to 9 and
16, rejects static reuse for cig's lists, whose shapes are not fixed. `trees`
adds a reason: it has no reuse site. `make` drops nothing and `check` builds
nothing. **Reject the static pass. Adapt a run-time form, not for `trees`:**
when `newlist` or `listof` writes a register that still holds a list whose
count is one, clear and refill that block. A list a closure kept has a count
above one, so a fresh variable each turn holds by itself. Its hit rate is not
counted.

**11. Drops at last use and borrowed parameters** (study 05, entries 1, 2, 4,
5 and 17; `docs/research/studies/06-swift-ownership-and-arc-roc.md`). A call's
arguments are the callee's parameters in place already
(`docs/BYTECODE.md:728-729`), so the call counts nothing: the count is the
clone that fills the window. **Take the last-use move where an instruction
consumes a window** (`listof`). **Reject borrowed arguments in the VM:** a
register is a `Value` and a `Value` owns, and a callee may write the parent
list through another name. **Adapt for compiled code later.**

**12. "Count is one" writes** (study 05, entry 15). **Reject for lists:** a
cig list is a shared, mutable value and `l_push` always writes in place
(`src/stdlib/methods.rs:379-383`). The entry stands for strings.

**13. Allocation sinking** ([luajit.md](luajit.md), B6). **Reject for
`trees`:** every list it makes is returned or stored in its parent, so no site
qualifies. B6's verdict for stage C stands for other programs.

**14. Lua: registers never cleared, and `OP_SETLIST`** ([lua.md](lua.md),
entries 17 and 19). **Take.** `listof` is `OP_SETLIST` with ownership. The
verifier treats the taken registers as unwritten afterward, as it treats
registers above a call's row, so no liveness bit is added to the format.

**15. mimalloc as decision 0006 uses it. Keep.** The one-block list moves the
hot size from two blocks of 48 bytes to one of 80, or 64 with a 16-byte value.

## The design, and its order

**A. A guarded drop. Being built, for #351.** A thread-local counts the
guarded drops in progress on the stack. Under a fixed depth (64 is the
starting value) a container drops its children where they are, as today. At
the depth it hands its storage to a thread-local list and returns, and the
outermost drop frees what waits there in a loop. So the stack holds a bounded
number of frames of glue, whatever the value's depth.

- **The `Drop` goes on what an `Rc` points at, never on `Value`.** A `Drop` on
  `Value` would forbid moving a payload out of a matched value, which the VM
  does (`put_result`, `src/vm/mod.rs:6315-6328`).
- **Five pointees share the guard:** the list's storage; the map's `Entries`
  (`src/shape.rs:346`; since #243 its entries are a row or, past 32 keys, a
  boxed table, and a drop too deep hands over whichever holds them); `Chain`,
  whose step may be another chain
  (`src/interp/eval.rs:1125`); `Scope`; and the inside of a closure's cell
  (`src/vm/mod.rs:462`). Every path through a function crosses one of them:
  its scope's slots, or its upvalue list's cells.
- **No `Drop` on `Function`.** Its children are a scope and a list of cells,
  not values, and a `Drop` that takes nothing leaves both to the glue, which
  runs after the count is set back. `Scope` has a `Drop` that takes its slots
  already (`src/interp/env.rs:126-130`): the guard goes there, before its
  early return (`123-125`). A scope's parent chain is as deep as the source
  nests: a call's scope is a child of its function's closure scope
  (`src/interp/eval.rs:618`, `927`), and every other scope a child of the one
  it is written in.
- **A deep container hands over its storage whole,** the `Vec<Value>` or the
  map as one entry. Copying each child out would make a 240 MB transient of a
  list of 10,000,000 elements at the limit, which `E514` never sees.
- **The count is set back by a guard value's own `Drop`.** The release profile
  does not abort on a panic, and panics are caught with the process going on
  (`crates/cig-native/src/loader.rs:764-953`, `src/lower/mod.rs:161`,
  `src/burn/tin.rs:1108`, `src/main.rs:589`). An unwind through a drop would
  otherwise leave the count raised, and nothing handed over on that thread
  would be freed again.
- **The list is reached with `try_with` and `try_borrow_mut`,** as
  `env.rs:132-133` does. It has a destructor, and a container dropped by a
  thread-local destroyed after it would panic in one, which aborts. Where the
  list is gone, the children are dropped in place.
- **A nested drop never drains.** The drain runs with the count held at one,
  and a flag says whether anything waits, so a shallow drop does not touch the
  list.
- **What a shallow value pays:** a thread-local read, a compare, two stores
  and the flag's test a freed container. It is counted on `trees`, `json` and
  a program of many small containers with the change that builds it
  ([#351](https://github.com/otmof-ops/cig-script/issues/351)): over 1% on any
  program sends it back.
- **What the fast paths pay:** nothing new. `overwrite` still forgets scalars
  with no call, and a count that goes down without reaching zero never reaches
  a `Drop`.
- **Nothing moves a guarded pointee's fields out by value** but
  `Entries::into_inner` (`src/shape.rs:474-476`), which becomes
  `std::mem::take`. `src/` has no `Rc::try_unwrap`, `into_inner`,
  `unwrap_or_clone` or `make_mut`, and `Rc::get_mut` only at `env.rs:290`,
  `308`.
- **Handing over changes the order children are dropped in.** No drop does
  anything a script can see.

**B. `listof A, B, C`:** `R(A)` is the list of `R(B..B+C)`, taken, with those
registers left null.
- **Lowering.** `Kind::MakeList` takes a window as a call does
  (`src/lower/bc/mod.rs:3300-3345`), makes or moves each element into it, and
  emits one instruction. Literals longer than 255 elements keep `newlist` and
  `appendlist`.
- **The VM** builds the storage at its final length by moving the registers
  out, in the fast loop's second tier beside `newlist` (`src/vm/mod.rs:6234`)
  and on the general path (`4002`). A register that carries a cell is read
  through it.
- **Files.** `crates/cig-bytecode/` (opcode, decoder, a verifier rule),
  `docs/BYTECODE.md`, `src/lower/bc/mod.rs`, `src/vm/mod.rs`, and the
  generator's handling of list literals. It moves the bytecode format's
  version, and with it kept modules.
- **What it works on.** `fast_call` is 203 of a node's 2,305 instructions for
  `newlist` and two `appendlist`. An interior node of `make` saves two
  dispatched instructions, two counts up, two down, two borrow tests and two
  capacity tests, and its child registers are null afterward, so later
  overwrites take the arm with no call.

**C. Two elements inline.**

```rust
pub struct Items(Repr);
enum Repr { Inline { len: u8, at: [Value; 2] }, Heap(Vec<Value>) }
```

- **Layout.** A list of up to two elements lives in the counted block: counts
  16, borrow flag 8, `Items` 56, 80 bytes in one block. That is by the types,
  and wants a `size_of` assertion beside `Value`'s. A third push moves the
  elements to `Heap`. An element is then two dereferences away.
- **Native code** reads and writes elements in place, but by an address and a
  count: `Helpers::list` hands out the first element's address and the length
  (`crates/cig-native/src/loader.rs:101-106`; the host at
  `src/vm/mod.rs:1429-1449`), and the generator strides by `value::SIZE`
  (`crates/cig-codegen/src/body.rs:1397-1403`, `1438-1491`, `3723-3745`).
  `cig_native::layout` names no offset inside a list. So only the host's
  `list` changes, and its view ends at the next helper call already, which
  covers the move from inline to heap.
- **What it touches.** Every site that treats a borrowed list as a
  `Vec<Value>`. `Items` offers the slice view by `Deref` and the `Vec` methods
  the runtime uses.
- **What it is worth.** One block and one free a list, 674,478 of each on
  `trees`: about half the allocator's 98 to 118 instructions a node, so 2.1%
  to 2.6% of a node, and a dereference on every element read.

**Order: A, B, C.** A is a fix. B comes before C because it changes no type,
and C touches every list site in the standard library for a few percent.

| alternative | why it lost |
|---|---|
| `Drop` on `Value` with a work list | forbids moving payloads out of a match; every register write would call it |
| `Drop` on `Function` | its children are not values; guarding `Scope` and the cell covers every path through it |
| a work list on every container drop (QuickJS-ng's shape) | a push and a pop a freed list, where the counter costs a compare |
| a header-threaded work list (Lean, Koka) | raw writes into freed blocks |
| `smallvec` for the storage | the storage needs cig's own `Drop`, so a newtype is needed either way; the safe enum adds no dependency |
| a free list of list blocks in the VM | duplicates mimalloc's page list on the released builds; needs a thread-local in `Drop` |
| a custom `Rc` without the weak count and borrow flag (16 of the 80 bytes) | a new crate holding `unsafe` needs a case no figure makes yet |
| a move bit on `appendlist` | new liveness information in the format and a new verifier rule; `listof` needs neither |
| static reuse (Perceus, reset and reuse) | no site in `trees`; shapes not fixed |
| allocation sinking | every list in `trees` escapes |
| borrowed arguments in the VM | not expressible in safe Rust with owning registers |

## What is left to measure

1. **Counts up and down a node, the inlined ones too,** and how many of the
   downs happen in the frame's fill. Read from the lowering, an interior node
   counts lists up five times and down five. If that is wrong, B's saving
   changes.
2. **Where each engine's stack ends,** for a nested list, a nested map, a
   chain of closures, a chain in a chain (`chain k { c }` in a pull called on
   its own result), a tree-walker closure chain through `Scope`, and mixed
   nesting. The count finds the depth only. It cannot say a type needs no
   guard: the step budget is a default, and a value can be dropped with less
   stack left, at call depth near `E506`'s 4,000 or inside a native helper
   (`src/vm/mod.rs:1481-1522`).
3. **A free list against the allocator:** a pop and push of a kept block
   through a thread-local against mimalloc's malloc and free of the same size,
   on the musl build and on a system-allocator build. If the free list is
   cheaper by more than 20 instructions a list on a target cig ships, entry 2
   becomes adapt for that target.
4. **The guard's cost:** instructions added a freed list by A on `trees`,
   `lists`, `json` and a program that frees many separate containers. Over 1%
   of any, the guard is looked at again.
5. **How often the destination still holds a list of count one** at `newlist`,
   over the benchmark set, before and after B. Under 10% of lists made outside
   `trees`, entry 10's run-time reuse is dropped. Over 50% on any program, it
   is built after C.
6. **Lists by length when made and when freed** (0, 1, 2, 3, 4, more). If 3 or
   4 is common, C's inline count is decided with the value's size: the block
   is 32 + 24n bytes today and 32 + 16n with a 16-byte value.
7. **What `iterprep`'s snapshot costs** on `lists` after C. It decides whether
   the snapshot is studied next.

   Measured before C, with #339's shared losses (instructions on the VM, an
   item of a list of 1,000 ints walked by `for x in xs { t = x }`, musl
   build, from an Intel PT trace of every instruction): the snapshot was
   36 of the turn's 195, 20 to copy the item (`to_vec`) and 16 to drop it
   when the loop next ran (`drop_glue` called for each int), and two
   blocks a loop, taken at `iterprep` and given back at the next one. The
   loop's own list in `R(A+1)` is now written over in place when nothing
   else holds it (`Rc::get_mut`): 14 an item, no block and no drop call.
   A loop over an empty list went from 560 instructions to 353, start to
   end, and one over one item from 906 to 516; a turn of 1,000 from 280
   to 155, with the next item taken in the fast loop's first tier and
   `mov` written by its kind. What is left is the copy itself. A snapshot that copies nothing until the list is written
   needs every write to a list to ask whether a walk is under way, in
   `Items` and in the native code that pushes: not tried.

## Not settled

- **What equality and JSON should do with a very deep value:** an error at a
  fixed depth, as display elides at 512, or a work list of their own. It is a
  language decision. The quadratic `seen` search in `equals_in` is separate
  and can be fixed either way.
- **The benchmark's Python twin,** list or tuple nodes, was not read. Entries
  2 and 3 cover both.
- **mimalloc's size classes at 64 and 80 bytes,** and Lean's and Koka's
  allocation bodies, were not read at their pins. Only their entry points are
  cited.
