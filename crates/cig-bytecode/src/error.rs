// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! The two error kinds this crate produces: a parse error (the bytes could
//! not be read as a module) and a verify error (the module reads, but
//! would not be safe to run). `cig` maps both to `E1050`: a damaged
//! program.

use core::fmt;

/// Why the bytes given to [`crate::parse_module`] are not a module. A
/// parser that reads bytes never panics on any input: every failing case
/// returns one of these variants instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    /// The file is shorter than its own header or truncates mid-field.
    Truncated {
        /// Which field or section was being read when the bytes ran out.
        at: &'static str,
        /// The byte offset reached.
        offset: usize,
    },
    /// The magic bytes at the start of the file are not `CIGB`.
    BadMagic,
    /// The format version is not one this parser knows. A later parser
    /// reads an earlier module; an earlier parser refuses a later one.
    BadVersion {
        /// The version the file claims.
        found: u16,
        /// The highest version this parser understands.
        supported: u16,
    },
    /// The header's flags are not zero. This revision defines no flag, so
    /// a module with one set is refused, not read with the flag ignored.
    BadFlags {
        /// The flags the header holds.
        flags: u16,
    },
    /// The BLAKE3 hash in the header does not match the hash of the
    /// payload: the file was cut short, edited, or had bytes appended.
    BadIntegrity,
    /// A field's value is a tag this format does not define (an opcode
    /// byte that is not an [`crate::Op`], a constant tag that is not one
    /// of the four, a function kind that is not main/pull/lambda).
    BadTag {
        /// Which field held the tag.
        at: &'static str,
        /// The tag's raw value.
        value: u32,
    },
    /// A count field claims more entries than the remaining bytes allow.
    /// A reader that trusted the count could allocate without bound.
    BadCount {
        /// Which section's count.
        at: &'static str,
        /// The count field's value.
        count: u32,
        /// The bytes left in the payload.
        remaining: usize,
    },
    /// A UTF-8 string's bytes are not valid UTF-8.
    BadString {
        /// Which string: a string-pool entry or a function's name.
        at: &'static str,
        /// The index in its table.
        index: u32,
    },
    /// A referenced index points past the end of its table. The verifier
    /// also checks this; the parser catches it when the reference is in
    /// the header or a global table that can be checked without the
    /// instruction stream.
    BadIndex {
        /// Which table.
        at: &'static str,
        /// The out-of-range value.
        index: u32,
        /// The table's length.
        len: usize,
    },
    /// The payload has bytes after the last declared section. A format
    /// with trailing data is a format a later reader cannot trust not to
    /// have meaning, so this parser refuses it.
    TrailingBytes {
        /// The byte offset where the trailing data starts.
        offset: usize,
    },
    /// An offset or a length is not where the layout puts it: a region of
    /// the head, a function's body or its line rows. Layout 2 has one
    /// place for every part, so the parser checks each against it.
    BadOffset {
        /// Which offset or length.
        at: &'static str,
        /// The function whose directory entry holds it, or
        /// [`crate::RESERVED_U32`] for the head.
        function: u32,
        /// The value the file holds.
        found: u64,
        /// The value the layout gives.
        expected: u64,
    },
    /// A byte the layout reserves (padding, or a reserved field) is not
    /// zero.
    BadPadding {
        /// Which padding.
        at: &'static str,
        /// Its offset in the module.
        offset: usize,
    },
    /// A line row's varint is longer than five bytes, not in its shortest
    /// form, or decodes to a value outside `u32`.
    BadVarint {
        /// The function whose line rows hold it.
        function: u32,
        /// Its offset in the module.
        offset: usize,
    },
    /// The directory does not describe a tree in pre-order: a parent that
    /// is not an earlier function on the path to the function before, or a
    /// child list that is not exactly the functions naming this one as
    /// their parent, in order.
    BadTree {
        /// The function whose entry is wrong.
        function: u32,
        /// Which rule: `parent`, `pre-order`, `child`, `child order`,
        /// `child count`.
        at: &'static str,
    },
    /// The nesting of child functions exceeded this reader's maximum
    /// depth. Catches a denial-of-service through recursion.
    TooDeep {
        /// The depth at which the limit tripped.
        depth: u32,
        /// The reader's maximum.
        max: u32,
    },
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseError::Truncated { at, offset } => {
                write!(f, "bytecode truncated at `{at}` (offset {offset})")
            }
            ParseError::BadMagic => f.write_str("bytecode magic is not `CIGB`"),
            ParseError::BadVersion { found, supported } => write!(
                f,
                "bytecode format version {found} is not supported (highest known: {supported})"
            ),
            ParseError::BadFlags { flags } => write!(
                f,
                "bytecode header flags {flags:#06x} are not zero (this revision defines none)"
            ),
            ParseError::BadIntegrity => f.write_str("bytecode integrity hash does not match"),
            ParseError::BadTag { at, value } => {
                write!(f, "bytecode has an unknown {at} tag {value:#x}")
            }
            ParseError::BadCount {
                at,
                count,
                remaining,
            } => {
                write!(
                    f,
                    "bytecode `{at}` claims {count} entries but only {remaining} bytes remain"
                )
            }
            ParseError::BadString { at, index } => {
                write!(f, "bytecode `{at}` string at index {index} is not UTF-8")
            }
            ParseError::BadIndex { at, index, len } => {
                write!(
                    f,
                    "bytecode `{at}` index {index} is past its table of length {len}"
                )
            }
            ParseError::TrailingBytes { offset } => {
                write!(
                    f,
                    "bytecode has trailing bytes after the last section (offset {offset})"
                )
            }
            ParseError::BadOffset {
                at,
                function,
                found,
                expected,
            } => {
                if *function == crate::RESERVED_U32 {
                    write!(
                        f,
                        "bytecode `{at}` is {found}, and the layout puts it at {expected}"
                    )
                } else {
                    write!(
                        f,
                        "bytecode `{at}` of fn{function} is {found}, and the layout puts it at {expected}"
                    )
                }
            }
            ParseError::BadPadding { at, offset } => {
                write!(f, "bytecode {at} at offset {offset} is not zero")
            }
            ParseError::BadVarint { function, offset } => write!(
                f,
                "bytecode line rows of fn{function} hold a bad varint at offset {offset}"
            ),
            ParseError::BadTree { function, at } => write!(
                f,
                "bytecode directory is not a tree in pre-order: `{at}` of fn{function}"
            ),
            ParseError::TooDeep { depth, max } => {
                write!(
                    f,
                    "bytecode's function nesting exceeded the limit: depth {depth} > {max}"
                )
            }
        }
    }
}

impl std::error::Error for ParseError {}

/// Why a module parsed but would not be safe to run. Every variant names
/// the rule from `docs/BYTECODE.md`'s verifier section and the function
/// (`fn`) and instruction offset (`pc`) where it failed, so the VM can
/// surface an `E1050` text in the form the issue names:
/// `the program's bytecode does not verify: <rule> at <fn>+<pc>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerifyError {
    /// An instruction's register operand is outside the function's
    /// declared register count.
    RegisterOutOfRange {
        /// The function this instruction lives in.
        func: u32,
        /// The instruction's pc.
        pc: u32,
        /// The register that is out of range.
        reg: u32,
        /// The function's register count.
        max: u32,
    },
    /// A range of registers (for a call, a list literal, a pack) runs
    /// past the end of the frame.
    RegisterRangeOutOfRange {
        /// The function this instruction lives in.
        func: u32,
        /// The instruction's pc.
        pc: u32,
        /// The first register of the range.
        base: u32,
        /// The count of registers in the range.
        count: u32,
        /// The function's register count.
        max: u32,
    },
    /// A constant-pool index points past the end of the pool.
    ConstOutOfRange {
        /// The function.
        func: u32,
        /// The pc.
        pc: u32,
        /// The index given.
        index: u32,
        /// The pool's length.
        max: u32,
    },
    /// A constant-pool index was used where a string constant was
    /// required (field names, method names, chain step names).
    ConstNotString {
        /// The function.
        func: u32,
        /// The pc.
        pc: u32,
        /// The index.
        index: u32,
    },
    /// A jump instruction targets an offset that is not inside the
    /// function's instruction stream or is not on an instruction
    /// boundary (jumps are always to the start of a 32-bit word in this
    /// format).
    JumpOutOfRange {
        /// The function.
        func: u32,
        /// The pc of the jump.
        pc: u32,
        /// The target pc.
        target: i64,
        /// The function's instruction count.
        len: u32,
    },
    /// A function-prototype index (`CLOSURE proto`) points past the end
    /// of the module's function table.
    FuncOutOfRange {
        /// The function this instruction lives in.
        func: u32,
        /// The pc.
        pc: u32,
        /// The index.
        index: u32,
        /// The module's function count.
        max: u32,
    },
    /// A `CALLF`'s `K` points past the function's `callees`.
    CalleeOutOfRange {
        /// The function this instruction lives in.
        func: u32,
        /// The pc.
        pc: u32,
        /// The index.
        index: u32,
        /// The table's length.
        max: u32,
    },
    /// An entry of a function's `callees` names a function the module does
    /// not have. Every entry is held to it, whether a `CALLF` names it or
    /// not, so a reader of the table needs no check of its own.
    CalleeNotInModule {
        /// The function whose table it is.
        func: u32,
        /// The entry.
        entry: u32,
        /// The module-wide index the entry holds.
        callee: u32,
        /// The module's function count.
        max: u32,
    },
    /// A `CALLF`'s argument count `B` is not the arity of the function it
    /// names. A call by index is made with no check at run time, so the
    /// count is held here; a call that may have the wrong count is a
    /// `CALL`, which raises `E401` when it is reached.
    CalleeArityMismatch {
        /// The function this instruction lives in.
        func: u32,
        /// The pc.
        pc: u32,
        /// The function called.
        callee: u32,
        /// The count the call gives.
        given: u32,
        /// The count the function takes.
        arity: u32,
    },
    /// A `CALLF` names a function that has upvalues. A call by index
    /// makes a frame with none: only a function that reads no variable
    /// of another can be called without its closure.
    CalleeHasUpvalues {
        /// The function this instruction lives in.
        func: u32,
        /// The pc.
        pc: u32,
        /// The function called.
        callee: u32,
        /// How many upvalues it has.
        upvalues: u32,
    },
    /// A `CALLF` names a function that is not a pull: the top level is
    /// entered once, by the run, and a lambda is a value.
    CalleeNotAPull {
        /// The function this instruction lives in.
        func: u32,
        /// The pc.
        pc: u32,
        /// The function called.
        callee: u32,
    },
    /// A list form's `L` (`CALLM.L`, `CALLB.L`, `INTERP.L`, `LISTOF`,
    /// `MAPOF`) points past the function's `lists`.
    ListOutOfRange {
        /// The function this instruction lives in.
        func: u32,
        /// The pc.
        pc: u32,
        /// The index.
        index: u32,
        /// The table's length.
        max: u32,
    },
    /// A list of the function's `lists` holds no operand, or more than
    /// [`crate::LIST_MOST`]. Every list is held to it, whether an
    /// instruction names it or not.
    ListBadLength {
        /// The function whose table it is.
        func: u32,
        /// The list.
        list: u32,
        /// How many operands it holds.
        len: u32,
        /// The most a list may hold.
        max: u32,
    },
    /// An operand of a list names a register past the function's
    /// `reg_count`. Every operand of every list is held to it.
    ListRegisterOutOfRange {
        /// The function whose table it is.
        func: u32,
        /// The list.
        list: u32,
        /// The operand's place in the list.
        operand: u32,
        /// The register.
        reg: u32,
        /// The frame's register count.
        max: u32,
    },
    /// An operand of a list names a constant past the function's pool.
    /// Every operand of every list is held to it.
    ListConstOutOfRange {
        /// The function whose table it is.
        func: u32,
        /// The list.
        list: u32,
        /// The operand's place in the list.
        operand: u32,
        /// The constant's index.
        index: u32,
        /// The pool's length.
        max: u32,
    },
    /// The list a `MAPOF` names is not a key and a value in turn with
    /// every key a string constant and no two keys equal. `why` names
    /// what failed: `odd-length`, `key-not-a-constant`,
    /// `key-not-a-string`, `key-twice`.
    MapofKeys {
        /// The function this instruction lives in.
        func: u32,
        /// The pc.
        pc: u32,
        /// The list.
        list: u32,
        /// Which rule failed, in one word.
        why: &'static str,
    },
    /// An upvalue index used by `GETUP`, `SETUP`, `CELLGET` or `CELLSET`
    /// points past the function's upvalue descriptor list.
    UpvalueOutOfRange {
        /// The function.
        func: u32,
        /// The pc.
        pc: u32,
        /// The index.
        index: u32,
        /// The function's upvalue count.
        max: u32,
    },
    /// A handler-table index (`TRY.ENTER`) points past the function's
    /// handler-table slice.
    HandlerOutOfRange {
        /// The function.
        func: u32,
        /// The pc of the `TRY.ENTER`.
        pc: u32,
        /// The index.
        index: u32,
        /// The function's handler count.
        max: u32,
    },
    /// A handler-table entry's pc range or its handler_pc is not inside
    /// the function, or the catch register is not in the frame, or the
    /// finally pc is not on an instruction boundary.
    HandlerBadRange {
        /// The function.
        func: u32,
        /// The handler index in the function's slice.
        handler: u32,
    },
    /// Two handler ranges overlap but neither contains the other.
    /// Handlers nest; they do not interleave.
    HandlerRangesInterleave {
        /// The function.
        func: u32,
        /// The outer handler in the function's slice.
        a: u32,
        /// The inner handler in the function's slice.
        b: u32,
    },
    /// The burn instructions do not fit the function's burn rows (its
    /// region rows that name a region): the rows interleave or share a
    /// start, a row does not start with its own `BURN.ENTER` or runs off
    /// its end, a `BURN.ENTER` lies outside every row of its region, a
    /// run of `BURN.LEAVE`s leaves more burns than there are rows around
    /// it, or a jump or a handler lands inside a row from outside it.
    BurnUnbalanced {
        /// The function.
        func: u32,
        /// The pc where the rule failed.
        pc: u32,
        /// Which rule, in one word: `rows-interleave`,
        /// `row-without-enter`, `row-falls-out`, `enter-outside-row`,
        /// `leave-outside-row` or `jump-into-row`.
        why: &'static str,
    },
    /// A `BURN.ENTER`'s class operand is not its region's class.
    BurnClassMismatch {
        /// The function.
        func: u32,
        /// The pc of the `BURN.ENTER`.
        pc: u32,
    },
    /// The verifier's main rule (V4/T1-T3): a `BURN.OP` sits outside
    /// every `BURN.ENTER`/`BURN.LEAVE` range in its function, and the
    /// function is not marked `requires_burn`.
    BurnOpOutsideRegion {
        /// The function.
        func: u32,
        /// The pc of the `BURN.OP`.
        pc: u32,
    },
    /// A region-table row names a region id past the end of the
    /// module's region table.
    RegionOutOfRange {
        /// The function.
        func: u32,
        /// The row index in the function's region table.
        row: u32,
        /// The region id.
        index: u32,
        /// The module's region count.
        max: u32,
    },
    /// A region-table row's pc bounds are not inside the function, or
    /// end < start.
    RegionBadRange {
        /// The function.
        func: u32,
        /// The row index.
        row: u32,
    },
    /// A call's operand that encodes an argument count exceeds the
    /// fixed arity the function or builtin advertises. (For builtins,
    /// checked against the K-string callee name only if the catalogue
    /// index is out of range; the real catalogue arity is enforced by
    /// the VM at a lower cost than reading a catalogue here.)
    CallArityTooHigh {
        /// The function.
        func: u32,
        /// The pc of the call.
        pc: u32,
        /// The count given.
        given: u32,
        /// The maximum for that opcode's A register plus arg range to
        /// still fit in the frame.
        max: u32,
    },
    /// The function's instruction stream ends on an instruction that is
    /// not a terminator (`RET`, `TAILCALL`, `THROW`, or an unconditional
    /// `JMP` to another in-range pc). A function must terminate on
    /// every path; the simple check is that the last instruction is one
    /// of these.
    NotTerminated {
        /// The function.
        func: u32,
    },
    /// A line-table row names a pc past the end of the function's
    /// instructions, or two rows are not in strictly ascending pc
    /// order.
    LineTableBadRow {
        /// The function.
        func: u32,
        /// The row index.
        row: u32,
    },
    /// A function's `arity` field is greater than its `reg_count`: the
    /// parameters cannot all fit in the frame.
    ArityExceedsRegCount {
        /// The function.
        func: u32,
    },
    /// An instruction uses the `WIDE` prefix but is the last instruction
    /// in the function (the prefix has no instruction to extend), or is
    /// followed by another `WIDE`.
    WideDangling {
        /// The function.
        func: u32,
        /// The pc of the dangling `WIDE`.
        pc: u32,
    },
    /// An instruction's opcode byte is not one of the defined
    /// [`crate::Op`] values. The parser accepts any 32-bit word; the
    /// verifier catches an unknown opcode here.
    BadOpcode {
        /// The function.
        func: u32,
        /// The pc of the offending instruction.
        pc: u32,
        /// The raw opcode byte.
        byte: u8,
    },
    /// A jump, handler, region or line reference points at a pc that
    /// is not the first word of an instruction (it points at the
    /// second word of a `WIDE` pair, or past the end of the function).
    MidPairReference {
        /// The function.
        func: u32,
        /// Which field held the bad pc.
        at: &'static str,
        /// The offending pc.
        pc: u32,
    },
    /// A function has no instructions. The termination rule needs at
    /// least one.
    EmptyFunction {
        /// The function.
        func: u32,
    },
    /// A function's `reg_count` is larger than the widest register
    /// operand can address (16 bits with a `WIDE` prefix, so
    /// `reg_count` must be `<= 65_536`).
    FrameTooLarge {
        /// The function.
        func: u32,
        /// The requested `reg_count`.
        reg_count: u32,
        /// The maximum.
        max: u32,
    },
    /// A child function's upvalue captures a parent register or a
    /// parent upvalue whose index is past the parent's bounds, or the
    /// module's top-level function declares an upvalue (it has no
    /// parent).
    UpvalueCaptureOutOfRange {
        /// The child function.
        func: u32,
        /// The index in the child's upvalue list.
        upvalue: u32,
        /// The parent bound (parent's `reg_count` for a parent-local
        /// capture, or parent's upvalue count for a parent-upvalue
        /// capture, or `0` for the top-level function).
        max: u32,
    },
    /// A cycle in the function's control flow passes no `steps` that
    /// charges the step budget (`Bx >= 1`), so a run could go round it
    /// without ever meeting `--max-steps`.
    UnchargedCycle {
        /// The function.
        func: u32,
        /// The lowest pc on the cycle.
        pc: u32,
    },
    /// An instruction reads a register no run may read there: on some
    /// way to it, the register's value is undefined and nothing writes it
    /// first. The one case is a call's: after `call A, B, C` every
    /// register past its result row (`R(A+C+1)` and up) is undefined,
    /// because the callee's frame starts at `R(A+1)`; after `callf A, B,
    /// K`, whose row is `R(A)` alone, `R(A+1)` and up. A register a list
    /// form reads through its list is a read like any other.
    ReadBeforeWrite {
        /// The function.
        func: u32,
        /// The pc of the read.
        pc: u32,
        /// The register read.
        reg: u32,
        /// Which case left it undefined, in one word: `after-call`.
        why: &'static str,
        /// The pc of the instruction that left it undefined.
        at: u32,
    },
    /// The function nesting exceeded the verifier's maximum depth.
    /// The parser enforces the same limit on the wire.
    NestedTooDeep {
        /// The depth at which the limit tripped.
        depth: u32,
        /// The maximum.
        max: u32,
    },
}

impl VerifyError {
    /// The rule's short name, for the `E1050` message. Matches the
    /// bullet names in `docs/BYTECODE.md`'s verifier section.
    pub fn rule(&self) -> &'static str {
        match self {
            VerifyError::RegisterOutOfRange { .. }
            | VerifyError::RegisterRangeOutOfRange { .. } => "register-out-of-range",
            VerifyError::ConstOutOfRange { .. } => "const-out-of-range",
            VerifyError::ConstNotString { .. } => "const-not-string",
            VerifyError::JumpOutOfRange { .. } => "jump-out-of-range",
            VerifyError::FuncOutOfRange { .. } => "func-out-of-range",
            VerifyError::CalleeOutOfRange { .. } => "callee-out-of-range",
            VerifyError::CalleeNotInModule { .. } => "callee-not-in-module",
            VerifyError::CalleeArityMismatch { .. } => "callee-arity-mismatch",
            VerifyError::CalleeHasUpvalues { .. } => "callee-has-upvalues",
            VerifyError::CalleeNotAPull { .. } => "callee-not-a-pull",
            VerifyError::ListOutOfRange { .. } => "list-out-of-range",
            VerifyError::ListBadLength { .. } => "list-bad-length",
            VerifyError::ListRegisterOutOfRange { .. } => "list-register-out-of-range",
            VerifyError::ListConstOutOfRange { .. } => "list-const-out-of-range",
            VerifyError::MapofKeys { .. } => "mapof-keys",
            VerifyError::UpvalueOutOfRange { .. } => "upvalue-out-of-range",
            VerifyError::HandlerOutOfRange { .. } => "handler-out-of-range",
            VerifyError::HandlerBadRange { .. } => "handler-bad-range",
            VerifyError::HandlerRangesInterleave { .. } => "handler-ranges-interleave",
            VerifyError::BurnUnbalanced { .. } => "burn-unbalanced",
            VerifyError::BurnClassMismatch { .. } => "burn-class-mismatch",
            VerifyError::BurnOpOutsideRegion { .. } => "burn-op-outside-region",
            VerifyError::RegionOutOfRange { .. } => "region-out-of-range",
            VerifyError::RegionBadRange { .. } => "region-bad-range",
            VerifyError::CallArityTooHigh { .. } => "call-arity-too-high",
            VerifyError::NotTerminated { .. } => "not-terminated",
            VerifyError::LineTableBadRow { .. } => "line-table-bad-row",
            VerifyError::ArityExceedsRegCount { .. } => "arity-exceeds-reg-count",
            VerifyError::WideDangling { .. } => "wide-dangling",
            VerifyError::BadOpcode { .. } => "bad-opcode",
            VerifyError::MidPairReference { .. } => "mid-pair-reference",
            VerifyError::EmptyFunction { .. } => "empty-function",
            VerifyError::FrameTooLarge { .. } => "frame-too-large",
            VerifyError::UpvalueCaptureOutOfRange { .. } => "upvalue-capture-out-of-range",
            VerifyError::UnchargedCycle { .. } => "uncharged-cycle",
            VerifyError::ReadBeforeWrite { .. } => "read-before-write",
            VerifyError::NestedTooDeep { .. } => "nested-too-deep",
        }
    }

    /// Which function the error is in, when the error carries one.
    pub fn func(&self) -> Option<u32> {
        match self {
            VerifyError::RegisterOutOfRange { func, .. }
            | VerifyError::RegisterRangeOutOfRange { func, .. }
            | VerifyError::ConstOutOfRange { func, .. }
            | VerifyError::ConstNotString { func, .. }
            | VerifyError::JumpOutOfRange { func, .. }
            | VerifyError::FuncOutOfRange { func, .. }
            | VerifyError::CalleeOutOfRange { func, .. }
            | VerifyError::CalleeNotInModule { func, .. }
            | VerifyError::CalleeArityMismatch { func, .. }
            | VerifyError::CalleeHasUpvalues { func, .. }
            | VerifyError::CalleeNotAPull { func, .. }
            | VerifyError::ListOutOfRange { func, .. }
            | VerifyError::ListBadLength { func, .. }
            | VerifyError::ListRegisterOutOfRange { func, .. }
            | VerifyError::ListConstOutOfRange { func, .. }
            | VerifyError::MapofKeys { func, .. }
            | VerifyError::UpvalueOutOfRange { func, .. }
            | VerifyError::HandlerOutOfRange { func, .. }
            | VerifyError::HandlerBadRange { func, .. }
            | VerifyError::HandlerRangesInterleave { func, .. }
            | VerifyError::BurnUnbalanced { func, .. }
            | VerifyError::BurnClassMismatch { func, .. }
            | VerifyError::BurnOpOutsideRegion { func, .. }
            | VerifyError::RegionOutOfRange { func, .. }
            | VerifyError::RegionBadRange { func, .. }
            | VerifyError::CallArityTooHigh { func, .. }
            | VerifyError::NotTerminated { func }
            | VerifyError::LineTableBadRow { func, .. }
            | VerifyError::ArityExceedsRegCount { func }
            | VerifyError::WideDangling { func, .. }
            | VerifyError::BadOpcode { func, .. }
            | VerifyError::MidPairReference { func, .. }
            | VerifyError::EmptyFunction { func }
            | VerifyError::FrameTooLarge { func, .. }
            | VerifyError::UpvalueCaptureOutOfRange { func, .. }
            | VerifyError::UnchargedCycle { func, .. }
            | VerifyError::ReadBeforeWrite { func, .. } => Some(*func),
            VerifyError::NestedTooDeep { .. } => None,
        }
    }

    /// Which pc the error is at, when the error carries one.
    pub fn pc(&self) -> Option<u32> {
        match self {
            VerifyError::RegisterOutOfRange { pc, .. }
            | VerifyError::RegisterRangeOutOfRange { pc, .. }
            | VerifyError::ConstOutOfRange { pc, .. }
            | VerifyError::ConstNotString { pc, .. }
            | VerifyError::JumpOutOfRange { pc, .. }
            | VerifyError::FuncOutOfRange { pc, .. }
            | VerifyError::CalleeOutOfRange { pc, .. }
            | VerifyError::CalleeArityMismatch { pc, .. }
            | VerifyError::CalleeHasUpvalues { pc, .. }
            | VerifyError::CalleeNotAPull { pc, .. }
            | VerifyError::ListOutOfRange { pc, .. }
            | VerifyError::MapofKeys { pc, .. }
            | VerifyError::UpvalueOutOfRange { pc, .. }
            | VerifyError::HandlerOutOfRange { pc, .. }
            | VerifyError::BurnUnbalanced { pc, .. }
            | VerifyError::BurnClassMismatch { pc, .. }
            | VerifyError::BurnOpOutsideRegion { pc, .. }
            | VerifyError::CallArityTooHigh { pc, .. }
            | VerifyError::WideDangling { pc, .. }
            | VerifyError::BadOpcode { pc, .. }
            | VerifyError::MidPairReference { pc, .. }
            | VerifyError::UnchargedCycle { pc, .. }
            | VerifyError::ReadBeforeWrite { pc, .. } => Some(*pc),
            _ => None,
        }
    }
}

impl fmt::Display for VerifyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let rule = self.rule();
        if let VerifyError::ReadBeforeWrite {
            func,
            pc,
            reg,
            why,
            at,
        } = self
        {
            return write!(
                f,
                "{rule} at fn{func}+{pc}: R{reg} is undefined ({why} at fn{func}+{at})"
            );
        }
        match (self.func(), self.pc()) {
            (Some(func), Some(pc)) => write!(f, "{rule} at fn{func}+{pc}"),
            (Some(func), None) => write!(f, "{rule} in fn{func}"),
            (None, Some(pc)) => write!(f, "{rule} at pc {pc}"),
            (None, None) => f.write_str(rule),
        }
    }
}

impl std::error::Error for VerifyError {}
