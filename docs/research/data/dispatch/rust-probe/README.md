# What the pinned compiler says to two ways of dispatching

`rustc 1.99.1 (58cf8f9c3 2026-10-13)`, the toolchain `rust-toolchain.toml` names, on each file with
`rustc --edition 2021 FILE`:

- `become.rs`: `error[E0658]: `become` expression is experimental` (rust-lang/rust#112788), twice.
- `loopmatch.rs`: `error[E0658]: the `loop_match` attribute is an experimental feature` and the same for
  `const_continue` (rust-lang/rust#132306).

Neither is built into anything. They are here so the refusal can be asked for again on a later toolchain.
