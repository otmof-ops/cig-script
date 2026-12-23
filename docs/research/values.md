# The value: 24 bytes to 16, or two words

Which string makes a cig value 16 bytes, at what cost in `unsafe` and in
changed callers, and whether a 16-byte enum is enough. It is research R5 of
[#339](https://github.com/otmof-ops/cig-script/issues/339), and it serves
cig-compile#35.

## Status

- **Read.** cig-script at `97ad202` and cig-compile at `3b95e5c`; line numbers
  are those trees'. QuickJS-ng `v0.18.0`, Wren `0.4.0`, Lua `v5.4.9`, CPython
  `v3.15.2`, Lean 4 `v4.35.0`, Roc `alpha4-rolling`.
- **Measured.** What a value's copies cost today, on `97ad202` built as a
  release is (static musl, rustc 1.99.1), on the bytecode VM with native code
  off. The rows and the script that makes every figure are in
  [data/calls/](data/calls/). No 16-byte build existed when this was
  written: every size here is worked out from the types.
- **Built** ([decision 0010](../decisions/0010-a-value-is-two-words.md)):
  candidate (1), with the string's count a whole word and no room kept for a
  hash, and one thing this study did not see. What keeps rustc from passing
  such an enum in registers is that its payloads are of different sorts, a
  whole number, an `f64`, a `bool` of one byte. With the float as its bits and
  the bool as a word it goes in two registers, with no `unsafe`, and that was
  worth more than the size. Of "What is left to measure", 1 to 3 are answered
  there, and 4 to 8 are open.
- **Order.** #339 puts this study first. The counts put it after the call
  ([calls.md](calls.md)). Nothing of the design is dropped.
- **The rules every answer is held to.** A script sees the same behavior on
  every engine. `unsafe` lives in `cig-native` and not in `src/vm/`. Memory is
  counted and freed at once, and what a script cannot see may differ. The VM
  and native code share one value layout.

## The answer

1. **A value is 24 bytes because of one kind in eleven.** The string holds a
   pointer and a length. With a string of one word the value is 16.
2. **Build candidate (1):** a thin counted string, `Text`, of about 60 lines
   of `unsafe` in `cig-native`, in a `Value` that stays the enum it is.
3. **Copies of a value are 5.8% to 17.4% of the instructions of five
   programs,** and that is what a smaller value can win there. It cannot win
   cache misses: `richards`, `deltablue` and `fannkuch` miss the first-level
   cache about 7,000 times in a whole run, all at the start. `trees` misses at
   copies, but on the child's count and not on the value's 24 bytes.
4. **So the value goes after the call.** `richards` and `deltablue`, which
   #339 files under calls, make no call: their loss is index and field
   traffic, of which these copies are a part.

## What cig does at `97ad202`

1. **The type.** `Value` is `#[derive(Clone)] #[repr(C, u8)]`, eleven kinds,
   each tag a constant of `cig_native::value` (`src/value.rs:28-42`).
   `Str(Rc<str>)` (`35`) is the only payload wider than a word. Assertions
   hold `SIZE == 24`, `TAG == 0`, `PAYLOAD == 8` (`46-50`), and on 64-bit
   targets `size_of::<Value>()` to `SIZE` (`55-59`).
2. **A string is made** by `Value::str`, which is `Rc::from(&str)`
   (`src/value.rs:177-179`): one block of two counts and the bytes.
   `build_str` writes into a buffer the thread keeps and makes the value with
   one copy (`460-490`).
3. **A map's key is not that string.** A map is `Rc<RefCell<Entries>>`, and
   `Entries` holds `IndexMap<String, Value>` and a shape number
   (`src/shape.rs:346-349`). An entry is a hash, a 24-byte `String` and a
   24-byte value: 56 bytes, and the key's own block. (Since #243 the key is
   that string: see "Map keys, shapes and the header" below.)
4. **Every key put is a new `String`.** `add_field` calls `name.to_string()`
   (`src/shape.rs:391`, `396`), `add_known` does (`410`), and the VM's
   computed-key paths do (`src/vm/mod.rs:6297`, `6690`). A literal `{x: .., y:
   ..}` allocates one block a field a map, though the key sits in the constant
   table as a counted string (`6252-6282`).
   [#302](https://github.com/otmof-ops/cig-script/issues/302) counted it:
   `add_known` made 121,460 blocks of 2 to 6 bytes in 4 programs, and `maps`
   builds two 24-byte strings for each key.
5. **Shapes keep keys a third way:** `Node.key: Rc<str>` and a table keyed by
   `Rc<str>` (`src/shape.rs:107`, `116`), made by `Rc::from(key)` (`174`,
   `203`, `232`). One name can live as a constant, as a shape node's key and
   as a `String` in every map of that shape.
6. **The register file** is `stack: Vec<Value>` with `cells` beside it
   (`src/vm/mod.rs:2343-2346`). The fast loop takes 512 registers as one
   `[Value; 512]` (`5445-5449`), 12,288 bytes today and 8,192 at 16. That is a
   view of the stack and not a copy (`3379-3396`): a call touches its own
   registers, and the 512 are written only when the stack grows, once for each
   new depth.
7. **Native code reads the same bytes.** Register `r` is at `frame + r *
   value::SIZE` (`crates/cig-native/src/context.rs:49-53`). The generator
   multiplies by `value::SIZE` for a register
   (`crates/cig-codegen/src/body.rs:1244`) and a list element (`1402`,
   `3723`), and loads the tag as one byte at `value::TAG` and the payload as a
   word at `value::PAYLOAD` (`1250`, `1265`). It never writes 24 for a
   register's size. A map's values go to native code as a first address and a
   step measured at run time (`src/vm/mod.rs:1541-1556`), so the entry's size
   is in no native code. Native code never copies a value whose tag is `OWNS`
   or more (`crates/cig-native/src/value.rs:47-50`).
8. **By value.** A builtin returns `Result<Value, Diagnostic>`
   (`src/value.rs:119`), and `konst` and `operate` return `Result<Value,
   Fault>` (`src/vm/mod.rs:5402`, `5433`). The VM works around the cost in two
   places already. `Num` exists because "a `Value` on its way to [a register]
   was built in memory and copied" (`6442-6449`). `copy_into` writes tag and
   payload in place because a value built on the stack and read back whole
   stalls the processor "some fifteen cycles, at every copy" (`1266-1274`).
   [lua.md](lua.md), entry 5, records 11 stores for a result. Three words are
   too wide for two registers, so a hidden pointer is expected: the assembly
   is not read here.
9. **The size reaches a script.** `check_alloc` puts a byte count in `E514`'s
   message (`src/value.rs:551-562`), and three callers work it out from
   `size_of::<Value>()`: the register stack (`src/vm/mod.rs:2820-2824`),
   `repeat` (`src/stdlib/methods.rs:714-717`) and a second list builtin
   (`778`). A smaller value moves the point where `E514` is raised and the
   number in it.

**Who names a script's string.** `Rc<str>` appears 15 times in 4 files: 7 in
`src/vm/mod.rs` (a function's label `297`, `1723`; `name` `5190`; key tests
`6617`, `6635`, `6658`, `6684`), 5 in `src/shape.rs`, 2 in `src/value.rs`
(`35`, and `Function.name` `76`), and the parser's source text
(`src/syntax/parser.rs:42`), which stays. `Value::Str(` appears 83 times in 13
files, and the 204 calls of `Value::str`, `build_str` and `try_build_str` do
not name the type. cig-compile names it only in
`crates/cig-codegen/tests/bodies.rs`, 20 times. `IndexMap<String, Value>` is
written 16 times in 6 files and once more as a turbofish
(`src/stdlib/methods.rs:736`).

**Where 24 is written down.**

| place | what |
|---|---|
| `crates/cig-native/src/value.rs:25` | `SIZE = 24`, the one number |
| the same file, `189-201`, `291-303` | test enums padded to 24 by a `[u64; 2]` variant |
| `src/value.rs:44-47` | the comment and the assertion |
| `crates/cig-native/src/format.rs:43` | `INTERFACE = 2` (3 since 2026-12-23, for a field's distance in its site's cell), which a layout change moves (`layout.rs:26-33`); "interface 2" in `value.rs:4`, `lib.rs:29`, `36`; `format/tests.rs:217` asserts the pair `(2, 2)` |
| `src/vm/tests.rs:1066`, `9444` | read `size_of::<Value>()`, so they follow |
| `crates/cig-copy/src/lib.rs:8` and its README | "a 24-byte value" |
| [lua.md](lua.md) entry 5, [luajit.md](luajit.md) A5 and its table of what cig does not take, `docs/decisions/0005` | prose |
| cig-compile: `docs/decisions/0005-what-goes-native-first.md:19`, studies 01, 02, 04, 10 and 11, the three pins of cig-script (`Cargo.toml:18`, `21`, `fuzz/Cargo.toml:17`) | prose, and the revision that carries the layout |

## What a value's copies cost

A copy is counted where the machine code came from `Value::clone`, inlined or
called; from `overwrite`, a value stored into a register; or from
`mem::replace`, `take` or `swap` of a `Value`. Drops called out of line are
beside them. It is a lower bound: a value moved by other code, such as a
`Vec<Value>` growing or a built-in's own copies, is not in it.

| program | instructions | bytecode instructions (machine each) | copies a bytecode instruction | clone / store / move / drop, of the run | all |
|---|---:|---:|---:|---|---:|
| `richards` | 54,246,685 | 760,173 (71.4) | 1.32 | 8.17 / 4.06 / 0.52 / 4.64% | 17.4% |
| `deltablue` | 10,103,134 | 169,299 (59.7) | 0.89 | 3.11 / 3.14 / 0.69 / 1.02% | 8.0% |
| `fannkuch` | 553,457,163 | 11,596,983 (47.7) | 0.68 | 5.31 / 2.30 / 1.34 / 2.25% | 11.2% |
| `maps` | 175,241,012 | 800,055 (219.0) | 1.34 | 2.25 / 1.37 / 0.00 / 2.14% | 5.8% |
| `trees` | 1,555,277,042 | 19,773,376 (78.7) | 1.02 | 2.79 / 2.49 / 0.35 / 3.03% | 8.7% |

- **Ten places hold nearly all of it** in each program: 17.0%, 7.9%, 11.1%,
  5.7% and 8.5%.
- **The hottest are the two called out of line.** `Value::clone` is 6.2% of
  `richards`, 2.9% of `deltablue` and 4.3% of `fannkuch`; `drop_glue<Value>`
  is 4.6%, 1.0% and 2.3%. Then come the fast loop's stores
  (`src/vm/mod.rs:6079`, `6139`) and `put_num` (`6457`).
- **In `trees`** it is `drop_glue<Value>` 3.0%, `Value::clone` 0.95%, the
  `getup` that finds a callee 0.95% (`6067`), `appendlist` 0.87% (`6245`), and
  the null fill of `quick_call` 0.85% (`5260`).
- **`richards` is 77% `run_fast`,** on `tasks[i].pri` and its like.

Data-cache misses of a whole run:

| program | first-level load misses (a thousand instructions) | second-level misses | of the sampled first-level misses, at copy places | of the second-level |
|---|---:|---:|---|---|
| `richards` | 7,047 (0.13) | 45,942 | 1.0% of 202 | 1.6% of 127 |
| `deltablue` | 6,726 (0.67) | 43,691 | 1.5% of 194 | 2.8% of 109 |
| `fannkuch` | 8,243 (0.015) | 49,101 | 5.0% of 298 | 5.3% of 114 |
| `maps` | 186,249 (1.08) | 267,660 | 0.5% of 5,247 | 0.2% of 1,620 |
| `trees` | 494,745 (0.32) | 93,049 | 58.5% of 22,977 (clone 42.1%, drop 16.4%) | 58.2% of 579 |

- **In `richards`, `deltablue` and `fannkuch` the misses are the start's.**
  There is nothing for a smaller value to win in the cache there. What it can
  win is instructions.
- **In `trees` the load that misses is the node's count,** at the clone and
  the drop of a child.
- **The second-level counter** counts code and prefetch requests too, which is
  why it is above the first-level load misses on the small programs.

## What the others do

Earlier studies settle the frame of this one. Of twelve layouts only a tag
beside a one-word payload is safe Rust and keeps a full `i64`
(`docs/research/studies/11-the-value-layout.md` in otmof-ops/cig-compile,
entries 1, 9 and 14). NaN-tagging is rejected ([luajit.md](luajit.md), A5). A
two-word value with a status fits three return registers only under
Cranelift's `Tail` convention or an extended `SystemV`
(`docs/research/studies/02-cranelift-back-end-and-regalloc2.md`, entry 7). The
entries below are what those did not read.

**1. QuickJS-ng: the counted kinds are a range of tags.** Every kind with a
count has a negative tag (`quickjs.h:181-198`), so "has a count" is one
unsigned compare (`401`), and a free is that test, a decrement and a call at
zero (`quickjs.c:7197-7205`). **Take: cig has it** as `OWNS`
(`crates/cig-native/src/value.rs:50`). The candidates add a count at one known
offset for strings, which would let native code copy a string with a guard and
an increment. No count asks for it yet.

**2. QuickJS-ng: the tag is a whole word, and all of it is written.** The
64-bit value is a union and an `int64_t` tag (`quickjs.h:317-330`). A comment
says a write that leaves half the union uninitialized makes GCC 14 emit much
slower code on x86-64 (`318-320`). cig met the same hazard from the other side
(`src/vm/mod.rs:1266-1274`). **Reject for the enum:** rustc owns the seven
padding bytes of a `repr(C, u8)` enum, and safe code cannot write them.
**Adapt in native code, for the store alone:** a body may store a register's
tag as a full word. It may not load one: Rust writes the tag as one byte and
leaves the other seven undefined, so a body that compared eight bytes at `TAG`
with `NULL` would find a null unequal to null. The byte load stays
(`body.rs:1250`).

**3. QuickJS-ng: the count lives in the allocator's block header.** `JSString`
has no count field (`quickjs.c:698-712`). The count is in the 8 bytes the
allocator keeps ahead of every block (`282-298`, `501-511`). **Reject:** it
needs an allocator of cig's own.

**4. QuickJS-ng: one block for a string, with the hash in spare header bits.**
A string is one allocation of header and bytes (`quickjs.c:2572-2589`). The
header packs a 31-bit length, a 28-bit hash and two bits that say whether the
string is interned (`698-707`). The hash is zeroed at allocation, "optional
but costless" (`2583`). **Adapt:** one block and a hash slot that costs no
bytes. Not the 31-bit length: a longer string is legal under a raised ceiling.
Not the interned bits ([lua.md](lua.md), entry 12).

**5. QuickJS-ng: a second string tag for ropes.** `JS_TAG_STRING_ROPE`
(`quickjs.h:185`) is a node of two values, a length and a depth
(`quickjs.c:719-725`), made by concatenation and rebalanced past a depth
(`5222-5276`). **Reject here:** a second tag splits "string" in two for every
`Value::Str` match, for the tag set and for the lattice of decision 0005.
String building is [lua.md](lua.md), entry 6.

**6. QuickJS-ng: a small big integer held in the value.**
`JS_TAG_SHORT_BIG_INT` (`quickjs.h:197`, `324`) keeps a small one in the
payload and a large one on the heap. It is candidate (4) for another type, and
its price shows: the arithmetic tests two tags for one kind throughout
(`quickjs.c:15405`, `15501-15511`). **Reject.**

**7. QuickJS-ng and Wren: a map entry is a key value and a value.**
QuickJS-ng's record holds `JSValue key; JSValue value;` (`quickjs.c:646-654`),
and Wren's `MapEntry` is two `Value`s (`src/vm/wren_value.h:438-447`). Neither
copies a key's text into the map. **Adapt:** the key becomes the string
object, one word and one count.

**8. Wren: the hash is kept, and equality reads it before the bytes.**
`ObjString` is a header, a 32-bit length, a 32-bit hash and the bytes in one
block (`wren_value.h:152-164`; `wren_value.c:679-687`). The hash is FNV-1a
over every byte, made when the string is made (`wren_value.c:690-705`).
Equality tests identity, then the two hashes, then the bytes (`1292-1323`).
**Adapt** the slot and the order of tests. Not the eager hash: `strbuild` and
`strings` make a string a turn that is never a key. Not FNV: a comment in the
same file says the hash should be randomized (`432`), and [lua.md](lua.md),
entry 2, keeps a keyed hash.

**9. Lua and CPython: a hash made on first use.** Lua's `TString` keeps a
32-bit hash and a byte that says whether a long string's has been made
(`lobject.h:386-395`). CPython's string header keeps `hash`, "-1 if not set"
(`Include/cpython/unicodeobject.h:158`). **Take:** zero means not made, and a
hash of zero is stored as 1.

**10. Lean: capacity in the string's header.** `lean_string_object` holds
size, capacity and length ahead of the bytes
(`src/include/lean/lean.h:223-226`), so a string with one owner is appended to
in place. **Reject here:** it costs a word a string. A header cig owns can
take one later, which `Rc<str>` never could.

**11. Roc: short strings in a 24-byte value.** `RocStr` is three words
(`crates/compiler/builtins/bitcode/src/str.zig:36-43`) and a string of up to
23 bytes lives in them (`22`, `303`). **Reject:** it is the reason a value
would stay at 24 bytes.

## The design

### The four candidates

| | (1) thin counted string, enum | (2) the same, value as two words | (3) safe thin string | (4) short strings in the value |
|---|---|---|---|---|
| the string | one word to `{count, hash, len, bytes}` | as (1) | `Rc<Box<str>>` | (1) and an inline kind |
| `Value` | 16 | 16 | 16 | 16 with 7 bytes inline, or 24 with 22 |
| blocks a string | 1, of 16 + len, as today | 1 | 2 | 0 for a short one |
| clone | tag test, one increment | `tag >= OWNS`, one increment | as (1) | as (1), and a 16-byte copy for the inline kind |
| drop | decrement, free at zero | as (1) | decrement, two frees at zero | as (1) |
| read the text | load the pointer, then length and bytes at fixed offsets | as (1) | one more dependent load | a branch on the kind |
| a match on the kind | as today | accessors replace every `match` on `Value` | as today | two kinds are strings |
| `unsafe` | about 60 lines in one module | every accessor of every kind | none | (1) and one unchecked UTF-8 read |
| native code learns | `SIZE = 16` | `SIZE = 16` | `SIZE = 16` | a twelfth tag |
| callers changed | the sites above | the whole tree | as (1) | as (1), and every string match |

**(1), in Rust.** The type is `Text`, in `cig-native`, which exists to hold
`unsafe` and owns the layout native code reads.

```rust
// crates/cig-native/src/text.rs: the only module with `unsafe` for strings
#[repr(C)]
struct Head {
    count: Cell<u32>, // offset 0: references; u32::MAX sticks and the block is never freed
    hash: Cell<u32>,  // offset 4: 0 = not made yet
    len: usize,       // offset 8
}                     // offset 16 on a 64-bit target: the bytes, UTF-8

pub struct Text { at: NonNull<Head>, own: PhantomData<Head> } // one word; Option<Text> is one word
```

- **The block** is 16 + len bytes, what `Rc<str>` takes today: the length
  replaces `Rc`'s weak count, and the hash takes the upper half of the count's
  word.
- **A 32-bit count that sticks at its top** is Lean's rule. Study 05, entry
  11, describes it and decides the other way for cig: it keeps the
  pointer-width count and Rust's panic. This study reverses that for the
  string alone, because a pointer-width count leaves no room for the hash in a
  16-byte header. A stuck string leaks, which no script can see, and reaching
  the top needs four billion live references, 64 GiB of values.
- **The `unsafe` is five blocks:** allocate and fill, `deref`, the increment,
  the decrement, the free. Each is tested under Miri in the crate. Four things
  it has to hold:
  - the bytes' pointer comes from the raw `NonNull<Head>`, never from a
    `&Head`, which covers 16 bytes only;
  - the bytes' offset is 16 only with 64-bit pointers. On a 32-bit target
    `Head` is 12 bytes, and armv7 is a release target, so the offsets are
    asserted as `src/value.rs:55` asserts the value's;
  - `16 + len` is a checked add, with the layout's error handled and
    `handle_alloc_error` on a null block;
  - clone and drop both test for `u32::MAX` first, and an increment in native
    code repeats the test, or a wrapped count frees a live string.
- **The traits** `Rc<str>`'s callers need: `Deref<Target = str>` and
  `AsRef<str>`, so every `Value::Str(s)` pattern that uses `s` as text
  compiles unchanged; `Clone` and `Drop`; `From<&str>`, `From<String>` and
  `From<Box<str>>`; `Ord` on the text (`src/vm/mod.rs:6559`,
  `src/stdlib/methods.rs:538`); `Hash`, writing what `str` writes until the
  map's hasher changes; `Display` and `Debug`; `Text::ptr_eq`
  (`src/vm/mod.rs:6628`, `6670`).
- **`Eq` compares pointers first,** then lengths, then bytes. Today's `==`
  compares bytes; `Text` adds the pointer test. It reads the two kept hashes
  only on the condition given under "Map keys" below.
- **An existing thin-pointer crate** is not weighed here against the 60 lines.
  It would have to give the hash slot and the fixed offsets.

**(2)** is `#[repr(C)] pub struct Value { tag: u64, bits: u64 }` with `Clone`
and `Drop` written by hand. Each payload is rebuilt from `bits` by
`Rc::from_raw`, and every `match` on a `Value` becomes a call that returns a
borrowed view. It buys a struct of two integers, which rustc is expected to
pass and return as two scalars. It costs exhaustive matching and puts `unsafe`
behind every read of every kind.

**(3)** is `pub struct Text(Rc<Box<str>>)`: no `unsafe`, 16 bytes, a second
block for every string made and a second load on every read. [lua.md](lua.md),
entries 1 and 5, already name a safe 16-byte form, `Value::Str(Rc<StrObj>)`,
with a kept hash. Candidate (3) is that form without the hash, and (1) departs
from it for the block and the load.

**(4).** With `repr(C, u8)` the payload starts at offset 8, so a 16-byte value
holds a length byte and 7 bytes of text. Fifteen bytes would need `repr(u8)`,
which moves a bool's byte to offset 1 and breaks `PAYLOAD`
(`crates/cig-native/src/value.rs:30-32`). Reading the inline bytes as `&str`
in safe Rust validates UTF-8 on every read.

### The recommendation

**Build (1).** `Value` stays a `repr(C, u8)` enum, tag at 0 and payload at 8,
and `Value::Str` holds a `Text`. Nothing else in the enum moves.

- `crates/cig-native/src/value.rs`: `SIZE = 16`, the test enums padded with a
  `u64`, and an assertion that holds `Option<Value>` and `Result<Value,
  Fault>` to 16 bytes (expected from the tag's unused values; not compiled
  here).
- `crates/cig-native/src/format.rs`: `INTERFACE` goes up by one, so no kept body
  made for 24-byte registers is entered.
- The generator is rebuilt against the new constants, and its multiply by 24
  becomes a shift by 4.
- `src/value.rs`: `Str(Text)`, `Function.name: Option<Text>`, `Value::str`.
  `src/vm/mod.rs`: the seven named sites, `Rc::clone` at `1282` and `5192`,
  `Rc::ptr_eq` at `6628` and `6670`.
- **`E514` stays where it is.** The three `check_alloc` callers multiply by a
  named constant, 24, in place of `size_of::<Value>()`. The count becomes the
  language's accounting unit and no longer the machine's. The alternative is a
  recorded change to an error, which is the owner's call ("Not settled").

| alternative | lost because |
|---|---|
| stay at 24 | every register, element, cell and entry carries a word that only strings use |
| (2) two explicit words | `unsafe` behind every kind and no exhaustive `match`, for a gain no count shows yet |
| (3) safe thin string | a second block and a second load for every string, to avoid about 60 lines of `unsafe` in a crate made for it; it is step 2 of the prototype |
| (4) short strings, at 16 | 7 bytes inline, two kinds of string in every match and in the lattice, no pointer-first equality |
| (4) at 24 | keeps the size this study exists to remove |
| NaN-tagged 8 | rejected in study 11, entries 3 and 9: no full `i64`, `unsafe` throughout |

**Risk.**

- The `unsafe` is small but sits under every string. It needs Miri in CI for
  `cig-native` and a differential run of the whole suite.
- A 16-byte enum may still be returned through memory. The fallback is more
  helpers shaped like `Num` and `copy_into`, not candidate (2).
- Programs compiled with an older runtime carry the 24-byte layout: runtime
  and compiler move in one release.
- On a 32-bit target the value is expected to be unchanged: `Rc<str>` is 8
  bytes there already. Not compiled here.

### Map keys, shapes and the header

The 16-byte value alone takes a map entry from 56 bytes to 48. The 32 bytes of
[lua.md](lua.md), entry 5, need the key changed too. That is a second step,
and the larger gain for records.

What is, since #243: a key is the `Rc<str>` the script holds, shared and never
copied, and a map of up to 32 keys is a row of 40-byte entries in one block
with no table and no hash, while a larger one is an `IndexMap<Rc<str>, Value>`
(`Entries` in `src/shape.rs`).

- **Keys become `Text`.** `Entries` holds `IndexMap<Text, Value, S>`. A key is
  cloned, one increment where there is a `String` allocation today, and a
  literal's key is the constant itself. It is wider than the 17 places the
  type is written: `Entries::insert` and `insert_full` take a `String`
  (`src/shape.rs:377`, `382`); `get_index_mut`, `values_mut`, `iter_mut`,
  `reshape`, `into_inner` and `Deref` expose `String` keys (`437-484`);
  `Value::map` takes the map (`src/value.rs:188`); and every site of the
  standard library that builds a map with `.to_string()` keys changes. Those
  sites are not counted yet.
- **Shapes share them.** `Node.key` and the shape table hold the same `Text`
  as the constant, so the walk at `src/shape.rs:304` can test the pointer
  before the bytes. The shape numbers, the sites' cells and the step native
  code is told do not change.
- **A lookup by `&str` needs a way in.** The shape table is a std `HashMap`
  looked up by `&str` (`src/shape.rs:116`, `194`), which needs `Borrow<str>`
  on the key. `Borrow`'s contract ties the key's hash to `str`'s under every
  hasher, which a kept hash breaks. One of three: build the probe into a
  `Text`, move the table to one that takes `Equivalent`, or keep `Borrow<str>`
  and reach the kept hash another way. For the `IndexMap`, `Equivalent<Text>
  for str` can only be written in the crate that defines `Text`, and
  `cig-native` depends on nothing but `libc`
  (`crates/cig-native/Cargo.toml:20-24`). So the probe is a type of the main
  crate, `struct Probe<'a>(&'a str)`, with `Hash` and `Equivalent<Text>`.
- **The kept hash: the slot is there, and it is filled only when a count
  asks.** It costs no bytes. It is made by `Text` from its bytes with one key
  for the whole run, never taken from a map's hasher: maps use `RandomState`
  today (`src/shape.rs:347`), a different key each map, and two equal strings
  hashed by two maps would then compare unequal. `Eq` reads the slot only once
  that holds. The hash stays keyed, 32 bits widened by a multiply for the
  table, as wide as Lua's, LuaJIT's and Wren's.
- **The interned flag: no.** [lua.md](lua.md), entry 12, rejects the table of
  every live string, and without it a flag says nothing. Pointer-first
  equality gives interning's benefit wherever two values are one object.

### A prototype for one day

Candidate (1) against today on the 25 compute programs, on the bytecode VM.
The tree compiles and passes its tests after every step.

1. **The newtype, no change in size.** `pub struct Text(Rc<str>)` in
   `src/value.rs` with the traits above, as `Value::Str`'s payload. Fix what
   the compiler reports. `src/shape.rs` is not touched.
2. **16 bytes, safely.** The inside becomes `Rc<Box<str>>`, candidate (3), and
   `cig_native::value::SIZE` 16 with its test enums. `INTERFACE` goes up in
   this step: the native cache is keyed and admitted on it
   (`src/burn/nativecache.rs:101-112`, `crates/cig-native/src/cache.rs:608`),
   and a kept body made for 24-byte registers would read register `r` at `r *
   24` in a 16-byte frame. Measure the programs whose loops are expected to
   make no strings (`closures`, `deltablue`, `dispatch`, `richards`,
   `spectral`, `trees`).
3. **The thin block.** The inside becomes the `Head` block, in a module of
   `cig-native`. Measure `strbuild`, `words`, `strings` and the rest. Steps 2
   and 3 side by side are the price of (3) against (1).
4. **Read the assembly** of a builtin through its function pointer, of a call
   site, and of `<Value as Clone>::clone`, at both sizes. `operate` is
   `#[inline]` and `konst` is small, so there may be no function of theirs to
   read.

Left out of the prototype and not of the product: the generator's rebuild and
compiled programs; the `E514` unit; map keys and the kept hash; Miri, the
differential suite and the fuzzers over the new module; the docs and comments
that say 24.

## What is left to measure

1. **Instructions, cache misses and peak memory at 24 and at 16** on the 25
   programs, by the prototype's steps 2 and 3. If no program among the eight
   that lose to Lua improves by more than the run's noise (#339 allows about
   10% a row for times; instruction counts are tighter), the value is not
   where they lose, and (1) is built for the map key alone.
2. **How rustc passes and returns the 16-byte enum.** If `Value`,
   `Option<Value>` or `Result<Value, Fault>` still goes through a hidden
   pointer, count the stores a result against today's 11. If they are not
   fewer, add helpers shaped like `Num` for the hot returns. Reopen candidate
   (2) only if those leave more than 5% of a losing program's instructions in
   copies of values. The table above is where that count starts: 5.8% to 17.4%
   at 24 bytes.
3. **What `clone` compiles to.** If `<Value as Clone>::clone` at 16 bytes is a
   jump table over eleven arms and not a test of `tag >= OWNS` and one
   increment, write it by hand as `copy_into` is. Called out of line it is up
   to 6.2% of a program today.
4. **Blocks and bytes a record made,** with `String` keys and with `Text`
   keys, on `trees`, `deltablue`, `richards` and `maps`, literal keys apart
   from keys that come from data. `json`'s keys come from data and stay one
   block each. If the blocks do not fall by the literal keys put, the key
   change is not worth its sites.
5. **How many map lookups hash a string that was hashed before,** on `maps`,
   `words`, `json` and cigo. Under a tenth, the hash slot stays empty and the
   hasher stays as it is. The prize: 25.0M of `maps`' instructions and 51.8M
   of `json`'s went to SipHash ([lua.md](lua.md), entry 2).
6. **How many copies native code hands to the `copy` helper are strings.** The
   census counts `mov` of a counted value and `loadk` of a string a program
   (study 11, entry 8, quotes the median: half of all `mov`). If strings are a
   large share in a body's loop, native code gets a guard and an inline
   increment at the count's offset. If not, it never learns the string's
   layout.
7. **Strings made, by length,** on the 25 programs and cigo. If over half are
   7 bytes or shorter, and they are not mostly map keys, which the key change
   stops allocating, candidate (4) at 16 is reopened.
8. **Bytes of registers a call touches,** at 24 and at 16, and the growth of
   the window apart from it: first-level misses on `fib` and the call-heavy
   programs. The window's 12,288 bytes are written only when the stack grows.

## Not settled

- **Whether `E514`'s byte count may change.** A script sees the same behavior
  on every engine, and the constant 24 keeps the count, at the price of a
  count that is no longer bytes. Four things the owner should know.
  `src/vm/tests.rs:9444` sets a ceiling of 100 values, which stops meaning 100
  registers under the constant. The count differs by target already, since
  `Value` has another size with narrower pointers (`src/value.rs:51-54`). No
  golden file pins a list's or a register's byte count
  (`tests/corpus/e514-ceiling.expect:2` is a string repeat). And the hint says
  `CIG_MAX_ALLOC=<bytes>` (`value.rs:559`).
- **Where `Text` lives:** a module of `cig-native`, beside `value` and
  `layout`, or a crate of its own, which lets a crate that forbids `unsafe`
  depend on the string without the loader.
- **The layout rustc gives the enum's results.** The `repr(C, u8)` enum fixes
  tag and payload, but not how `Option` and `Result` of it are laid out or
  passed. The assertions settle it for the pinned toolchain, and stay.
- **A capacity word for append in place** (entry 10). It is the
  string-building work's to settle ([lua.md](lua.md), entry 6). The header can
  take it without moving the value.
- **Whether a function's label and a chain's names** (`String` in `Chain` and
  `ChainStep`, `src/value.rs:62-72`) join `Text`. Nothing measured asks for
  it.
- **The rule for a value's padding.** A full-word tag store in native code is
  safe only while every reader of a tag reads one byte. Nothing states that as
  a rule in `cig_native::value`.
