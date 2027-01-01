# cig-cold

What a release of cig never runs in its training is packed in the file, and comes out when somebody
comes there.

More than half of cig's code is for what hardly any run does: a command that is asked for once a
month, a message about a rare mistake, the other half of a function that never failed while the
release was trained. A release puts all of that into one piece (`scripts/start_first.py`).
`scripts/pack_cold.py` takes that piece out of the linked file, and what the unwinder reads when
something panics, and puts both back packed: cig is two thirds of its size, and so is each program
that `cigcompile build` makes, since cig is part of it.

- **A start costs the same.** It never comes there.
- **The first step into a block of 64 KB costs about a tenth of a millisecond.** The processor faults,
  the handler in this crate unpacks the block, and the instruction runs again.
- **No page can ever be written and run.** A block is unpacked into new memory, whose rights change
  before it's moved to its place, or into a file in memory where a system doesn't allow that.
- **The handler takes nothing from the heap and waits for no lock**, so it can be entered anywhere, by
  two threads at once and in the child of a `fork`.

A binary takes it with one line at the root of its `main.rs`:

```rust
cig_cold::take!();
```

It does something on 64-bit Linux with musl, and only in a binary that `pack_cold.py` has been over.
`examples/steps.rs` is a program for the test of that script (`scripts/test-release-scripts.py`).
