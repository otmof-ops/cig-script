# cig-native

What a cig program and the compiler that built it agree on about native
code: the `native` section's layout, the context native code shares with
the VM, and the loader that maps a section's code from the program's own
file and calls it.

A program built at stage `c` is a stage `b` program (its script as
bytecode, run by the VM) with one more section, `native`. Interface 2
of this crate adds **bodies** beside the entries of interface 1: a
body is one function's native code, run on the frame the VM pushed,
and the bytecode goes on wherever it stops. Each body may be entered
at any of its resume points, and the VM runs the bytecode when no body
applies. The design is cig-compile's decisions
[0005](https://github.com/otmof-ops/cig-compile/blob/main/docs/decisions/0005-what-goes-native-first.md),
[0006](https://github.com/otmof-ops/cig-compile/blob/main/docs/decisions/0006-native-code-in-a-program.md),
[0007](https://github.com/otmof-ops/cig-compile/blob/main/docs/decisions/0007-where-the-pieces-live.md)
and
[0008](https://github.com/otmof-ops/cig-compile/blob/main/docs/decisions/0008-native-code-on-the-vms-frame.md).

The compiler writes a section with this crate and the runtime reads it
with this crate, so the two cannot disagree about a byte. It depends on
`libc`, on 64-bit Linux, macOS and FreeBSD, and on nothing else.

A script that is not built into a program can have native code too:
`cig cherry warm` keeps the bodies of its planned loops in the tin, one
signed entry for each bytecode module, and a later `cig run` loads
them. This crate holds that entry's layout ([below](#an-entry-of-the-tins-native-cache))
and the sealed memory file its code is mapped from
([the loader](#the-loader-and-who-answers-for-what)). The keys and the
MACs are `cig`'s.

## The layout (version 4)

A section's body, every integer little-endian:

```text
code           the machine code, from the body's first byte
zero padding   to a multiple of 8
entry table    count x 24 bytes
site table     count x 24 bytes
body table     count x 24 bytes:  func u32, offset u32, and the first and the
               count, u32 each, of its resume points and of its calls
call table     count x 16 bytes:  within u32, pc u32, func u32, zero u32
resume table   count x 4 bytes:   pc u32
zero padding   to a multiple of 8
footer         80 bytes, at the body's end
```

**The footer**

| offset | size | field |
|---:|---:|---|
| 0 | 8 | magic, ASCII `CIGNATV1` |
| 8 | 4 | format version: `4` |
| 12 | 4 | architecture: `1` x86-64, `2` aarch64 |
| 16 | 4 | interface version: `23` (the context, the entry convention, the body signature, the helpers' table, a register's size) |
| 20 | 4 | code length |
| 24 | 4 | entry count |
| 28 | 4 | site count |
| 32 | 32 | the BLAKE3 in the header of the bytecode module the code was compiled from |
| 64 | 4 | body count |
| 68 | 4 | resume count |
| 72 | 4 | rule: `0` none, `1` loops, `2` every |
| 76 | 4 | call count |

**An entry:** one function compiled for one row of argument types.

| offset | size | field |
|---:|---:|---|
| 0 | 4 | the function's index in the module |
| 4 | 4 | the offset of its entry in the code |
| 8 | 1 | argument count, at most 8 |
| 9 | 1 | result type |
| 10 | 2 | zero |
| 12 | 8 | argument types, the unused ones zero |
| 20 | 4 | zero |

A type is `0` null, `1` bool, `2` int, `3` float. Entries are sorted by
function index and then by argument types, no two alike; every entry of
one function has the same argument count, and a function has at most 16. An entry's offset is inside
the code, and where instructions have one size (aarch64: 4 bytes) it and
the code's length are multiples of it.

**A site:** a place native code can leave from.

| offset | size | field |
|---:|---:|---|
| 0 | 4 | where the instruction starts in the source |
| 4 | 4 | where it ends |
| 8 | 4 | its line |
| 12 | 4 | its column |
| 16 | 1 | kind: why code leaves there |
| 17 | 1 | operator |
| 18 | 1 | the left operand's type |
| 19 | 1 | the right operand's type |
| 20 | 1 | flags: bit 0, the place is inside a loop of its function |
| 21 | 3 | zero |

A site says only what its kind uses, and every other field is zero:

| kind | when | operator | left | right |
|---|---|---|---|---|
| `1` operator | `+ - *` overflowed | `0` `1` `2` | int | int |
| | `%` by zero | `4` | int | int |
| | `/` by zero, or a NaN in `< <= > >=` | `3`, `7` to `10` | int or float | int or float, not both ints |
| `2` negate | unary `-` overflowed | 0 | int | null |
| `3` range | a range wider than the limit | 0 | int | int |
| `4` budget | the step budget is spent | 0 | null | null |
| `5` depth | the call depth is reached | 0 | null | null |

**A body** is strictly ascending by function; its offset is inside the
code and on an instruction boundary; it has at least one resume point,
and its resume points are strictly ascending; and the `first`/`count`
pairs of all bodies run back-to-back over the resume table, covering
it exactly. A body for the top level (`func` 0) is taken; an entry for
the top level is not. A section may have no entry, no site and no body.

**A call in place** is a row of the body that has it: machine code of the
function it calls is where the call was, and no frame is made for it.

| offset | size | field |
|---:|---:|---|
| 0 | 4 | `within`: the call it is inside of, by its place among the body's calls counted from 1; 0 in the body's own function |
| 4 | 4 | `pc`: the `callf`, the `call` or the `callm` in that function |
| 8 | 4 | `func`: the function it calls, by its index in the module |
| 12 | 4 | zero |

A row is inside of a call that comes before it or of none, and the
`first`/`count` pairs of all bodies cover the table as those of the resume
points do. That there is such a call at that pc, and that a frame of the
function is its registers and nothing beside them, is `cig`'s to check: only
the module knows.

**At a `callm` it is a builtin that calls.** The row says that the body has the walk of a
list's `map` or `filter` in place, and the function that the builtin would call for each item.
Where a `closure` stands in front of the call, with nothing but other `mov`s between them, it's
the one that this makes, and the body makes no value of it. Else it's one that the call's
argument may be: the body has asked whether it is, and the register keeps it.

The walk has four registers of its own, behind all those of the function that has the
`callm`, and the called function's own begin behind those (`layout::WALK_LIST` and what
follows it): the list that is walked, as it was when the walk began; which item comes next;
the item that is in hand; and the list that is made, whose one holder this is. A body stops
in such a walk only inside of the function. The runtime makes a frame of that then, as of any
call in place, with the function that the register has or a value that it makes now, from the
registers around. When the function returns, the builtin goes on: what it gave goes where
`map` or `filter` puts it, the rest of the items get their calls, and the four registers are
empty.

**A function that nobody has made** has rows too, behind those of all calls. In
`each(xs, pack(x) { total += x })` a body may have the call of `each` in place, and in there the
one of the function that it's handed. Nobody needs a value of that function then, so the body
makes none, and null lies in the register of the argument. There is a row for each register that
would have it:

| offset | size | field |
|---:|---:|---|
| 0 | 4 | `within`: the call that has the register, with the top bit set (`Placed::LATE`) |
| 4 | 4 | `pc`: what puts the function there, in the function around that call: the `closure`, or a `mov` from another such register |
| 8 | 4 | `func`: the function, by its index in the module |
| 12 | 4 | zero |

The runtime makes the function wherever the body stops, from the registers around, as the
`closure` would have. It lies in each of these registers where the bytecode has it at that point:
from behind the instruction that puts it there up to the call. That's so in the frames of the
calls that the body stops in, and in the body's own function as well: in front of a call it may
have to let go of something, and stop right there. When the body goes on by itself inside of a
call, the registers have null again. `cig` checks each row against the bytecode, as it does those
of the calls.

**A variable that only such functions share** needs no cell. A row with `within` = `Placed::LATE`,
the pc of its `cellnew`, and the body's own function says that the body has it in the register by
itself. The runtime takes the value out of the cell in front of an entry, and where the body stops
it makes a cell for it again, before any frame or function.

**There is one encoding of a section.** The writer and the reader apply
the same rules. What `Section::to_bytes` writes, `Section::parse` reads
back equal; what `parse` takes, `to_bytes` writes back as the same
bytes. A body is hostile data to the reader: it never panics, never
reads out of bounds and allocates nothing the body's own length does not
bound.

## An entry of the tin's native cache

One file for each bytecode module (`src/cache.rs`): a header, one row
for each body, and then a section of bodies exactly as
`Section::to_bytes` wrote it. Every integer is little-endian. The
section inside keeps its own magic, version and interface: this is
another format around it, with its own magic and its own number.

| offset | size | field |
|---:|---:|---|
| 0 | 8 | magic, ASCII `CIGNCAC1` |
| 8 | 4 | format: `4` |
| 12 | 4 | `interface`: the code's interface version |
| 16 | 4 | `arch`: `1` x86-64, `2` aarch64 |
| 20 | 4 | `rows`: how many bodies, from 1 to 16,384 (each one a run uses is a mapping of its own, and this is a quarter of what a process may hold where Linux's `vm.max_map_count` was never raised) |
| 24 | 4 | `bytecode`: the version of the bytecode format the module is in |
| 28 | 4 | `lower_version`: the lowering's version |
| 32 | 4 | `lower_level`: the lowering's level |
| 36 | 4 | `section`: the format version of the section inside |
| 40 | 32 | `module`: the BLAKE3 in the bytecode module's header |
| 72 | 32 | `name`: the entry's own name in the cache |
| 104 | 8 | `section_len`: at most 64 MiB |
| 112 | 32 | `built_for`: the version of cig the code was made for |
| 144 | 64 | `generator`: what made the code |
| 208 | 32 | `profile`: the BLAKE3 of the profile the code was compiled from; 32 zeros for none |
| 240 | 32 | `maker`: a BLAKE3 that says which compiler made the code, computed by `cig` |
| 272 | 32 | `mac`: the header's MAC |
| 304 | 48 x `rows` | a row for the typed entries' code, where there is any, and one a body |
| 304 + 48 x `rows` | `section_len` | the section |

**A row:**

| offset | size | field |
|---:|---:|---|
| 0 | 4 | `func`: the function's index in the module |
| 4 | 4 | `offset`: where the body's code starts in the section's code |
| 8 | 4 | `len`: how long it is |
| 12 | 4 | `tried`: `1` for the one body that is there to be tried, `0` for every other row |
| 16 | 32 | `mac`: the body's MAC |

`built_for` and `generator` are UTF-8 text of at least one byte, with
no control character (U+0000 to U+001F, U+007F to U+009F), padded with
zeros to their field. A text that does not fit is refused, never cut.

`profile` is the hash of the profile's bytes as `cig` handed them to
the compiler (`src/profile.rs`'s canonical bytes). It is recorded and
held to nothing: any 32 bytes are a header's, and a reader compares
them with nothing. `maker` came with format 3, and `profile` with format 2.
An entry of an earlier format is refused by its format number, before
anything else of it is read.

`tried` came with format 4. A compiler's rule may refuse a function
native code that would be faster, and only a run can tell. An entry may
then hold one body no rule asked for, and its row says so: a run keeps
that function on its bytecode, times it both ways, and leaves its
answer in the kept profile (`cig`'s decision 0023). At most one row has
it, and never the row of the typed entries' code. Any value but `0` and
`1` is refused.

The rows are the section's code end to end (`cache::extents`): the
typed entries first, which call one another and are one unit, then the
bodies in function order, each running to the next one's offset and the
last to the end of the code. So they
cover the code with no gap and no overlap, and each body's bytes can
be checked by themselves.

**What the MACs cover is the layout's; the key is not here.** A row's
MAC covers the entry's name, the row's first twelve bytes
(`cache::row_cover`) and that body's code. The header's MAC covers the
header's first 272 bytes, every row, and the part of the section that
is not code (`cache::tables_part`). So every byte of the file is under
a MAC. `cig` computes and checks them with a key of its own.

**There is one encoding of an entry,** as of a section: `Entry::parse`
of what `Entry::to_bytes` wrote gives the entry back, and `to_bytes`
of what `parse` took gives the same bytes. An entry is hostile data to
the reader: it never panics, never reads out of bounds, and allocates
nothing the entry's own length does not bound; a count past its cap is
refused from the header alone. `parse` refuses a wrong magic or
format, a length that does not add up to the bytes, a reserved byte
that is not zero, a text that is not text, a section `Tables::parse`
refuses, a header that names another machine, module, interface or
section version than its section, and rows that are not its section's
bodies. What it cannot check is what needs the key, and what only a
reader knows: its own versions (`cache::Versions::differs` names the
first that is not the reader's) and the name it looked the entry up
by.

## The context, the entry convention and the body signature

**One calling convention on a processor, whatever the system.** Every
function native code is called by, and every function it calls, is of
it:

| processor | the convention | in Rust |
|---|---|---|
| x86-64 | System V AMD64 | `extern "sysv64"` |
| aarch64 | AAPCS64 | `extern "C"` |

So a section's code is the same bytes on Linux, macOS and Windows, and
only the loader differs by system. cig loads native code on Linux and
macOS (x86-64 and aarch64) and on Windows on x86-64 (`loader::LOADS`),
a compiled program's and an entry's the tin keeps;
`docs/research/loaders.md` in the repository says what each system
takes and what was measured on it, and decision 0024 what was decided
from that.

- **x86-64.** System V's convention is the system's own on Linux and
  macOS, and not on Windows. There too the arguments are in `rdi`,
  `rsi`, `rdx` and `rcx`, no shadow space is given or expected, and
  native code may lose `rsi`, `rdi` and `xmm6` to `xmm15`, which Windows
  has a function keep: the Rust function that calls native code saves
  them. cig is built with no red zone for Windows (`-C no-redzone=yes`,
  `.cargo/config.toml`): Windows promises nothing below the stack
  pointer, and the compiler grants a function those 128 bytes by its
  convention, not by the system.
- **aarch64.** The three systems differ from AAPCS64 in what the
  boundary never uses: native code never names `x18`, which is the
  system's on macOS and Windows, and nothing is passed on the stack,
  where Apple packs arguments.

The crate writes the convention in one place, the macro `native!` in
`src/loader.rs`: `loader::EntryFn` and `loader::BodyFn` are the two
signatures in it, each field of the helpers' table is declared with it,
and `loader::CONVENTION` is its name on the processor of the build. A
function of the boundary written out with another convention does not
build for both processors, and a test reads the sources for one.

An entry has one signature on every target (`loader::EntryFn`):

```rust
// x86-64
unsafe extern "sysv64" fn(ctx: *mut Context, args: *const u64, ret: *mut u64) -> u32
// aarch64
unsafe extern "C" fn(ctx: *mut Context, args: *const u64, ret: *mut u64) -> u32
```

`args` is one 64-bit slot an argument (an int, a float's bits, a bool as
0 or 1, zero for null), `ret` one slot for the result, and the status is
0 or the kind of exit.

A **body** has one signature too (`loader::BodyFn`):

```rust
// x86-64, and "C" on aarch64
unsafe extern "sysv64" fn(
    ctx: *mut Context, at: *mut u8, steps: i64, record: *mut Frame,
    a: u64, b: u64, c: u64, d: u64,
) -> Gave
```

The runtime enters it at a resume point of its function: `at` is the index of
a pc in the body's `resumes`, and there is no `record`. It returns a **stop**: a
`u64` whose low 32 bits are a pc and whose bits 32 and up say what happened. Another
body calls its function: `at` is the address of the function's `R(0)`, `steps` are
left, `record` is the call's, and the words of its first four arguments come behind
that (`layout::ARGUMENTS`).

| bits 32.. | name     | meaning                                                                             |
|---:|---|---|
| 0 | `At`     | the bytecode goes on at this pc. The frame is whole and `steps_left` and `nest` are current |
| 1 | `Raised` | a helper raised while the frame's pc was this one. The host holds the error        |
| 2 | `Defect` | a register was not of its proven type: a defect in the compiler                     |

`Context` is 184 bytes:

| offset | size | field |
|---:|---:|---|
| 0 | 8 | `steps_left`: steps before the budget is spent |
| 8 | 8 | `depth_left`: how deep an entry's own calls may nest |
| 16 | 4 | `site`: on an entry's exit, the site it left from |
| 20 | 4 | `flags`: on an entry's exit, bit 0 when a function on the way out was called from inside a loop. For a body, zero at every entry; a body that leaves on a guess sets bit 1 (`Context::LEFT_ON_A_GUESS`) before it returns `At`, and the runtime counts that leave as a failed guess of the body. A context is not used again after the stop it came back with; the runtime keeps the field as every entry starts it. A body writes no other bit |
| 24 | 8 | `left`: on an entry's exit, the left operand's slot. For a body, `Helpers::list` writes the address of the list's first element |
| 32 | 8 | `right`: on an entry's exit, the right operand's slot. For a body, `Helpers::list` writes how many elements the list has |
| 40 | 8 | `frame`: for a body, the address of the frame's R(0). Register `r` is at `frame + r * 16`, and stays there for as long as the body runs |
| 48 | 8 | `helpers`: for a body, a pointer to the runtime's helper table |
| 56 | 8 | `host`: what the helpers find their host by; native code never reads it |
| 64 | 4 | `free`: nobody's, and zero. Bodies that audit themselves tell each other here where a function's registers are |
| 68 | 4 | `within`: for a body, the call in place it is in when it asks a helper that ends in `_in`, or returns: the call's place among the body's calls counted from 1, and 0 in the body's own function |
| 72 | 8 | `ways`: for a body, the address of a table of 1,024 rows (`layout::WAYS`) with what site cells held before they were written over. A row is 16 bytes: the address of the cell it is of (`layout::WAY_SITE`), and what that cell would hold for the shape in it (`layout::WAY_CELL`). `layout::way_at` chooses one for a cell and a shape. Never null in a body. Only the runtime writes the rows, and it may put another table here when a helper runs |
| 80 | 8 | `functions`: for a body, the address of a row for each function of the program, by its number (`frames::Functions`): where its body is, for a body that calls the function by itself, its typed entry (`layout::FUNCTION_ENTRY`), and where its site cells are (`layout::FUNCTION_SITES`). A site cell is eight bytes, one for each pc of the function's code: what a field instruction at that pc last found in a map that has a shape: the shape in the last four bytes (`layout::FIELD_SHAPE`), how many bytes the field's value lies from the map's first in the two before them (`layout::FIELD_OFFSET`), and in the first two, where the instruction writes the field and it is the shape's last key, the shape before a map got it (`layout::FIELD_FROM`). Zero until the runtime found one there. The cell of a map's literal has the shape of its maps in the first four. Native code reads the cells; only the runtime writes them |
| 88 | 8 | `top`: for a body, the record of the innermost call (`Frame`), which is the one the running body is on. The body writes it before it calls a helper that looks at a frame. Nobody looks at any other time, and it may be the record of a call that is over then |
| 96 | 8 | `top_end`: for a body, a call can be made where its record would lie below this address |
| 104 | 72 | `slots`: for a body, where it puts the arguments of a typed entry it calls by itself, and in the last of them the entry puts its result. A value that a body took out of a list or a map to let go of it is handed over in the first two |
| 176 | 8 | `letters`: for a body, the address of a row of 128 texts, one for each character of one byte, at the character's own number (`Context::letters`): eight bytes each, the address of the text's block. It is what `s[i]` is in a text that is known to be one byte a character. Null as long as the program has taken no text apart |

These offsets, the helper table's below and the two sizes are constants
in `cig_native::layout`: the layout of the 64-bit targets, the same in
every build of the crate. A code generator reads them from there on any
host, never with `offset_of!` from its own build.

One call of any function in a section through its **entry** uses at most
`MAX_FRAME` (4,096) bytes of stack, so a caller that sets `depth_left`
knows how much stack it is granting. One call of any **body** uses at
most `MAX_BODY_FRAME` (65,536) bytes, and the VM enters a body only
where the stack has room for it.

## The helpers

There are thirty-two helper functions a body calls, through its
`ctx.helpers`:

| offset | signature | what |
|---:|---|---|
| 0 | `run(ctx, from, to) -> u64` | runs the frame's bytecode from pc `from` while the pc stays in `from..to`, a call in it to its return when the runtime can carry it; returns a stop's bits |
| 8 | `list(ctx, reg) -> u32`      | 1 when register `reg` holds a list whose elements native code may read and write where they lie, with `ctx.left` and `ctx.right` set; 0 otherwise |
| 16 | `again(ctx, pc) -> u64`     | runs the one instruction at `pc`, whose machine code in the body did not cover the operands it met; returns a stop's bits |
| 24 | `push(ctx, list, value, dst) -> u32` | `list.push(value)` for the list in register `list` and the value in register `value`, which moves, with the list put in register `dst`; 1 when done, 0 with nothing changed |
| 32 | `copy(ctx, dst, src) -> u32` | register `dst` takes register `src`'s value, whatever either holds, as `mov` gives it; 1 when done, 0 with nothing changed |
| 40 | `clear(ctx, reg) -> u32`    | register `reg` holds null, and what it held is freed; 1 when done, 0 with nothing changed |
| 48 | `fields(ctx, reg) -> u32`   | 1 when register `reg` holds a map that has a shape, whose values native code may read and write where they lie, with `ctx.left` set to the address of the first and `ctx.right` to the shape; 0 otherwise |
| 56 | `quick(ctx, pc) -> u32`     | runs the one instruction at `pc` where the frame stands, without the interpreter's loop, when it is one the runtime can run that way with the operands it has; 1 when it ran, 0 with nothing changed, 2 when it raised |
| 64 | `take(ctx, dst, at) -> u32` | register `dst` takes the value that lies at the address `at`, which is in view; 1 when done, 0 with nothing changed |
| 72 | `look(ctx, at) -> u32`      | a view on what the value at the address `at` holds: 1 for a map that has a shape and 2 for a list, with `ctx.left` and `ctx.right` set as `fields` and `list` set them; 0 for anything else |
| 80 | `captured(ctx, up) -> u64`  | the address of what the captured variable `up` of the body's closure holds, for as long as the body runs; 0 when there is none. With `OWN_CELL` in `up`: of what the cell holds that the body's register of that number carries, for as long as it carries that one |
| 88 | `run_in(ctx, from, to) -> u64` | `run`, in the call in place that `ctx.within` names |
| 96 | `again_in(ctx, pc) -> u64`  | `again`, in there |
| 104 | `quick_in(ctx, pc) -> u32` | `quick`, in there |
| 112 | `which(ctx, reg) -> u32`   | one more than the number of the function that register `reg` holds, and 0 for any other value |
| 120 | `captured_in(ctx, reg, up) -> u64` | `captured`, of the closure in register `reg`, for as long as the register holds it |
| 128 | `carry(ctx, stop) -> u64` | the body called a function by itself, and that one's body came back with the bits `stop` before the function returned: runs it on to its return; returns a stop's bits, for the function the call is in |
| 136 | `new_map(ctx, room) -> u64` | the address of a new map's block, with nothing in it and room for `room` values, held once by the body, which fills it |
| 144 | `new_list(ctx, room) -> u64` | the same of a list |
| 152 | `let_go(ctx, n, at)` | lets go of the `n` values that lie one behind the other from the address `at` on, and frees what nobody else holds; null lies where one was that owned memory |
| 160 | `repeated(ctx, times, at) -> u64` | the list that lies at the address `at` has its items `times` times over: the address of its block, which may be another one, or 0 where that isn't done and nothing has changed |
| 168 | `compares(ctx, how, tag_x, x, tag_y, y) -> u32` | whether two values are equal (`how` 0), or the first is less than the second (1), or no more than it (2): 1 or 0, or 2 where a script has an error there |
| 176 | `builtin(ctx, which, tags, a, b, c) -> (u64, u64)` | what a builtin or a method gives that looks at nothing but its up to three arguments, which are lent: the tag and the word of the result; or `RAISED`, and the host keeps the error; or `ANOTHER_WAY`, with nothing done |
| 184 | `at_key(ctx, how, map, key) -> u64` | the address of the value that the map at `map` has under the text at `key`; `NO_KEY` where it has none, and `NOT_BY_KEY` where the runtime can't say. For a write and for `inc` a key that isn't there is made |
| 192 | `make_room(ctx, list) -> u64` | the list at `list` gets room for one item more of its own kind, or for many: the address where its items lie from then on. The body puts the new one there and says that there is one more |
| 200 | `new_function(ctx, which, n, at) -> u64` | the address of the block of a new value of the program's function `which`, held once by the body. The `n` variables that it captures are laid down from the address `at` on, two words each: a value, or `SHARED` and the address of the register that carries the cell. They are lent. 0 with nothing made where the runtime has no such function, or where a register carries no cell |
| 208 | `item_of(ctx, list, index) -> (u64, u64)` | the tag and the word of the item at the place `index` of the list whose block is at `list`, however its items lie; an index below zero counts from the end, and `NO_ITEM` stands in the tag's place where there is none. No holder is counted for it |
| 216 | `new_flat(ctx, kind, room) -> u64` | `new_list`, of a list whose memory is for `room` whole numbers, floats or bools that lie as such |
| 224 | `settles(ctx, list)` | the list at `list`, which the body made and nobody else has, has its items as such from then on, if they are values and all of one such kind |
| 232 | `append(ctx, list, tag, word)` | the value goes behind the last item of the list at `list`, in whatever form its items lie; the body's holder of it is the list's from then on, and where the items lie is to be read anew |
| 240 | `put_over(ctx, list, index, tag, word) -> u64` | the same in place of the item at the place `index` (below zero from the end), which the list lets go of: 1. 0 where there is no such item: nothing has changed then, and the value is the body's still |
| 248 | `made_plain(ctx, list, more) -> u64` | the list at `list` has its items as values from here on, whatever they were, and room for `more` behind them: the address where the first one lies. For code that nobody could tell how the items lie. What only looks at a list for a script never does this |

**`run` may carry a call.** Where the range holds a `call`, the runtime
makes it and runs the callee to its return under the body (on frames
above the body's, in the callee's own body where it has one), and goes
on in the range. A runtime that cannot carry one (the callee is not a
function of the program, the stack has no room) stands `At` the call
instead, as it stands at a return and a tail call: the body returns
that stop, and the runtime's own loop makes the call. A body is right
either way; which one happens is a question of time.

**`again` is how a guess that failed is run, and how it is counted.** A
body has machine code for an instruction's usual operands (two numbers
for `+`) and tests for them; for any others it calls `again`, and the
runtime runs the instruction as the interpreter does. The stop says
where the bytecode goes on. When it is `At(pc)` itself, the runtime ran
nothing and takes the frame back: the body returns that stop as it is.
A runtime does that when the same body's guesses keep failing, and
stops entering the body there.

**`push`, `copy` and `clear` are for what owns memory.** A string, a
list, a map or a function is shared by a count, and freed when the
count runs out; only the runtime keeps it. Native code copies a number
over a number itself. Where the value it moves, or the one it writes
over, owns memory, it asks: `copy` shares the one and frees the other,
`clear` frees what a register holds before a number is stored there,
and `push` adds to a list, which may move every element. None of the
three runs an instruction: the frame's address and the steps left
stand after them, and so does every list in view after `copy` and
`clear`, but for one in the register they wrote. After `push` no list
is in view. Each returns 0, having changed nothing, where the runtime
cannot (a register that carries a cell, a list something is walking),
and the body then has the interpreter run the instruction.

**`push` moves its value,** as a call moves an argument that nobody
reads after it: nothing is counted, and the register holds null. A body
can ask for less than the call does. `value` with bit 30 set
(`PUSH_SHARED`) is a register that keeps its value, one the script goes
on with; with bit 31 set (`PUSH_CONSTANT`) it is the number of a
constant of the function the body is of. `dst` with every bit set
(`PUSH_NOWHERE`) is no register: nobody reads what the call gives, and
the list stays where it is.

**`fields` and the site cells make a field one compare and a load.** A
map a script writes as a record has a **shape**: a number shared by
every map that got the same keys in the same order. Maps of one shape
have the same keys in the same places, so where a field lies in one is
where it lies in each. The runtime keeps, for every field instruction,
the shape of the last map it found the field in and how far the field's
value lay from the map's first, in a cell native code can read
(one a pc, where the function's row in `ctx.functions` says). `fields` gives a body the address of a map's
first value and the map's shape. When the shape is the one in the
instruction's cell, the value lies that far from the first: the body reads
or writes it there, with no key looked at and nothing multiplied. The values
lie 16 bytes apart (`block::ENTRY`). A map without a shape
(its keys were computed, or one was taken out) gets no view, and a cell
that names another shape does not match: both are `quick`'s.

A body that looks into a map's block by itself does with one compare. The word that has
the shape has two bits besides: `block::ELSEWHERE` where the map's values don't lie in its
block, and `block::SHAPELESS` where it has no shape. So the word is held to the shape in the
cell as it is. If they are the same, the value lies in the block, as far from `block::VALUES`
as the cell says. If not, the body takes off `ELSEWHERE`, and that bit alone, compares again,
and goes from the address at `block::MAP_ITEMS`. No map's word is zero, which is what a cell holds before its
instruction has met a map.

A `setfield` can give a map a field that it hasn't got. The cell says what becomes of a map
whose word is the shape in its first two bytes (`layout::FIELD_FROM`), and that isn't zero. If
there is room for one value more (`block::MAP_LEN`, `block::MAP_ROOM`), the body puts it as far
from the map's first as the cell says, with a holder of its own. Then it writes the length, one
more than it was, and the cell's shape as the word, with `ELSEWHERE` if that was there. A row of
the table at `ways` says the same of its cell, for whoever finds it by the older shape. A map
without room is `quick`'s.

**Three helpers stand in a call in place.** Machine code of a function that
is where its call was works on the registers the call would have given it, and
there is no frame. `run_in` and `again_in` make the frames while an instruction
runs that may look at one, and `quick_in` needs none. A body that returns a stop
with `ctx.within` set leaves in the middle of such a call: the runtime makes the
frames then, and the bytecode goes on in there.

**`which` is how a call through a value has a function in place.** It is asked
once, and the answer stands until the register is written.

**`quick` is the runtime, for one instruction.** What has no machine
code in the body, or met operands its machine code does not cover, is
most often something the runtime can still run without its loop: a
field or an element that owns memory, a field of a map of another
shape, an upvalue, a string built, a builtin that calls no function of
the script. `quick(ctx, pc)` runs that one instruction on the frame as
it stands. The body writes what it holds in machine registers to the
frame first, since the runtime reads the instruction's operands there.
It never runs an instruction that jumps, counts a step or ends the
frame. It is not a guess that failed, and the runtime counts none. 1
says the instruction ran and the bytecode goes on at the next one; 0
that nothing changed, and the body has the interpreter run it
(`again`); 2 that it raised, and the body returns `Stop::Raised(pc)`.
The frame's address and the steps left stand after it. What is in view
stands when the instruction only reads, or writes a value where one
was, but for a view of a register it wrote; after an instruction that
may add to a list or a map or take from one (a call, an element or a
key added, a store by an index) nothing is in view.

**`new_map`, `new_list`, `let_go`, `repeated` and `compares` look at no frame.** They
take memory or give it back, or say something of two values. They run no instruction
and raise no error. So none of them is given a
register's number, nothing has to be in the frame that the body has in the
machine's registers, and everything in view stands. A body fills a new block by
itself: the values, each that owns memory with a holder counted for it, then how
many there are, and for a map the shape that its literal's cell has. The items of a
new block with room for 32 or fewer lie in the block itself. `src/block.rs`
says where all of that lies, and in which order it is written. What a body lets
go of lies in a register or in `ctx.slots`, never in a list or a map: the value
may be the last holder of that very list. So where it puts a value in the place
of another one, the new one lies there before the old one goes. `repeated` is for
`[null].repeat(n)`: the list of one is gone after it, so it can as well be the one that
is made. It does nothing to a list that somebody else holds too, for `n` under one and
for more values than a program may make at once, and the bytecode's instruction is run
then.

**`take` and `look` are for a value inside a value.** What machine code reads
out of a list or a map in view, or out of a captured variable, it reads where
it lies. A value that owns no memory it copies itself; one that does it asks
`take` to share into a register, as `copy` shares a register's. And where the
value is only looked into on the way to another (`rows[i].x`), `look` gives the
view on it, with no register taken and nothing counted.

A panic in a helper is caught in the crate's glue (a function of the
convention for each helper, the same on every system), the body is told `Stop::Raised(from)` (from `run`), `Stop::Raised(pc)` (from
`again`) or `0` (from the others), and `Code::enter` resumes the panic
once the body has returned. `new_map`, `new_list` and `repeated` end the process
instead: what they give is an address, which the body goes on with at once.

## The loader, and who answers for what

No check makes bytes safe to run. The loader separates what it can do
safely from what its caller has to answer for:

1. **`Mapped::map` is safe.** It maps a section's code, and only the
   code, read and execute and private. It gives back the mapping's
   length and nothing else: no reference into the bytes, no way to run
   them. The mapping is never writable, never anonymous and never
   changed with `mprotect`.
2. **`Mapped::arm` is `unsafe`.** Its caller vouches that the bytes are
   the code generator's for this machine, and that the file will not
   change while the code can be called. `arm` checks what can be
   checked: the mapping holds exactly the bytes the caller read and
   verified, and every entry and every body lies in them, on an
   instruction boundary.
3. **`Code::call` is safe.** It takes an entry's index and exactly as
   many argument slots as that entry reads, or it runs nothing.
4. **`Code::enter` is safe.** It takes a body's index and the index
   of one of its resume points; it sets `ctx.helpers` and
   `ctx.host`, enters the body, clears them and returns the stop the
   body returned. `None` when the body or the resume point does not
   exist.

A cig program's evidence for step 2 is where the bytes came from: a
section of its own executable, whose sha256 its section table gives and
whose footer names the module it was compiled from. Whoever can write
that file can already replace the runtime in it.

**Code that lies in no file of its own: `loader::sealed`.** An entry of
the tin's native cache is a file that can be written after it was
read, so its code is not mapped from it. `sealed(bytes)` is safe. It
makes a memory file (`memfd_create`, closed on `exec`, with no name in
any file system), writes into it the bytes its caller read and
checked, adds four seals (`F_SEAL_WRITE`, `F_SEAL_GROW`,
`F_SEAL_SHRINK`, `F_SEAL_SEAL`), reads the seals back, and gives the
file out only when all four are on it. From then on the kernel refuses
every write to the file, every shared mapping that could write it and
every change of its length, through any descriptor, and no seal comes
off. `Mapped::map(&file, 0, len)` maps it as it maps any file, and
`arm`'s comparison, made after the seals, is of bytes that can no
longer change.

What is new with it is that a file is made. What stands:

- The mapping is of a file, from its descriptor: never `MAP_ANONYMOUS`.
- It is read and execute from the start, and never changed with
  `mprotect`.
- No page of the code is ever mapped writable. The memory file is
  written once, through its descriptor, before it is sealed and before
  any of it is mapped.

**The same on Windows and macOS: `Mapped::of_bytes`.** One call maps
bytes that lie in no file, by the system's own way, and what it gives
is armed and called as any mapping is. On Linux it is `sealed` and
`Mapped::map`, the two calls as one. On the other two it is the one way
in, for a compiled program's section and for a kept entry's code alike:
the bytes are read from their file, held to their hash and copied. What
each rests on is `docs/research/loaders.md`, section 7, in the
repository. `loader::WAY` is the way's name on the system at hand
(`sealed-memory-file`, `page-file-section`, `anonymous-mapping`), which
a run writes into its record.

- **Windows on x86-64.** A section of the page file with no name. The
  process's dynamic code policy is asked first, and under Arbitrary
  Code Guard nothing is tried: the system refuses a view that can be run
  there. Otherwise the bytes and one unwind record are written through
  a view that is unmapped again, a view that is read and execute is
  mapped, and the section's handle is closed. The view keeps the
  section; with no handle and no name nobody can ask for another view.
  What the system says of the view is read back before it is given
  out, and `arm` tells the system of the record once the comparison
  has passed, so that a walk of the stack goes through a frame of the
  code. No handle with less access is kept instead: duplicated, such a
  handle gives one that writes.
- **macOS.** Anonymous memory, read and write; the bytes copied in;
  one `mprotect` to read and execute; the maximum protection lowered to
  read and execute; both protections read back, and the mapping given
  out only when both are read and execute.

On neither is a page ever both writable and executable. Unlike Linux's
mapping, macOS's is anonymous and changed with `mprotect` once, and
Windows' has no seal to read back: what stands in for it is that the
section cannot be reached. A call the system refuses is
`MapError::Refused` with the call's name and the system's error.

The file is asked for with `MFD_NOEXEC_SEAL`, so it cannot be run as a
program and that cannot be changed; mapping it read and execute is not
running it, and is allowed. A kernel that does not know the flag
(before 6.3) answers `EINVAL` and is asked again without it.

Every `unsafe` block is in `src/loader.rs` but one. There: the `mmap`,
the comparison with what was read, the call of an entry and of a body,
the glue between a body and the runtime's helpers, the `munmap`, the
two calls of code at an address that the tests of the convention and
the probe make (`call_at`, `enter_at`, hidden from the documentation),
and the memory file's (`memfd_create`, taking its descriptor into a
`File`, and the two `fcntl` calls that add the seals and read them
back). The one outside is in `src/value.rs`: `value::agrees` reads the
tag and payload bytes of four values to hold a runtime's value type to
the crate's constants. The crate denies `unsafe` everywhere else, and
`format`, `cache` and the tests' fixture forbid it.

**Targets.** Linux and macOS on x86-64 and aarch64, and Windows on
x86-64 (`loader::LOADS`). On every other target the crate compiles, the
formats and the context are whole, and `Mapped::of_bytes` is
`MapError::Unsupported`. `Mapped::map` and `loader::sealed` are Linux's
alone and `Unsupported` elsewhere. The
convention and the glue are the same code on every target; what a
target lacks is the mapping.

**When the system refuses.** A `noexec` mount or a policy that reports
an error gives `MapError::Refused`, and a program runs its bytecode. A
system that gives no memory file, or will not seal one, gives
`MapError::Refused` from `sealed`, and a run goes on with its bytecode
the same way. A seccomp filter that kills a process for mapping
executable memory kills it here too: nothing can fall back from that.

The sealed memory file was measured on Linux 7.0, x86-64, with
`vm.memfd_noexec` at 0: it took its seals, mapped read and execute, and
refused every later change. The kernel's documentation says settings 1
and 2 allow a memory file made with `MFD_NOEXEC_SEAL`; they have not
been measured.

## Tests

`cargo test -p cig-native` pins both layouts byte for byte against the
tables above, holds each writer and reader to every rule, changes
valid bodies and entries at random, and on Linux runs real machine code
through the loader. For an entry it tries every other value of every
byte of the header and rows, every prefix, and counts past their caps.
For the sealed memory file it tries every change of one (a write, a
write through a second handle, a punched hole, a shared writable
mapping, a longer and a shorter length, another seal) and holds each
to being refused. `fuzz/` holds two `cargo fuzz` targets: `parse` for
the section's reader, and `profile` for the reader of a profile's bytes
(`src/profile.rs`, whose own comment states that layout), with its
seeds in `fuzz/corpus/profile/`, which a test holds to the writer.

The convention is held on every system that has a processor native
code is made for, loader or none. The fixture's code is linked into the
test program by the target's assembler, held to the fixture's bytes,
and called where it lies: a body that writes every register the
convention lets a function lose, integer and float, entered from Rust
with a value of its own in each register the system has a function
keep; an entry that takes all eight argument slots; a body that asks
the helpers with four arguments, with 64 bits in and with 64 bits back;
and a panic in a helper under a body's frame.

`examples/loader_probe.rs` is no test: it asks the system it runs on
what it lets a process do with machine code, a question a child
process, and prints a line for each (`docs/research/loaders.md`,
section 8).

`examples/clock_probe.rs` is its sibling for the clocks: how fine a
process's and a thread's processor time are on the system it runs on,
what they say over a millisecond and over fifty of work and through a
sleep, which core the work was on, and, where a system has them, what
two kinds of core make of the same work (macOS) and what the cycle
counter says beside a thread's times (Windows). A line a question, as
the loader's probe prints them. It is what cig's timing of a script's
runs is to be built on where it is not built yet.

`fixture::stopping_section` (hidden from the documentation) is a
section for tests that have no compiler: bodies that each return
`Stop::At(0)` at once, which is a correct body for any function.
