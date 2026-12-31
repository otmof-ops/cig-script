# The bytecode format

CigScript's stage-B VM runs a register bytecode. This file is the
format's **contract**: everything in `crates/cig-bytecode/` implements
it, the VM core runs it, the lowering (`src/lower`, [LOWERING.md](LOWERING.md))
writes it for `cig run --engine vm` and for cig-compile alike, and future
packages can rely on the rules below without reading the crate's code.
See otmof-ops/cig-compile#31 for the stage-B issue.

The format's version is `3` (layout 3: a directory of functions read in
place, each function with a table of the functions it calls by index and
a table of operand lists). A
reader opens exactly its own version and refuses any other with `E1050`;
see "Versioning". No release has carried the format yet.

## File layout

A module file is a header, a head, a directory with one fixed-width
entry per function, the function bodies, one string pool, and the line
region. Everything is little-endian. Every offset is from the module's
first byte, so a module that starts at an aligned address (a program's
`bytecode` section starts at a multiple of 16) keeps its bodies aligned.

```text
0      header        40 bytes
40     head          32 bytes
72     directory     92 bytes per function, in pre-order
       bodies        each a multiple of 4 bytes, back to back
       string pool   UTF-8, every name and string constant once
       line region   each function's line rows, delta-coded, back to back
```

Each part has exactly one place: the parser computes where each region,
body and line stream must start and how long it must be, and refuses any
offset or length that differs (`ParseError::BadOffset`, naming the field
and the function). Nothing lies between the parts and nothing follows the
line region (`ParseError::TrailingBytes`). A module is at most 4 GiB.

### Header (40 bytes)

| offset | size | field | notes |
|--------|------|-------|-------|
| 0 | 4 | magic | ASCII `CIGB` |
| 4 | 2 | format version | `3` in this revision |
| 6 | 2 | flags | none defined; `0` in this revision |
| 8 | 32 | integrity hash | BLAKE3-256 of every byte after the header |

A file whose magic is not `CIGB` is refused as not a bytecode module
(`ParseError::BadMagic`). A file whose version is not the reader's is
refused (`ParseError::BadVersion`). A file whose flags are
not zero is refused (`ParseError::BadFlags`): no flag is defined, so a
set one is never ignored. A file whose integrity hash does not match
the hash of its payload is refused (`ParseError::BadIntegrity`).
Together these leave no byte of a module unchecked: the magic, the
version and the flags are compared, and the hash covers itself and
every byte after the header (the head, the directory, the bodies and
their padding, the pool and the line region). A program's start relies
on this and checks its `bytecode` section by this hash alone
(`docs/PROGRAMS.md`). The hash is checked before any other byte is read.

### Payload

The payload is everything after the header. It starts with the head:

| offset | size | field | rule |
|--------|------|-------|------|
| 40 | 4 | function count `n` | at least 1; `72 + 92 × n` within the file (`BadCount`, `functions`) |
| 44 | 4 | source name: pool offset | the source file name, or empty (a string reference, below) |
| 48 | 4 | source name: length | |
| 52 | 4 | bodies offset | `72 + 92 × n` |
| 56 | 4 | pool offset | the end of the last body |
| 60 | 4 | pool length | |
| 64 | 4 | line region offset | pool offset + pool length |
| 68 | 4 | line region length | line region offset + length = the file's length |

The head holds what the regions' positions already imply, so a reader
finds each region with one read and no sum; the parser checks every one
of them against the layout.

**The directory** follows at offset 72: one 92-byte entry per function,
in **pre-order** (a function, then each of its children's subtrees in
order). A function's index in the directory is its `fn<i>`, the number
the verifier's and the loader's errors give. Function 0 is the top level.

**A string reference** is a pool offset and a length (`u32` each). It is
refused when it runs past the pool (`ParseError::BadIndex`, naming the
reference: `source name`, `function name` or `string constant`) or when
it starts or ends inside a UTF-8 character (`ParseError::BadString`). The
pool as a whole is UTF-8 (`ParseError::BadString`, `string pool`, with the
offset of the first byte that is not). The writer stores each distinct
string once, in the order first used: the source name, then for each
function in directory order its name and its string constants.

**The line region** holds each function's line rows, in directory order,
back to back; a function's directory entry gives its stream's offset (from
the line region's start), its length in bytes and its row count. A start
that does not need a position never reads it.

### Per-function tables (self-contained)

Each function still owns its tables, and **operand indices never cross a
function boundary**:

- `constants` — the function's constant pool (`LOADK`, `GETFIELD`,
  `SETFIELD`, `CALLM`, `BURN_OP` index it);
- `callees`: the functions this one calls by index. `CALLF A, B, K`
  calls the function `callees[K]` names, and the table holds that
  function's directory index. An instruction has 8 bits for an operand
  (16 with `WIDE`) and a module may have more functions than that (cigo
  has 1,038), so the instruction names an entry of its function's table,
  as it names a constant, and one word serves a module of any size;
- `lists`: the function's operand lists. A list is a row of one to 64
  operands, each a register of the frame or a constant of the function's
  pool: where a value already lies when an instruction reads it. A list
  form (`CALLM.L`, `CALLB.L`, `INTERP.L`, `LISTOF`, `MAPOF`) names a
  list by its index and reads every operand of it in place, so nothing
  is moved into a window first. A lowering writes equal lists of one
  function once;
- `regions` — the function's burn-region table;
- `handlers` — try/catch/finally regions;
- `instrs` — the instruction stream;
- `span_base` — the function's anchor for line rows;
- `lines` — one row per instruction pc that can fault;
- `region_rows` — pc range to region id (into this function's
  `regions`);
- `children` — the functions this one may `CLOSURE`: `CLOSURE A, Bx`
  names the child at `children[Bx]`, and the table holds that child's
  directory index.

Every table but the line rows is fixed-width and lies in the function's
body, so its `k`th entry is read at `body + table offset + k × width`
without reading the entries before it. The text of a string constant is
in the module's pool; a function's bytes still change only when the
function does, apart from where its strings and its body sit, and apart
from its `callees` and `children`, which hold directory indices: those
change when a function before the one they name is added or removed.

### Function (the directory entry, 92 bytes)

| offset | size | field | rule |
|--------|------|-------|------|
| 0 | 4 | name: pool offset | a string reference; empty for a lambda |
| 4 | 4 | name: length | |
| 8 | 4 | parent | its parent's directory index; `0xFFFF_FFFF` for function 0 |
| 12 | 1 | kind | `0` main, `1` pull, `2` lambda (`BadTag`, `function kind`) |
| 13 | 1 | requires_burn | `0` or `1` (`BadTag`, `requires_burn`) |
| 14 | 2 | arity | parameter count |
| 16 | 4 | reg_count | registers in the frame |
| 20 | 4 | body offset | from the module's start: the bodies offset for function 0, the end of the body before for each later one |
| 24 | 4 | body length | exactly what the counts below give, rounded up to a multiple of 4 |
| 28 | 4 | instruction count | |
| 32 | 4 | constant count | |
| 36 | 4 | handler count | |
| 40 | 4 | region-row count | |
| 44 | 4 | region count | |
| 48 | 4 | upvalue count | |
| 52 | 4 | child count | |
| 56 | 4 | line rows offset | from the line region's start: 0 for function 0, the end of the stream before for each later one |
| 60 | 4 | line rows length | bytes |
| 64 | 4 | line row count | at most a fifth of the length (`BadCount`, `lines`): a row is at least five bytes |
| 68 | 12 | span_base | `(byte_offset, line, col)` of the first token, three `u32` |
| 80 | 4 | callee count | entries of the function's `callees` |
| 84 | 4 | list count | the function's `lists` |
| 88 | 4 | list operand count | the operands of all its lists together |

**The tree.** The parser checks, before it builds any function, that the
directory is one tree in pre-order (`ParseError::BadTree`, naming the rule
and the function): function 0's parent is `0xFFFF_FFFF`; every later
function's parent is an earlier function on the path from function 0 to
the function just before it (`parent`, `pre-order`); each function's
children table lists exactly the functions that name it as their parent,
in increasing order (`child`, `child order`, and `child count` when a
function is listed by none); a child index past the directory is
`BadIndex`, `child`. No function is deeper than 64 below function 0
(`ParseError::TooDeep`). The parser builds the tree without recursion.

**The body**, at the entry's body offset (always a multiple of 4), holds
the tables in this order, each entry at its fixed width:

| part | width | each entry |
|------|-------|------------|
| instructions | 4 | the instruction word (see `Instr`); first, so the code words of a body are 4-aligned and read where they lie |
| constant values | 8 | by the constant's tag: `Bool` 0 or 1, `Int` an `i64`, `Float` the `f64`'s bits, `Str` a string reference (pool offset in the low 32 bits, length in the high 32) |
| handlers | 20 | `(u32 pc_start, u32 pc_end, u32 handler_pc, u32 catch_reg, u32 finally_pc)` |
| region rows | 12 | `(u32 pc_start, u32 pc_end, u32 region)` |
| children | 4 | the child's directory index |
| callees | 4 | the directory index of a function a `callf` of this one calls |
| list ends | 4 | for each list, how many of the list operands lie before its end: list `k` is the operands from the end of list `k - 1` (0 for the first) to its own |
| list operands | 4 | one operand: its index in the low 16 bits (a register of the frame, or a constant of the pool), the top bit set for a constant, bits 16 to 30 zero |
| regions | 8 | `(u8 class, u8 label kind, two zero bytes, u32 label)` |
| upvalues | 4 | `(u8 kind, a zero byte, u16 index)` |
| constant tags | 1 | `1` Bool, `2` Int, `3` Float, `4` Str |
| padding | 0 to 3 | zero bytes, to a multiple of 4 |

Every reserved byte and every padding byte is zero (`ParseError::BadPadding`,
naming it). A constant tag outside 1 to 4 is `BadTag`, `constant`; a
`Bool` value other than 0 or 1 is `BadTag`, `bool`. A list's end before
the end of the list before it, or past the list operand count, is
`BadIndex`, `list end`; a list operand count the last list does not end
at is `BadOffset`, `list operand count`; an operand with a bit of 16 to
30 set is `BadTag`, `list operand` (each operand has one encoding). Both
counts are among those a body's length is made of (`BadOffset`, `body
length`).

**Line rows.** Each row is five LEB128 numbers (seven bits a byte, low
bits first, the top bit set on every byte but the last; at most five
bytes, in the shortest form):

1. `pc`, as a zigzag delta from the row before (0, -1, 1, -2 ... written
   as 0, 1, 2, 3 ...);
2. `span_off`, as a zigzag delta from the row before;
3. `span_len`, as it is;
4. `line_off`, as a zigzag delta from the row before;
5. `col`, as it is.

The first row's deltas are from zero. A number longer than five bytes,
not in its shortest form, or whose field leaves `0..=u32::MAX`, is
`ParseError::BadVarint`, naming the function and the offset. A stream must
hold exactly its row count in exactly its length (`Truncated`, `line
rows`, or `BadOffset`, `line rows length`).

### What the fields mean

- **Constants** are of four kinds; a float's bits are stored, so a NaN
  payload round-trips. A `null` constant is not needed: `LOADNULL` loads
  null directly. Rich values (lists, maps, closures) are built by
  instructions.
- **A burn region**: class `0` normal, `1` unlit; label kind `0` none
  (its label must be `0xFFFF_FFFF`), `1` a string constant of this
  function's pool (the label is its index), `2` a register of the frame,
  read when `burn.enter` runs. A label of kind `0` with any other label,
  or an unknown kind, is refused (`ParseError::BadTag`, `region label
  kind`): each label has one encoding. A class above 1 is `BadTag`,
  `region class`.
- **An upvalue**: kind `0` parent-local (the index is a register of the
  parent) or `1` parent-upvalue (an upvalue of the parent); any other kind
  is `BadTag`, `upvalue kind`.
- **A handler**: `catch_reg` and `finally_pc` are `0xFFFF_FFFF` when
  absent. Every `pc` field must be a first-word pc (see Instructions
  below).
- **A line row**: at `pc` the running instruction came from the span
  starting `span_off` bytes after `span_base.byte_offset`, `span_len`
  bytes long, `line_off` lines below `span_base.line` (0 = same line), at
  1-based column `col` (absolute, since columns reset).
- **A region row**: every pc in `pc_start..pc_end` (half-open) belongs to
  region `region` of this function, or to none when `region` is
  `0xFFFF_FFFF`.

### Why these choices

- **A directory of fixed-width entries.** A loader finds any function's
  body, its counts and its parent with one read at `72 + 92 × i`, without
  parsing the functions before it. 92 bytes keep every field a plain
  `u32` (or smaller, at its natural alignment); on a module of a thousand
  functions the directory is 92 KB, about 6% of the bytes.
- **Pre-order, with both the parent and the children table.** Pre-order
  is the numbering the verifier and the loader already use (`fn<i>`). The
  parent lets the verifier check a function's upvalues against its parent
  without the parent's body; the children table turns `CLOSURE A, Bx` into
  a directory index in one read. Both are stored and checked against each
  other, so neither can disagree with the tree.
- **A table of callees, filled in when the module is whole.** A
  function's directory index is its place in the pre-order, which exists
  only when every function has been lowered, and a call may name a
  function lowered later. So the instruction holds `K`, which the
  lowering knows when it writes the call, and the table takes the
  indices in one pass at the end: no instruction is written twice. The
  head of every function is in the directory, so a `callf` is verified
  against its callee (kind, arity, upvalue count) without the callee's
  body.
- **Operand lists as two tables.** A list has no fixed length, and a
  body's length has to follow from the directory's counts alone (it is
  checked when the module is opened, before any body is read). So the
  directory counts the lists and their operands, and the body holds each
  list's end and then every operand, both at four bytes: list `k` is
  found at `ends[k - 1]..ends[k]` without reading the lists before it,
  and the tables after them stay on a 4-byte boundary.
- **4-byte alignment, instructions first.** A body starts at a multiple of
  4 and its first table is the code words, so they are read where they lie
  (`u32::from_le_bytes`, no `unsafe`, no copy into a staging buffer). The
  8-byte constant values are read the same way at a 4-byte alignment.
- **Constant values in 8 bytes, tags apart.** Every constant is read at
  `k × 8` without decoding the ones before it; the one-byte tags sit after
  the other tables so they cost no alignment padding.
- **One string pool.** A string used in many functions (a key, a builtin
  name) is stored once: on cigo, 16,619 string constants and 1,016 names
  hold 7,946 distinct strings.
- **Line rows in a region of their own, delta-coded.** The line table was
  more than half of a module's bytes, and a run only reads it to place an
  error. Most rows sit on the same line as the row before and a few bytes
  after it, so deltas take one byte where `u32`s took four. A start never
  has to touch the region.

### Instr

A fixed 32-bit word, little-endian on the wire.

```
  bits 0-7   : opcode
  bits 8-15  : A (u8)
  bits 16-31 : B+C  (two u8 for ABC, one u16 for ABx, one i16 for AsBx)
```

The opcode table is in `crates/cig-bytecode/src/opcode.rs`. Each
opcode declares a format (ABC / ABx / AsBx) and per-slot operand
kinds: register, constant, string constant, function (child), callee
(an entry of `callees`), list (an entry of `lists`), upvalue, handler,
region, builtin index, burn
class, packed burn op, pc-relative signed jump, a plain immediate, an
argument count, or the wide-prefix extension.

### The `WIDE` prefix

`WIDE` is itself an ABx-layout word whose `A` and `Bx` are the **high
bits** of the next instruction's operands. Prefixed operands widen to:

- ABC next: `A = wide.A << 8 | next.A` (16-bit `A`), `B = wide.Bx[0..8]
  << 8 | next.B` (16-bit `B`), `C = wide.Bx[8..16] << 8 | next.C`
  (16-bit `C`);
- ABx next: `A = wide.A << 8 | next.A` (16-bit `A`), `Bx = wide.Bx <<
  16 | next.Bx` (32-bit `Bx`);
- AsBx next: the same, with the 32-bit value read as signed.

The whole crate decodes through one function,
`crate::instr::decode(instrs, pc)`, which returns a `DecodedInstr`
with full operands and a `pc` that is the first-word pc. The
verifier, the disassembler and the VM all call it.

**`WIDE` is never** the last word of a function, and may not be
followed by another `WIDE`. The verifier checks both.

**Nothing may point at the second word of a prefixed pair.** Jump
targets, every handler pc field, every region row's `pc_start`, and
every line row's `pc` must each be a first-word pc. Exclusive `pc_end`
fields may be any instruction start or the function's length.

## Instructions, by group

Each entry says which operands carry what. `R(x)` is a register,
`K[i]` is a constant in this function's pool, `pc + offset` is a
signed pc-relative jump, `U(i)` is an upvalue.

### Moves and constants

| op | fmt | effect |
|----|-----|--------|
| `nop` A | ABC | nothing; right after some instructions it carries the position of one of their parts, and after a `getfield` its `A` says what the read is for |
| `mov` A, B | ABC | `R(A) = R(B)` |
| `loadk` A, Bx | ABx | `R(A) = K[Bx]` |
| `loadnull` A | ABC | `R(A) = null` |
| `loadbool` A, B | ABC | `R(A) = (B != 0)` |
| `loadint` A, sBx | AsBx | `R(A) = sBx as int` |
| `loadg` A, Bx | ABx | `R(A) = the prelude value named K[Bx]` (a builtin, a module or `args`; `K[Bx]` is a string) |

### Arithmetic

| op | fmt | effect |
|----|-----|--------|
| `add`/`sub`/`mul`/`div`/`mod`/`pow` A, B, C | ABC | `R(A) = R(B) ∘ R(C)` |
| `neg` A, B | ABC | `R(A) = -R(B)` |
| `addk`/`subk`/`mulk`/`divk`/`modk`/`powk` A, B, K | ABC | `R(A) = R(B) ∘ K[C]` |

Integer overflow raises `E503`.

### Comparison and logic

| op | fmt | effect |
|----|-----|--------|
| `eq`/`lt`/`le` A, B, C | ABC | `R(A) = R(B) ∘ R(C)` |
| `not` A, B | ABC | `R(A) = !R(B)` |
| `eqk`/`ltk`/`lek` A, B, K | ABC | `R(A) = R(B) ∘ K[C]` |
| `eqj`/`ltj`/`lej`/`nej` A, B, sC | ABC (C signed jump) | if `R(A) ∘ R(B)` (or `!=` for `nej`), `pc += 1 + sC` |

**NaN note.** `!(a < b)` is not `b <= a` when a float may be NaN. A
lowering that wants the opposite of a comparison does the compare
followed by `TESTN`, not a swapped operand pair.

### Control

| op | fmt | effect |
|----|-----|--------|
| `jmp` sBx | AsBx | `pc += 1 + sBx` |
| `test` A, sBx | AsBx | if truthy(`R(A)`), `pc += 1 + sBx` |
| `testn` A, sBx | AsBx | if falsy(`R(A)`), `pc += 1 + sBx` |
| `testset` A, B, sC | ABC (C signed jump) | if truthy(`R(B)`), `R(A) = R(B)`; else `pc += 1 + sC` |
| `forprep`/`forloop` A, sBx | AsBx | integer `for i in a..b` fast path; uses the four-slot window `R(A..A+4)` (start, limit, step, induction variable) |
| `loop` sBx | AsBx | back-edge; the step-budget check hangs off this |
| `iterprep` A | ABC | initialize iterator from `R(A..A+4)` (source, state, control, item) |
| `iternext` A, sBx | AsBx | step the iterator through `R(A..A+4)`; if done, `pc += 1 + sBx` |

### Data

| op | fmt | effect |
|----|-----|--------|
| `newlist` A, B | ABC | `R(A) = new list, cap = B` |
| `newmap` A, B | ABC | `R(A) = new map, cap = B` |
| `getfield` A, B, K | ABC | `R(A) = R(B).K[C]` (inline cache on `B`'s shape) |
| `setfield` A, K, B | ABC | `R(A).K[B] = R(C)` |
| `getindex` A, B, C | ABC | `R(A) = R(B)[R(C)]` |
| `setindex` A, B, C | ABC | `R(A)[R(B)] = R(C)` |
| `appendlist` A, B | ABC | `list R(A).push(R(B))` |
| `insertmap` A, B, C | ABC | `map R(A)[R(B)] = R(C)` |
| `interp` A, B, C | ABC | string interpolation from `R(B..B+C+1)`; result in `R(A)` |
| `interp.l` A, L | ABC | `R(A) =` the texts of the operands of `lists[B]`, joined |
| `listof` A, L | ABC | `R(A) =` a new list of the operands of `lists[B]` |
| `mapof` A, L | ABC | `R(A) =` a new map of `lists[B]`, a key and a value in turn; every key is a string constant and no two are equal |

### Calls

| op | fmt | effect |
|----|-----|--------|
| `call` A, B, C | ABC | `R(A..A+C+1) = call R(A)(R(A+1..A+1+B))` |
| `callf` A, B, K | ABC | `R(A) = call callees[K](R(A+1..A+1+B))`: the callee is the function the table's entry names, and `R(A)` is written, never read |
| `callb` A, B, C | ABC | call builtin `B[u8]` with `C` args from `R(A+1..A+1+C)`; result in `R(A)` |
| `callm` A, K, C | ABC | call method `K[B]` on `R(A)` with `C` args |
| `callb.l` A, B, L | ABC | `R(A) =` builtin `B` called with the operands of `lists[C]` |
| `callm.l` A, K, L | ABC | `R(A) =` method `K[B]` called on the first operand of `lists[C]`, with the rest as its arguments |
| `ret` A | ABC | return `R(A)` |
| `tailcall` A, B | ABC | tail-call, `B` args from `R(A+1..A+1+B)` |

**What a call leaves undefined.** `call A, B, C` runs the callee in a
frame that starts at `R(A+1)`: its parameters are the arguments where
they already are, and its other registers lie over the caller's
registers from `R(A+1+B)` up. So after `call A, B, C`, every register
past the call's result row (`R(A+C+1)` and up; `C` is the count of
result registers the row covers after `R(A)`, `0` for one result)
holds no value a run may read before an instruction writes it, and a
cell that register carried is gone: a write after the call is a plain
write, and the closures that shared the cell keep it. `R(A)` is the
result and `R(A+1..A+C+1)` are null, as before. This holds on every way
on from the call: the next pc, and a catch or a finally an error from
the callee reaches. A lowering places a call's window above every
register that holds a value across the call; the verifier holds a
module to it (`read-before-write`). `callf A, B, K` makes the same
frame, at `R(A+1)`, with a result row of `R(A)` alone: after it `R(A)`
is the result and every register from `R(A+1)` up is undefined in the
same way. `tailcall` ends its frame and
leaves nothing behind to read. `callb`, `callm`, `burn.op` and the five
list forms make no frame in this machine (a builtin, a method or a
callback that runs compiled code runs it in a VM of its own) and leave
every register but their result as it was.

**The list forms.** `callm.l`, `callb.l`, `interp.l`, `listof` and
`mapof` are the forms of `callm`, `callb`, `interp`, `newlist` with its
`appendlist`s and `newmap` with its `insertmap`s that read their
operands where they lie. Each names an entry of its function's `lists`
(`L`: `C` of the two calls, `B` of the other three, 8 bits or 16 with
`WIDE`) and reads every operand of it, in the list's order, when it
runs: a register of the frame, or a constant of the pool. It then
writes `R(A)` and no other register. `R(A)` may be one of the operands
(`s = s.trim()` is `callm.l s, "trim", [s]`): every operand is read
before `R(A)` is written, and an instruction that raises leaves `R(A)`
as it was. They make no frame and leave no register undefined. The
window forms stay, for what a list does not hold: more than 64
operands, a builtin called with none, a map with a key made at run time
or one key twice; and `call`, `callf`, `burn.op`, `exhale`, `pack` and
`chain.make` have no list form.

### Closures

| op | fmt | effect |
|----|-----|--------|
| `closure` A, Fn | ABx | `R(A) = new closure of this function's children[Bx]` |
| `getup` A, U | ABC | `R(A) = upvalue(B)` |
| `setup` U, A | ABC | `upvalue(A) = R(B)` |
| `cellnew` A | ABC | `R(A) = fresh cell with R(A)` (per-iteration cell) |
| `cellget` A, U | ABC | `R(A) = cell(upvalue(B))` |
| `cellset` U, A | ABC | `cell(upvalue(A)) = R(B)` |

### Errors

| op | fmt | effect |
|----|-----|--------|
| `try.enter` H | ABx | open handler `H` (of this function's `handlers`) |
| `try.leave` A | ABC | leave the innermost open try: `A = 0` normally (into its finally, if it has one), `A != 0` dropping what its finally had pending |
| `throw` A | ABC | throw `R(A)` (`cough`) |

### Burns

| op | fmt | effect |
|----|-----|--------|
| `burn.enter` class, Rg | ABx | enter region `Bx` (of this function's `regions`) with class `A` (the region's own class); a register label is read here |
| `burn.op` A, K, packed | ABC | `R(A) = burn_op(callee=K[B], kind=low 4 of C, args=R(A+1..A+1+(C>>4)))` (unwidened); with `WIDE`, `C` is 16 bits, low 8 are the kind and high 8 are the arg count |
| `burn.leave` | ABC | leave the current burn |
| `comp.enter` A, K, K | ABC | the current burn has an `unburn { }`: `R(A)` is its state map, `K[B]` the compensation's source, `K[C]` the state's name (empty for none) |
| `comp.leave` | ABC | the burn's body ends: the compensation stops covering its ops |

### The rest

| op | fmt | effect |
|----|-----|--------|
| `pack` A, B | ABC | `pack(R(A..A+B))` (once, before any burn); trailing `nop`s may give each root its position |
| `exhale` A, B | ABC | `exhale(R(A..A+B))` |
| `chain.make` A, B, C | ABC | `R(A) = chain(R(A+1..A+1+B))`: the name, then a label and a value per step; trailing `nop`s may give each step its position; `C = 1` also declares it as a top-level name |
| `steps` A, Bx | ABx | set the frame's loop nesting to `A`, then charge the step budget by `Bx` ticks ("How the VM reads it" says where a lowering puts one) |

## Jump semantics (one rule)

Every jump instruction in every format uses a **signed** offset.
The target is:

```
target = pc + 1 + offset
```

where `pc` is the first-word pc of the (possibly-prefixed)
instruction. The offset is:

- `sBx` (16 bits, 32 with `WIDE`) for AsBx opcodes (`jmp`, `test`,
  `testn`, `forprep`, `forloop`, `loop`, `iternext`);
- signed `C` (8 bits, 16 with `WIDE`) for ABC fused jumps (`eqj`,
  `ltj`, `lej`, `nej`, `testset`).

The verifier requires `0 <= target < n_instr` and that `target` is a
first-word pc.

## The verifier's rules

The verifier runs on every function before the VM executes any of its
instructions: on the whole module at once (`verify_module`), or on one
function at its place in the module (`verify_function`, with the counts
it needs from its parent and its children taken from the directory; "How
the VM reads it" says when a run does which). It returns the first
failing rule as a `VerifyError`; the VM wraps the result as `E1050` with
the text `the program's bytecode does not verify: <rule> at fn<i>+<pc>`.
Each function's rules read one decode of its instructions, which the VM
loads from.

The rules (one bullet per `VerifyError` variant, matched by its
`rule()` method):

- **`bad-opcode`** — an instruction's opcode byte is not one of the
  defined values.
- **`register-out-of-range`** — an operand of kind `Reg` is past the
  function's `reg_count`, or a `burn.enter` enters a region whose label
  is a register past it. `burn.enter`'s class is not a register: a
  one-register function may hold an unlit burn.
- **`register-range-out-of-range`** — the inclusive end of a register
  range (`CALL`, `CALLF`, `CALLB`, `CALLM`, `TAILCALL`, `PACK`, `EXHALE`,
  `CHAIN.MAKE`, `INTERP`, `BURN.OP`) is past `reg_count`. A list form
  has no range: its registers are its list's (the list rules below) and
  its `R(A)` (`register-out-of-range`).
- **`const-out-of-range`** — a constant index is past this function's
  constant pool.
- **`const-not-string`** — an operand of kind `StrConst` indexes a
  non-string constant.
- **`jump-out-of-range`** — `target < 0` or `target >= n_instr`. All
  jump offsets are signed.
- **`func-out-of-range`** — a `CLOSURE` indexes past this function's
  `children`.
- **`callee-out-of-range`**: a `CALLF`'s `K` indexes past this
  function's `callees`.
- **`callee-not-in-module`**: an entry of the function's `callees` holds
  an index past the module's last function. Every entry is held to this,
  whether a `CALLF` names it or not, so whatever reads the table finds a
  function under each entry.
- **`callee-not-a-pull`**: the function a `CALLF` names is the top
  level or a lambda. The top level is entered once, by the run; a lambda
  is a value, and is called as one.
- **`callee-has-upvalues`**: the function a `CALLF` names has an
  upvalue. A `CALLF` makes a frame with no upvalue list: only a function
  that reads no variable of another is called without its closure.
- **`callee-arity-mismatch`**: a `CALLF`'s `B` is not the arity of the
  function it names. The VM makes the call with no count checked; a call
  that may give the wrong count is a `CALL`, which raises `E401` when it
  is reached.

  The four rules on the callee read its directory entry (its kind, its
  arity, its upvalue count), not its body, so they hold for a function
  verified alone at its first entry as for the whole module at once.
- **`list-out-of-range`**: the `L` of a `CALLM.L`, `CALLB.L`,
  `INTERP.L`, `LISTOF` or `MAPOF` indexes past this function's `lists`.
- **`list-bad-length`**: a list of the function's `lists` holds no
  operand, or more than 64. Every list is held to this and to the two
  rules below, whether an instruction names it or not, so whatever reads
  the table (an instruction, the VM's loader, a compiler) finds a value
  under every operand of every list.
- **`list-register-out-of-range`**: an operand of a list names a
  register past the function's `reg_count`.
- **`list-const-out-of-range`**: an operand of a list names a constant
  past the function's pool.
- **`mapof-keys`**: the list a `MAPOF` names is not a key and a value in
  turn with every key a string constant and no two keys equal. The rule
  names what failed (`VerifyError`'s `why`): `odd-length`,
  `key-not-a-constant`, `key-not-a-string`, `key-twice` (two keys of one
  text, by one constant or by two). The VM then makes the map with no
  key checked and none looked up.
- **`upvalue-out-of-range`** — a `GETUP`/`SETUP`/`CELLGET`/`CELLSET`
  indexes past the function's upvalue list.
- **`handler-out-of-range`** — a `TRY.ENTER` indexes past the
  function's handler slice.
- **`handler-bad-range`** — a handler entry's `pc_start >= pc_end`,
  its `pc_end > n_instr`, its `handler_pc >= n_instr`, its
  `catch_reg >= reg_count` (when not sentinel), or its `finally_pc
  >= n_instr` (when not sentinel).
- **`handler-ranges-interleave`** — two handlers overlap without one
  containing the other. Handlers nest.
- **`burn-unbalanced`** — the burn instructions do not fit the
  function's **burn rows**: its region rows that name a region (a row
  whose `region` is the sentinel is outside every burn and takes no part).
  A burn row is one burn's pcs, from its `burn.enter` to the pc after its
  last instruction. The rule names what failed (`VerifyError`'s `why`):
  - `rows-interleave`: two burn rows overlap without one holding the
    other, or start at the same pc. A burn's code is one range, and burns
    nest as their blocks do;
  - `row-without-enter`: a row's first instruction is not a `burn.enter`
    of the row's region. The only way into a burn is its `burn.enter`;
  - `row-falls-out`: a row's last instruction is not a `burn.leave` and
    falls through (anything but `ret`, `tailcall`, `throw`, `jmp`,
    `loop`). The run cannot walk off a burn's end with it still open;
  - `enter-outside-row`: a `burn.enter` lies in no row of its region. Every
    burn a run can enter is in the table. A `burn.enter` inside its row
    but not at its start (a re-entry after a jump, which no run reaches)
    is accepted;
  - `leave-outside-row`: a run of `burn.leave`s, with only `comp.leave`s
    between them, has more `burn.leave`s than there are burn rows around
    its first. Each closes one burn around it: leaving two burns at once
    on a `break` is two, and a leave outside every row is too many;
  - `jump-into-row`: a jump operand, or a handler's `handler_pc` or
    `finally_pc`, lands inside a burn row other than at its start, from
    outside that row (for a handler: its range is not inside the row).
    Only the `burn.enter` is entered from outside.

  These are rules on the table, not on the order of instructions: a
  `burn.leave` on a way out (`comp.leave`, `burn.leave`, then the jump a
  `break` or `continue` makes) needs nothing after the jump, and a body
  that ends in a terminator needs no `burn.leave` after it. They refuse
  a malformed module early; they do not prove a burn is open when a
  `burn.op` runs. The VM's burn stack does that (below).
- **`burn-class-mismatch`** — a `burn.enter`'s class `A` is not its
  region's class.
- **`burn-op-outside-region`** — a `BURN.OP` lies in no burn row and the
  function is not marked `requires_burn`.
- **`region-out-of-range`** / **`region-bad-range`** — the region
  table references an unknown region id in this function, or has
  `pc_start >= pc_end`, or `pc_end > n_instr`.
- **`call-arity-too-high`**: the argument count of a `CALL`/`CALLF`/
  `CALLB`/`CALLM`/`TAILCALL` plus the base register runs past the frame.
- **`line-table-bad-row`** — a line table row names a pc past the end
  of the function, or two rows are not strictly ascending.
- **`not-terminated`** — the last decoded instruction of a function
  is not one of `RET`, `TAILCALL`, `THROW`, or a `JMP` (whose target
  the jump rule has already checked).
- **`arity-exceeds-reg-count`** — a function's `arity` is greater
  than its `reg_count`.
- **`wide-dangling`** — a `WIDE` prefix is the last word of a
  function, or is followed by another `WIDE`.
- **`mid-pair-reference`** — a jump target, a handler pc field, a
  region-row `pc_start`, or a line-row `pc` points at the second
  word of a `WIDE` pair.
- **`empty-function`** — the function has no instructions at all.
- **`frame-too-large`** — `reg_count` is greater than 65 536 (the
  widest register index the format can carry).
- **`upvalue-capture-out-of-range`** — a child function's upvalue
  descriptor names a parent register or a parent upvalue that is not
  there, or the module's top-level function declares an upvalue (it
  has no parent).
- **`nested-too-deep`** — the function nesting exceeds 64 levels.
- **`read-before-write`** — an instruction reads a register whose value
  is undefined on some way a run can reach it, and nothing writes the
  register first. The one case is a call's (`after-call`): after `call
  A, B, C`, `R(A+C+1)` and up are undefined, and after `callf A, B, K`,
  `R(A+1)` and up (see "What a call leaves undefined"). The rule follows
  every way the VM can go: jumps and
  fall-throughs (a fused jump, `testset`, `forprep`, `forloop` and
  `iternext` write their registers only on the way they write them), an
  error offered to the tries open at its pc as the VM offers it (to a
  catch, whose `catch_reg` is then written, or a finally; an error from
  a call's callee comes with the callee's frame having run), a `try.leave`
  into its finally, and a finally's end back to the pc after the
  `try.leave` that entered it, or out with its error. What counts as a
  read is what the VM reads: every register operand an instruction takes
  a value from (a call's callee and arguments, a `callf`'s arguments and
  not its `R(A)`, every register of a list form's list and not its
  `R(A)`, the windows of `interp`,
  `exhale`, `pack`, `chain.make` and `burn.op`, the `for` and iterator
  windows, `cellnew`'s own register), a `closure`'s captured parent
  registers, a `burn.enter`'s register label, and `comp.enter`'s state
  register when it names one. The error names the read's pc, the
  register, and a call that leaves it undefined. A read the run never
  reaches is not refused.
- **`uncharged-cycle`** — within a function, the instructions that are
  not a `steps` with `Bx >= 1` form a cycle: some way back to an
  instruction already run passes no `steps` that charges the step
  budget. Every edge the VM can take counts: the fall-through (except
  after `ret`, `tailcall`, `throw`, `jmp` and `loop`), every jump operand
  (the plain and fused jumps, `forprep`, `forloop`, `iternext`), and an
  edge from every pc inside a handler's range to its `handler_pc` and
  `finally_pc` and on to every handler around it. A charging `steps`
  ends every edge out of it but one: inside a handler's range it keeps
  its edge to that handler, because once the budget is spent it raises
  each time it runs. The error names the lowest pc on the cycle. The
  check is linear in the function's size and does not recurse.

A module that satisfies every rule is safe to run with no further
bounds checks — with the one carve-out named in "What the verifier
cannot know" below: the burn stack is kept at run time, not here.

## What the verifier cannot know

Some rules are the VM's, not the format's. The verifier accepts the
operand; the VM checks it once at module load, or at run time, and
refuses the module (or the call) with the interpreter's own error.

- **`callb`'s and `callb.l`'s builtin index.** `B` is 8 bits unwidened,
  16 bits with `WIDE`. The VM checks every `callb` and `callb.l` index
  against its builtin
  catalogue when it loads a module (cig has about 230 builtins today;
  a growing set means the format allows 16 bits). An unknown builtin
  refuses the module with `E1050`.
- **`loadg`'s name.** The verifier checks that `K[Bx]` is a string.
  The VM checks the name against the interpreter's prelude (its global
  builtins, its modules, and `args`) when it loads a module, and
  refuses an unknown one with `E1050`.
- **`burn.op`'s kind and callee.** The low 4 bits (or low 8 with
  `WIDE`) of `burn.op`'s packed `C` operand name a burn-op kind, and
  `K[B]` names the builtin. The VM checks at load time that `K[B]` is a
  builtin of its catalogue whose kind is that kind (`vm::burn_op_kind`),
  and refuses anything else with `E1050` (`unknown-burn-op`).
- **A region's constant label** must be a string constant
  (`region-label`), checked at load. A register label is read when
  `burn.enter` runs: a string is the label, anything else the
  tree-walker's own error (below).
- **`requires_burn`'s bargain.** A function marked `requires_burn`
  verifies a bare `BURN.OP` wherever it sits in that function's body.
  In exchange, its `burn.op` is refused at run time when no burn is open
  anywhere on the stack, with the interpreter's own `E701` at the op,
  exactly where and when the tree-walker raises it. The VM does not
  refuse the call itself, a `call` or a `callf`: a pull whose effect is
  conditional runs
  outside a burn in the tree-walker as long as the effect is not taken,
  and so it does on the VM. The format does not attempt to prove the
  call site through static means.
- **Burn state at run time.** The verifier's burn rules are on the
  region rows; a jump can still leave a burn without `burn.leave`, or
  reach a `burn.op` after its burn's `burn.leave`, so they do not imply a
  burn is open at the moment `burn.op` runs. **The VM carries the burn
  stack at run time** and refuses:
  - a `burn.leave`, `comp.enter` or `comp.leave` with no burn (or no
    compensation) open in its frame (an internal error that names the
    instruction: the tree-walker has no such state);
  - a `burn.op` in a function that is not `requires_burn` while its
    frame has no burn open: the interpreter's `E701`.

  Neither lands on `E1050`. The verifier's rules are there to catch a
  malformed module early, not to be the VM's guarantee.
- **Frame-size and nesting ceilings.** The verifier refuses a
  `reg_count` greater than **65 536** (the widest register index is
  16 bits with a `WIDE` prefix), and refuses a module whose function
  nesting exceeds **64** levels. The parser enforces the same
  nesting limit on the directory's parents (the parser does not
  recurse, but the verifier, the VM and a module's drop walk the tree).
- **Upvalue captures.** Every `UpvalDesc` in a child function is
  checked against the direct parent: a parent-local capture must
  index inside the parent's `reg_count`, a parent-upvalue capture
  inside the parent's upvalue count. The module's top-level
  function has no parent, so it has no upvalues.

## How the VM reads it

The VM core (`src/vm/`) settles these points the tables above leave
open. A lowering writes to them.

- **Only verified code runs: each function is verified before its
  first instruction runs.** `verify_module` returns a `Verified` and
  `verify_function` a `VerifiedFunction`, which nothing else can make;
  `vm::load` takes only the first, and the VM loads a function only from
  the second. `vm::refusal` words a `VerifyError` as the `E1050` above.
- **When.** `vm::load` verifies and loads every function of a parsed
  module before anything runs. A compiled program's start opens its
  module with `vm::open` instead, which reads only what the start needs:
  - at the start, before the first instruction: the header, the BLAKE3
    over every byte after it, the head, the string pool (UTF-8 as a
    whole), every directory entry's offsets and lengths, the tree and its
    depth (`cig_bytecode::Reader::open`); every function's name, kind,
    flags and upvalue descriptors, and its upvalues against its parent's
    registers and upvalues (`verify_upvalues`: the one rule that reads
    another function, checked for every function); and the top level,
    read, verified and loaded;
  - every other function the first time a run enters it (a call, a call
    by index, a tail call, a callback from a builtin), before its first
    instruction: its
    body and line rows read with every check the parser makes of them,
    every verifier rule at its place, then the load-time checks below.
    A function that fails is `E1050` (`does not verify: <rule> at
    fn<i>+<pc>`, or `does not read: <what>`), raised at the call as an
    error of the run, so the run's burns roll back; it stays unloaded,
    and none of its instructions ever run. `closure` makes a closure
    without entering its function: it reads only the head checked at the
    start. A `callf` is verified with the function it stands in, against
    its callee's head (read at the start for every function), and the
    callee's body is read when a call first enters it;
  - `CIG_VALIDATE=1` parses the whole module and verifies and loads every
    function at the start, as `vm::load` does: a module any function of
    which fails is refused before anything runs.

  Damage is never deferred: the start checks the hash over every byte of
  the module, so a changed byte anywhere is refused before the first
  instruction. Only a module whose hash was recomputed after a change can
  reach a refusal at a first call.
- **Load-time checks.** Each function is decoded once, through
  `crate::instr::decode`, into a table by pc (the verifier's table). A `callb` or
  `callb.l` index past the
  builtin catalogue refuses the module with `E1050` (`unknown-builtin
  at fn<i>+<pc>`), and so do a `loadg` name the prelude does not have
  (`unknown-prelude-name`), a `burn.op` whose callee is not a builtin of
  its kind (`unknown-burn-op`), and the burn rules below. A `callf`'s `K`
  is looked up in its function's `callees` here, once: the loaded
  instruction holds the callee's directory index, and a run never reads
  the table. A function's `lists` are kept as the module has them, one
  row a list (an operand is four bytes, a register or a constant by its
  index): nothing of a list is decoded while a run goes.
- **The builtin catalogue** is `stdlib::builtin_catalogue()`: the
  global functions, then the functions of `fs`, `path`, `json`,
  `text`, `proc`, `time`, `hash`, `cig`, `pass`, `math`, `env`, `csv`
  and `log`, each in its table's order. An index is valid for the cig
  the program was compiled against.
- **Positions.** An error at a pc takes its position from the line
  row at that pc; a pc with no row takes the nearest row before it,
  and a pc before every row takes `span_base`. The VM builds one
  position per row, not one per instruction. A lowering gives a row
  to every pc whose error the interpreter positions differently from
  the instruction before it.
- **What a run records of itself.** A `steps` is also where a `cig run`
  samples itself (decision 0004): the countdown the fast loop keeps for
  the budget stops one step short of the next sample point as well, each
  16,381 steps, and each 2,039 for the first few hundred. The `steps`
  that reaches it credits one sample to the function on top and to its
  own pc, which counts for the steps before it. A function with some
  8,000 to 16,000 steps in a run is recorded for 256 steps on the general
  path, and again at each doubling (decision 0003). What the run found (a bucket
  of samples a warm function and a `steps` instruction in one, what its
  sites saw, and what native code left) is kept in the tin for `cig
  cherry warm`. A sample counts no step, and nothing of it is written
  into the bytecode: the budget, `E515` and its position are what they
  are without it. A compiled program takes none.
- **The step budget.** `steps A, Bx` sets the frame's loop nesting to
  `A`, then counts `Bx` steps one at a time on the interpreter's
  counter, each checked against the budget with the pc's position.
  The interpreter's loop depth (which picks the wording of `E515`) is
  the sum of the nestings of the frames on the stack. To stop on the
  same step and line as the tree-walker, a lowering emits `steps k, 1`
  where the tree-walker counts a step (each statement, at the
  statement's span; each turn of a `while` after its condition holds,
  and each item of a `for`, at the loop's span), `steps k, 0` where a
  loop starts (before its condition, with `k` the nesting inside it)
  and `steps k-1, 0` where it ends (the nesting outside it).
  A `steps` with `Bx > 1` stops at that one instruction, so folding is
  exact only where nothing between the folded steps can be observed.
- **`loop`** is a back-edge jump. It counts nothing; the step a loop
  turn costs is the `steps` on the loop's path, and the verifier
  refuses a cycle without one (`uncharged-cycle`).
- **Operators.** Every arithmetic and comparison instruction calls the
  interpreter's own operator (`interp::ops`). `pow`/`powk` are
  `math.pow`: CigScript has no power operator. There is no `gt` or
  `ge`: `a > b` is `le a, b` then `not`, and `a >= b` is `lt a, b`
  then `not` (or the fused jump with the branches swapped). Keeping
  the operand order keeps the interpreter's `E403` wording (`cannot
  compare int and string`); ordering a NaN is an error either way.
- **Calls.** `call A, B, C` with a compiled function in `R(A)` checks
  the arity (`E401`) and the depth (`E506`, at 4000) as the
  interpreter does, then runs the callee in a new frame whose `R(0..B)`
  are the arguments. Anything else in `R(A)` (a builtin, a module, a
  number) goes to the interpreter's own call. The callee's frame starts
  at the caller's `R(A+1)`: its parameters are the arguments in place,
  nothing is copied, and its registers past them start null. The result
  goes to `R(A)`; `R(A+1..A+C+1)`, the rest of the row's window, is set
  to null. Registers above the row may hold anything after the call
  (what the callee left there); the verifier has refused every read of
  one before a write (`read-before-write`). A frame that makes cells
  (its function has a `cellnew`) gives them up when it ends, and its
  call takes them off its registers from `R(A+1)` up (an argument is
  read out of its cell first), so a callee's frame never starts on a
  cell. The register stack grows when a frame needs more than there is
  and is not shrunk when one returns: it is at most the deepest chain of
  frames' registers (each frame starts inside its caller's), so `E506`'s
  depth times the largest frame, and the allocation ceiling (`E514`)
  refuses it before that. What a returned frame left in its registers
  stays there until a later frame starts over them (setting them null)
  or the run ends, where the tree-walker drops a call's values when it
  returns. No program can see the difference: no value has a drop that
  does anything a program can observe (values are strings, lists, maps,
  functions, builtins, modules and chains; a closure's cell is kept by
  the closures that share it), and no register left that way is read
  again before it is written. It is memory held a little longer, bounded
  by the deepest the stack has been. Nor does a value's depth show where
  it is dropped: one nested millions of levels deep (a list in a list, a
  map in a map, a closure that holds a closure, a chain of chains) is
  dropped in a loop past 64 levels, where a frame of the stack for every
  level once ended the process (`src/drops.rs`, cig-script#351).
  `callf A, B, K` calls the function its table's entry names and
  finds nothing out at the call that the verifier settled at load: it
  reads no function value from `R(A)`, tests no tag, kind or program,
  counts no arguments (`B` is the callee's arity, so no `E401` comes
  from it) and pushes no upvalue list (the callee has none). What it
  does is what is left of a `call`: the callee is read, verified and
  loaded at its first entry (`E1050` at the call), a typed entry is
  called when the program has one for the arguments' types, the depth is
  counted (`E506` at 4000, the same error at the same position), the
  stack grows when the frame needs more, a caller that makes cells gives
  up the ones from `R(A+1)` up, and the frame starts at `R(A+1)` with
  its registers past the arguments null. The result goes to `R(A)`,
  whatever lay there: a value in `R(A)` before a `callf` is held until
  the return writes over it, where a `call` drops it when the function
  value is loaded there. No program can see that either (no value's
  drop is observable, and the allocation ceiling counts no live value).
  `ret` is the same instruction for both.
  `tailcall` moves its arguments down
  to the frame's `R(0)` and sets the rest of the new function's registers
  null. `tailcall` reuses the frame, and still counts one call of
  depth and keeps the replaced frame's loop nesting until the chain
  returns, so `E506` and `E515` read as they would after a plain call.
  A frame's record holds no value and owns nothing: the callee is read
  where it lies in `R(A)` (the register below the frame, where its result
  goes), the tries and burns a frame opens are kept on two lists of the
  machine from where that frame's begin, and a closure that captured
  anything is held on a third while a frame runs it, so a call and a return
  move a small record and drop nothing of it. `call` of a compiled function, `ret`
  and `tailcall` change frames in the frame loop itself; an instruction's
  position is looked up only when it raises an error.
- **`closure`** makes a function value (`<pull name>`, or `<pack>` for a
  lambda) in one allocation, with the variable it captured in it; two or
  more lie in one allocation beside it. It has the name every closure of
  that function shares, the function's arity and no parameter names, and is
  a value like any other: the tree-walker and a builtin's
  callback (`xs.map(f)`, a sort key) call a compiled function, and the
  VM calls an interpreted one, each with the other's arity (`E401`) and
  depth (`E506`) rules. A builtin that calls a compiled function back for
  one element after another (`map`, `filter`, `reduce`, `each`, `any`,
  `all`, `find`, `sort_by`) has all the calls made in one go
  ([decision 0047](decisions/0047-a-builtin-makes-its-calls-in-one-go.md)):
  on the fast loop alone, on a window of registers that the interpreter
  keeps; in the function's machine code, where it has some; or on one VM
  for all that are left. Whichever it is, each call starts on registers
  that are null past its arguments and without a cell, with nothing open,
  and is counted and ended as a call from anywhere is. What calls once (a
  chain's step, the tree-walker) has a VM for that call.
  The interpreter keeps one set of a VM's vectors (registers, cells,
  frames, tries, burns, closures) between them: a VM takes it when it is
  made and gives it back emptied, and one made inside another's call finds
  the set taken and makes its own: two live machines never share one. A set
  whose registers grew past 16,384 is given back to the
  allocator instead. A call from compiled code to compiled
  code of the same program takes no Rust stack (the VM's frames are a
  list); a callback level takes some, about what the tree-walker takes
  for the same recursion (some 5 KB in a release build), so `E506`'s 4000
  levels fit in the stack `cig` gives its evaluator.
- **Cells.** A register can carry a cell. `cellnew A` gives `R(A)` a
  fresh cell holding `R(A)`'s value; from then on every read of `R(A)`
  reads the cell and every write writes it, until the frame ends.
  `closure` gives the child each upvalue in one of two forms: the cell of
  a parent register that carries one, shared, or a copy of the value of a
  parent register that does not. A parent upvalue is handed on in the form
  the parent has it. `getup`/`cellget` read either form, and
  `setup`/`cellset` write a cell; a copy is not a variable, and a write to
  one is the internal error `E900`. A copy and a cell are the same thing
  to a script when nothing writes the variable after the closure took it,
  so a lowering gives `cellnew` only to the register of a captured variable
  that something can write later (`docs/LOWERING.md` says which), and to
  every variable a closure writes, before its
  first write in each instance of its scope: for a variable made fresh
  each turn of a loop, at the top of the turn, before the turn's item or
  declaration is written, so the closures of earlier turns keep theirs.
  A register that held a variable with a cell takes `cellnew` before it
  is used for another. A closure that captured the cell it lies in (a
  function that calls itself) and the cell keep each other. So where a
  register gives up a cell that closures hold still, the VM looks at
  whether anything but the cell leads to them, and empties it where
  nothing does (`src/holds.rs`,
  [decision 0027](decisions/0027-a-function-kept-by-itself-goes-with-its-call.md)).
- **`forprep A, sBx` / `forloop A, sBx`** run `for i in a..b`. The window
  is `R(A)` start (then the running value), `R(A+1)` limit, `R(A+2)`
  step, `R(A+3)` the item. `forprep` checks the bounds as `a..b` does
  (`E403` when they are not ints, `E512` past 10,000,000 turns; a step
  other than 1 counts its turns the same way, and a step that is 0 or
  not an int is an internal error), jumps to `pc + 1 + sBx` when there
  is no turn, and otherwise sets `R(A+3)` to the start. `forloop` steps
  the running value and, while it is before the limit (above it for a
  negative step), sets `R(A+3)` and jumps to `pc + 1 + sBx`. A write to
  `R(A+3)` in the body does not move the loop.
- **`iterprep A` / `iternext A, sBx`** run `for x in v`. `iterprep`
  takes the interpreter's snapshot of `R(A)` (a list's items, a map's
  keys in order, a string's characters; `E405` for anything else) into
  `R(A+1)` and sets `R(A+2)` to 0. `iternext` puts the next item in
  `R(A+3)`, or jumps to `pc + 1 + sBx` when there is none. A change to
  the collection during the loop does not change what it visits.
  `R(A+1)` is for `iternext` alone: in a loop in which nothing writes to
  that list it holds the list itself, and no snapshot (decision 0039).
  The loop instructions write `R(A+3)` as a plain register: a cell
  there stays with the closures that captured it.
- **Data.** `getfield`, `getindex`, `setfield`, `setindex`, `insertmap`
  and `callm` are the interpreter's own access, store and method call,
  with its errors (`E504`, `E505`, `E404`, `E405`, the type errors and
  their hints) at the instruction's position. `getfield` is `.name`, and
  `?.name` where the `nop` after it says so ([below](#how-the-vm-reads-it)).
  `insertmap` takes a key as a map literal does (a string,
  or an int as its digits). `getfield` and `setfield` keep, per site,
  the position their key last had in the map, as the tree-walker keeps
  one per field expression; the position is only a guess, checked
  against the key at it.
- **`callm A, K, C`** calls method `K[B]` on `R(A)` with the arguments
  `R(A+1..A+C+1)`: the registers `R(A..A+C+1)` are the receiver and then
  the arguments, the layout a method takes, and a builtin method gets
  them in place: no vector is built for them on the VM, nor in the
  tree-walker for up to three arguments. A vector is still built in the
  tree-walker for more than three arguments and for the pipe form, and on
  both engines when a map holds a function under the method's name or the
  receiver is a module (the arguments are copied into the call of that
  function). A method is found by its name with a `match` per
  receiver type, never by scanning a table, and each `callm` site keeps
  the receiver type and the method it found last. When the next call's
  receiver is of that type, the method is called without its name being
  looked at; when it is not, the method is found again and the site
  keeps the new one. A map receiver that holds a function under the
  method's name calls that function, checked on every call, cache or
  not; a module receiver calls its member. Errors (`E404` and its hint,
  the arity message without the receiver, the method's own) are the
  interpreter's, at the instruction.
- **The list forms** (`callm.l`, `callb.l`, `interp.l`, `listof`,
  `mapof`) do what their window forms do, on operands read where they
  lie, and raise what those raise, at the instruction's position, with
  the same steps counted (they count none of their own). Every operand
  is read, in the list's order, and then `R(A)` is written, through its
  cell when it carries one.
  - One operand is handed to a builtin or a method as it lies (a slice
    of the one register or constant). Two or more that a builtin needs
    side by side are copied for the call, not into registers: on the
    general path into an array of the call's own for up to four and a
    vector past that, in the fast loop's second tier into a vector (a
    lowering writes no such call, below). `interp.l` reads each part in
    place, as `interp` does; `listof` copies each operand into the list
    it makes.
  - `callm.l` keeps `callm`'s rules: the site's cache of the receiver's
    type and method, a map that holds a function under the method's
    name (called instead, on every call), a module's member. Its site
    also keeps the shape of the last map receiver that had no key of the
    method's name: a shape says which keys a map has, so a map of that
    shape is not looked through again.
  - `mapof` makes its map at its size and puts each key by name. The
    first map a site makes asks the tree of shapes for each key; the
    site keeps the shape that map then has, and every later map of the
    literal (the same keys in the same order) takes it with no tree
    asked. A literal whose keys make no shape leaves the site empty.
  - In a function with cells, a list form whose list (or whose `R(A)`)
    names a register a `cellnew` names is the general path's, as any
    instruction that names one is: each operand is read through its
    cell.
  - A lowering uses `interp.l`, `listof` and `mapof` wherever a list
    holds the operands, and `callm.l` and `callb.l` for a call with one
    operand (a method on its receiver alone, a builtin of one argument),
    with the answer in the register of the slot it is stored into. A
    call of two or more operands keeps its window: a builtin takes its
    arguments side by side, a window has them so already, and counted on
    this VM standing two operands side by side for a list form costs
    more than the two moves into a window do.
- **`exhale A, B`** writes `R(A..A+B)` through the interpreter's writer
  (a space between values, a newline after, `E513` when the reader has
  gone), and `interp A, B, C` joins `R(B..B+C+1)` as string
  interpolation shows each part. `interp` reads its parts in place. Where
  each is a string, an int, a bool or null, the string's block is made as
  long as they are together, and each part is written once, where it
  stays. Any other part's length is known when it's written: then all go
  into one buffer, and the string is made from that with one copy. Either
  way it's one allocation. Each value is shown when the instruction runs, after every part was evaluated; the tree-walker
  shows each value as soon as it is evaluated, so a lowering whose
  later parts can change an earlier part's list or map turns each part
  to text first (a one-part `interp`).
- **`loadg A, Bx`** puts in `R(A)` the value the interpreter's prelude
  holds under the name `K[Bx]`: the same builtin, module or `args` list a
  tree-walked script gets when it names it (`roll f = len`, `stick p =
  path`, `args`). It reads the prelude itself, so a script's own global
  of the same name does not hide it: the lowering uses `loadg` only for
  a name that resolves to the prelude. `args` before the script's
  arguments are set is the interpreter's `E501`.
- **The fast loop.** A frame runs in a loop that reads and writes
  registers directly. The registers a function's `cellnew`s name are the
  only ones of its frame that can carry a cell; the loop stops at every
  instruction that names one of them, as an operand or in its window,
  and the general path runs it through the cell. So a function with a
  cell pays for it where the cell is used, and its other instructions
  are the ones of any function, beside native code as without it. The
  loop runs the moves, constants, arithmetic and compares on numbers,
  jumps, `steps`, `forloop`, `iternext` (whatever the loop walks:
  `iterprep` leaves a list of what there is to visit, and the next item
  is copied from it into the loop's variable), `getup`/`cellget`, reads
  of a list item, a map key or a field, stores into a list item or a
  field, and, in a second tier, what starts a loop (`forprep` on three
  ints, and `iterprep` over a list, a map or a string, which writes its
  snapshot over the one the loop's last run left in `R(A+1)` when
  nothing else holds that list, and makes none where the loop walks the
  list itself), `newlist`,
  `appendlist`, `newmap`, `insertmap` with a string key, `setindex` on a
  map with a string key, `interp`, `interp.l`, `listof`, `mapof`, `add`
  of two strings or of two lists, and `callb`, `callm`, `callb.l` and
  `callm.l` of a builtin that cannot call a script function (every builtin
  except `map`, `filter`, `reduce`, `each`, `any`, `all`, `find`,
  `sort_by`, `light`, `pass.issue` and `pass.memo`; for `callm` and
  `callm.l`, only when the site's method fits the receiver's type; for
  `callb.l`, only with a count of arguments the builtin takes and while
  no pass is recording; a `callm` or `callm.l` on a map asks the map for
  a function under the method's name unless its site has met the map's
  shape with no such key). The five list forms are no cases of the first
  tier's dispatch, nor of the second's as it was: the second tier hands
  them on to a function for each. A register a list names is read with a
  check, since a one-word list form can name a register past 255 and the
  loop's 512 registers. Anything else, or an
  uncommon case of these (a wrong type, a register held by another
  borrow, an arity error), the loop does not run: it changes nothing and
  leaves the instruction to the general path, which runs it from the
  start with its error. A builtin's own error raised in the loop is
  raised as the general path raises it, at the call, with the frame's pc
  on the call for the tries. A builtin that can call a script function
  always takes the general path: the fast loop's Rust frame is never on
  the stack while the VM runs again inside a call.

  The loop reads each one-word instruction as the word the file holds:
  the opcode and three operand bytes, four bytes in all, where the
  decoded record the verifier and the general path use is thirty-two.
  A two-word (`wide`) instruction has no such word, and is run from its
  decoded form. An arithmetic or comparison instruction stores its
  result's kind and payload straight into the register.

  The loop takes the frame's registers once, not at every instruction:
  a run's machine keeps 512 registers in the stack from the running
  frame's base, which a one-word instruction's register numbers (a byte
  each; `forloop` reaches `A+3`) index with no check, since the verifier
  has proved every register number below the function's `reg_count`. A
  two-word (`wide`) instruction, and every instruction of a machine made
  for fewer than 16 calls (which would not earn back filling the 512),
  reads the registers with a check. Each arithmetic and comparison opcode handles two ints,
  two floats, and an int with a float (which `interp::ops` computes as
  two floats) where it is matched, `/` of two ints included; overflow, a
  zero divisor, a NaN in an ordering and any other type take the
  general path. A register that held a null, a bool, an int or a float
  is overwritten without the call that drops a value.

  **A call and a return beside the loop.** `call` and `ret` are not
  instructions the loop runs, but they do not need the general path
  either when nothing about them is out of the ordinary. A `call` from
  a frame in the fast loop switches frames there when `R(A)` holds a
  function of the module that is loaded, takes the call's `B` arguments
  and has no native entry, the depth has room for one more call and the
  stack already holds the callee's registers. A `ret` does when its
  frame has no burn to close and returns to a frame whose function has
  no `cellnew` either. A `callf` switches frames there when the function
  it names is loaded and has no native entry, the depth has room and the
  stack already holds the callee's registers: it reads no register to
  find that out. The loop then goes on in the frame on top, when
  that frame is the loop's to run. Any other call or return (a wrong
  count of arguments, the depth at its limit, a stack that has to grow,
  the run's first frame, a caller with cells, a frame native code is
  waiting on) is left unchanged for the general path, which makes it or
  raises its error where it always did.
- **Shapes.** A map carries a shape beside its entries: a number that
  every map has which got the same keys in the same order, by a literal
  (`{x: 1, y: 2}`) or by fields assigned by name one at a time. Maps of
  one shape have the same keys in the same places. A `getfield` or a
  `setfield` keeps, for its pc, the shape of the last map it found its
  field in, the field's place there and how far its value lies from the
  map's first; the next map of that shape is read at that place, with no
  hash and no key compared, by native code as by the VM. A map of
  another shape, or of none, is looked up as before, by the key's last
  place and then by the key itself: a map of up to 32 keys keeps its
  entries in one row, which is walked with a compare of each key, and a
  larger one in a table asked by the key's hash (so does one that
  takes a key of more than 24 bytes past its eighth entry). A map with
  a shape is always a row. A key is the string the script holds, shared
  with the map and never copied. An `insertmap` whose key is the
  constant the `loadk` before it loaded (a literal's key) keeps the
  shape the map had and the one the key made of it, so the next map
  the literal makes takes its shapes without asking for them. A
  `setfield` whose key a map has not got adds it at the end, and keeps
  the shape the map has then. A shape says which one it came of and by
  which key. So the next map that is the kept one without its last key,
  as the maps of one constructor are, gets key and shape with no key
  compared and nobody asked.

  A key the script writes makes a shape. A key it computes (`m[k] = v`)
  follows the shapes there are and makes none. A map the runtime makes of
  data is a record too, as far as anybody treats it as one: the rows that
  `csv.parse` puts under a header and the objects that `json.parse` finds
  after one another in a list have their shape from the start, and any
  other map of data gets it the first time the script names a field of
  it, on the general path, once. Data makes at most 4,096 shapes, none
  for a key of more than 64 bytes, and no more than half of the ones that
  may follow another. So the number of shapes is bounded whatever a
  script reads. A map of more than 32 keys has no shape (nor
  has one written with room for more, or kept in a table), a key
  taken out leaves none, and a run makes at most 65,536. A shape
  changes nothing a script can see: the entries, their order, what
  prints and what compares equal are what they were.
- **Errors and handlers.** Each frame keeps the tries it has opened and
  not left, innermost last. `try.enter H` opens handler `H` in its body
  and records the frame's loop nesting; opening `H` again (a loop around
  the try) first closes `H` and everything opened inside it. A handler
  has a catch when `handler_pc != finally_pc` (`try { } finally { }`
  sets both to the finally), a finally when `finally_pc` is not the
  sentinel, and a binding when `catch_reg` is not.

  An error raised at a pc (by an instruction, a builtin, a callee or a
  builtin's callback; in each caller, at the pc of its call) is offered
  to the frame's open tries, innermost first:

  - a try in its **body** takes it only when the pc is inside its
    `[pc_start, pc_end)`; one whose range does not hold the pc was left
    without `try.leave` and is closed. With a catch, and unless `exit()`
    was asked for, the error becomes the value an `ashtray` binding
    reads (the interpreter's: `message`, `kind`, `line`, a `cough`
    map's own fields, `value`), written to `catch_reg` as a plain
    register, and the run goes on at `handler_pc`. Otherwise, with a
    finally, the run goes on at `finally_pc` with the error pending.
    Otherwise the try is closed and the next one is asked;
  - a try in its **catch** sends the error to its finally, pending, or is
    closed when it has none. The catch's code may lie anywhere: it is
    the code the run reaches from `handler_pc`;
  - a try in its **finally** is closed: the finally's own error replaces
    the pending one.

  When no try in the frame takes it, the frame is left and its caller
  is asked; past the VM's entry the error is the run's. Every move to
  `handler_pc` or `finally_pc` sets the frame's loop nesting back to
  the try's, as the tree-walker leaves each loop on its way out, so the
  step budget's wording in a handler is the tree-walker's. The finally
  takes the pending `cough` payload aside and gives it back when it
  ends, as the tree-walker does.

  `try.leave 0` leaves the innermost open try. From its body or its
  catch, with a finally: the finally runs, and when it ends the run goes
  on after this `try.leave`; without one, the try is closed and the run
  goes on. At the end of a finally: the try is closed and what was
  pending goes on: the pc after the `try.leave` that entered it, or the
  error, raised again unchanged (code, message, position). `try.leave 1`
  closes the innermost try and drops what it had pending, for a
  finally's own way out.

  A lowering writes a `try` as `try.enter H`, the body (the handler's
  range, which takes in the body's `try.leave 0`), a jump past the rest,
  the catch (ending `try.leave 0` and a jump past the finally), and the
  finally (ending `try.leave 0`); the catch and the finally lie outside
  the range. `break`, `continue` and `snuff` out of a try are one
  `try.leave 0` per try they cross, innermost first, then the jump or
  the `ret` (with the snuffed value already in a register the finally
  does not write). Out of a finally they are `try.leave 1` for that
  try, then the same. A captured binding takes `cellnew catch_reg` at
  `handler_pc`. A `ret` or a tail call closes the frame's tries without
  running anything, so a lowering does not tail-call inside a try.

  A lowering may as well write a finally out: at each end of the body and
  the catch, and at each `break`, `continue` and `snuff` that crosses the
  try, a `try.leave 1` and a copy of the finally's code behind it, which is
  in none of the try's loops. Then only an error comes into the finally, and
  the `try.leave 0` at its end always raises that again. cig's own does so
  where the copies stay small (decision 0038).

  **Tries that need no record.** Where an error was raised mostly says all
  that a record of the open tries would. A function is *quiet* where, on
  every way through it, each instruction is reached with the same tries open
  and each `try.enter` in as many loops; no `try.leave 0` leads from a body
  or a catch into a finally; no burn is opened in a try, and no `pack` stands
  in one; each handler is opened by one `try.enter`; and a try's body is
  inside its range for as long as it is open, and that range inside the one
  of the body around it. Then `try.enter` and `try.leave` do nothing, and an
  error goes to the handler that a table gives for its pc, which is the one
  the rules above lead to. Only an error that comes into a finally leaves a
  record, and the `try.leave` at the finally's end, or at a way out of it,
  finds that; an error that lands further out drops the records of the
  finallys it comes out of. `cig_bytecode::Quiet::of` decides it and makes
  the table, for the VM when it loads the function and for a compiler that
  leaves the two instructions out of its machine code: the two always agree.
  Every function a lowering writes with no burn in a try, and with each
  finally written out, is quiet. Any other runs by its records, as above.
- **`throw A`** is `cough R(A)`: a map's `message` (or the map shown) is
  the message, any other value is shown, and the value is the payload
  the catch reads.
- **Positions through calls and handlers.** An error keeps the
  position it was raised at, through every frame it leaves, a catch it
  passes, a finally that raises it again, a builtin's callback and a
  call into or out of the tree-walker. The tree-walker prints no frame
  list, only that position, so the VM adds none.
- **Burns.** A burn opens and closes through the interpreter's one burn
  entry (`Interp::burn_open`, `compensate_open`, `compensate_close`,
  `burn_close`, `record_compensation`), the functions the tree-walker's
  `burn { }` calls, in its order. A lowering writes
  `burn (s, "deploy") { body } unburn { comp }` as: `newmap R(s)`,
  `burn.enter 0, Rg` (the region labeled `"deploy"`; its row is the burn
  statement's position, where recording the compensation fails),
  `comp.enter s, K[source], K["s"]` (its row is the `unburn` block's
  position: its line is the one the journal records), the body,
  `comp.leave`, `burn.leave`. `K[source]` is the text between the
  `unburn` block's braces, as the parser slices it. A burn without
  `unburn { }`, or an unlit one (`burn.enter 1, Rg`), has no `comp.*`;
  in an unlit burn they do nothing, as the tree-walker records no
  compensation for one. The burn's region row runs from `burn.enter` to
  the pc after the body's last instruction.

  A **computed label**, `burn (s, name) { }`, is a region of label kind
  `2`: the lowering evaluates the label into a register before
  `newmap R(s)` (the tree-walker reads it before the state map is made,
  in the enclosing scope), then writes `burn.enter 0, Rg` and, right
  after it, a `nop` whose row is the label expression's position.
  `burn.enter` reads the register when it runs, each time (a burn in a
  loop takes each turn's label): a string is the label in the journal's
  compensation and the plan; anything else is the tree-walker's own
  error, `a burn's label is a string, got <type>` with its hint
  (`crate::interp::eval::burn_label`, the one function both engines
  call), at the `nop`'s row, else at `burn.enter`'s own, and the burn is
  not entered.

  Each frame keeps the burns it opened, innermost last; an open try
  keeps how many were open at its `try.enter`. Leaving a burn closes it:
  the compensation stops covering, the depths go down, and, when the
  block completed, its compensation is recorded with its state map as it
  is then. `burn.leave` closes the innermost burn as completed, and so do
  a `try.leave` (every burn opened inside the try, before its finally),
  a `ret` and a tail call (every burn of the frame), as `snuff`, `break`
  and `continue` leave them in the tree-walker. An error closes every
  burn opened inside the try that takes it, before its catch or finally
  runs, and every burn of a frame it leaves, innermost first: completed
  only when `exit()` was asked for, as in the tree-walker. An error
  recording a compensation replaces the one going on, at the burn's
  position. A lowering writes `comp.leave` and `burn.leave` on every
  other way out of a burn (a `jmp` out of it, after them), and does not
  tail-call inside one. It writes no instruction that no run reaches: a
  `break` out of a burn is `comp.leave`, `burn.leave`, `jmp` (two burns:
  both pairs, innermost first, then one `jmp`) with nothing after the
  jump, and a body that ends in a terminator (`break`, `continue`,
  `snuff`, `cough`) ends its row there, with no `comp.leave` or
  `burn.leave` after it.
- **`burn.op A, K, packed`** calls the builtin `K[B]` with
  `R(A+1..A+1+n)` through the interpreter's own builtin call, so the
  kernel gets the op the builtin builds (`Interp::effect`), with its plan,
  dry run, journal line and errors; the result is `R(A)`. The kinds, by
  index: `write` (`fs.write_text`, `json.save`, `csv.write`), `append`
  (`fs.append_text`), `delete` (`fs.rm`), `move` (`fs.mv`), `copy`
  (`fs.cp`), `mkdir` (`fs.mkdir`), `proc` (`proc.run`, `.text`,
  `.lines`, `.json`, `.csv`, `.kv`, `.pipe`, `.shell`), `env_set`,
  `env_unset`, `layer_apply` (`proc.apply_layer`) and `layer_discard`
  (`proc.discard_layer`). Kinds are only appended.
- **`pack A, B`** declares the pack from the roots `R(A..A+B)`, each
  checked as `pack { }` checks it (a string, not empty: `E755`), then
  the kernel's `set_pack` (its errors at the instruction). Root `i`'s
  error takes the line row of the `i`-th `nop` right after `pack`, when
  the run of `nop`s reaches it; else the instruction's own. The
  checker's `E753`s hold at run time too, in its words: a `pack` outside
  the top level or inside a burn or a try, a second `pack`, and a `pack`
  after anything was journaled or planned. The roots are evaluated
  before `pack` runs; the tree-walker checks each as soon as it is
  evaluated, so a lowering whose later roots have effects keeps that in
  mind.
- **`getindex A, B, C`** may be followed by one `nop`, whose row is the
  index's position: a wrong index type for the object (a list or a string
  and not an int, a map and not a string) is raised there, and every other
  error at the instruction's own. **`setindex A, B, C`** may be followed by
  two: a wrong index type for a list or a map is raised at the first, an
  object that is neither a list nor a map at the second, and every other
  error at the instruction's own; without them everything is at the
  instruction's. The run goes on past them. **A `getindex` with two is the
  read of a compound store** (`xs[i] += v`): it fails as the store would, at
  the positions the store's two would give, and a string is no object of
  it. A key that is missing is `E505` with no hint, as for every `getindex`.
- **`getfield A, B, C`** with no `nop` after it is `o.name`, and raises when
  there is nothing to read. One `nop` says what else the read is for:
  - `A = 0`: a compound store (`o.name += v`). An object that is no map is
    the store's error (``cannot set `.name` on int``) at the `nop`'s row, and
    a missing key is `E505` at the instruction's with no hint.
  - `A = 1`: `o?.name`. Null, and a map without the key, give null; every
    other object raises what `o.name` raises.
  - Any other `A` stops with an internal error, once a read finds nothing.

  A field that is there is read the same way under each, so native code and
  the VM's fast path need not look at the `nop`.
- **`chain.make A, B`** builds the chain `chain name { steps }` declares:
  `R(A+1)` is its name (a string), then a pair per step, the step's label
  (its name in the source for an identifier or a member, else null) and
  the step's value, so `B = 1 + 2n`. Each step is checked and labeled as
  the tree-walker does it; step `i`'s error takes the `i`-th trailing
  `nop`'s row, as `pack`'s roots do. `light` and a stick used as a step
  run on the interpreter's chain runner, which calls a compiled step
  through `call_compiled`.
  `C` is `1` for a `chain` statement of the script's top level (directly
  in the top-level block, not in an `if`, a loop, a `try`, a `burn` or a
  pull) and `0` for every other: with `1` the VM also declares the chain
  in the interpreter's globals, as the tree-walker's `chain` does, and a
  name already there is the tree-walker's `E306`. `C = 1` outside the
  top level's own frame, or `C` above `1`, stops with an internal error.
- **The top level's names.** The top level's only normal end returns a
  map of every name a top-level statement declares (`stick`, `roll`,
  `pull`, `chain`, ... in the order they are declared), each with its
  value at the end: `newmap R, n`, then `loadk K, "<name>"` and
  `insertmap R, K, <its register>` per name, then `ret R`. A program's
  run declares each in the interpreter's globals (a name already there,
  a top-level chain, keeps its value), so after the run they hold what
  the tree-walker's hold and `--light <name>` answers the same: a chain
  is lit, another value is `` `<name>` is a <type>, not a chain ``, and a
  name the top level does not declare is `E804`. A top level that
  returns anything else declares nothing. Since a top-level `snuff` is
  a check error (`E304`), the top level's return value has no other use.
  After `exit()` the map is not returned: top-level chains declared
  before it are still in the globals, other names are not.
- `vm::NOT_BUILT` is empty: every instruction of this format runs. An
  opcode a later format adds stops with an internal error that names it
  until the VM runs it.

## Versioning

The format version lives in the file's header, and a program's section
table carries it as the `bytecode` section's version.

- The field increments on any change to the layout or to what a field
  means.
- A reader opens exactly its own version and refuses every other with
  `BadVersion`, surfaced as `E1050`. A program only runs on the cig that
  wrote it, so a reader keeps no code for an earlier version.
- **A cig binary says in its own bytes which version it reads**
  (`cig-runtime-bytecode=3` between two zero bytes, beside the stages of
  program it runs; one that says nothing is 1.26.0 or older and reads 2).
  cigcompile asks it before it builds: the version of cig does not tell,
  since a cig built from the source after a release has the release's
  version until the next one.
- Version 1 (each function nested inside its parent, its tables
  count-prefixed, its strings inline and its line rows as five `u32` each)
  was never carried by a release; this reader refuses it.
- Version 2 (a directory entry of 80 bytes, no table of callees, no
  `callf`) is what cig 1.22.0 to 1.26.0 carry; this reader refuses it.
  Nothing a cig keeps of a script outlives the change: a kept module is
  keyed by the build that lowered it, and an entry of the native cache
  names the bytecode's version and the lowering's (3 with that format),
  so what an earlier build kept is made again, not read.
- Version 3 changed once before any release carried it: the table of
  operand lists and the five list forms came into it (a directory entry
  of 92 bytes, 84 before; two tables after `callees` in a body) with no
  new number. No cig that wrote the earlier bytes was released, and what
  a cig keeps of a script is keyed by the lowering's version, which went
  up (5), so nothing kept is read as the other layout. What a `nop` says
  after a `getfield`, and a second one after a `getindex`, came into it the
  same way (the lowering's version is 6 since).
- **The format is not final until a release carries it.** Version 3 may
  still change before one does.

## What is fixed, what the VM decides

**Fixed** (next packages rely on these):

- the header layout and the integrity hash;
- the instruction word is 4 bytes, little-endian, bit layout
  `op/A/B/C` or `op/A/Bx`;
- the opcode table, including the discriminants, in `src/opcode.rs`;
- the module layout (header, head, directory in pre-order, bodies,
  string pool, line region), each function with its own constants,
  callees, lists, children, regions, handlers, instrs, span_base, lines
  and region_rows, so an operand index never crosses a function;
- every verifier rule named above;
- one decoder (`crate::instr::decode`): no instruction is ever
  decoded any other way.

**Decided by the VM, outside this crate:**

- the step-budget counter's exact encoding (this crate declares the
  `STEPS` instruction and its position rules; the VM owns the
  counter);
- inline-cache slots on `GETFIELD`/`SETFIELD` and `CALLM`;
- the builtin catalogue (bound of `callb`'s index) and the burn-op
  catalogue (`vm::BURN_OP_KINDS`, the bound of `burn.op`'s kind, and
  `vm::burn_op_kind`, the builtins of each kind);
- the interpretation of `BURN.OP` kinds (`src/opcode.rs` enforces
  only the packed shape);
- the exact semantics of `TAILCALL` (when it may replace a `CALL`).
