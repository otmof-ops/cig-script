// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2
//! Stage B's lowering (cig-compile#31), first part: CIR to the register bytecode,
//! verified, loaded and run in the cig runtime's VM, and held to the
//! tree-walker.

#[path = "lower/burns.rs"]
mod burns;
#[path = "lower/gen.rs"]
#[allow(dead_code)]
mod gen;
use burns::burn_corpus;

use cigscript::burn::{Kernel, Mode};
use cigscript::cig_bytecode::{verify_module, Module};
use cigscript::diagnostics::Diagnostic;
use cigscript::interp::Interp;
use cigscript::lower::bc::{self, CompileError, Error};
use cigscript::lower::cir::ir::{
    Block, BurnNode, Const, FuncId, Kind, MapKey, OpKind, Piece, RegionId, ShortOp, StepSite,
    TryId, ValueId, VarId,
};
use cigscript::lower::cir::pass::{self, Pass};
use cigscript::syntax::ast::{AssignOp, BinOp, BurnClass, UnOp};
use cigscript::syntax::span::Span;
use cigscript::value::Effect;
use std::cell::RefCell;
use std::rc::Rc;

// ----- running both ways ---------------------------------------------------------

/// What a run left: the bytes it printed (`exhale`) and wrote to the
/// error stream (`log`), and how it ended: cleanly, with an `exit` code,
/// or with the error's code, message, hint, line and column.
#[derive(Debug, PartialEq)]
struct Outcome {
    printed: String,
    logged: String,
    exit: Option<i32>,
    end: Option<Stop>,
}

/// An error's code, message, hint, line and column.
type Stop = (String, String, Option<String>, Option<u32>, Option<u32>);

/// One of the interpreter's streams, kept for the comparison.
#[derive(Clone, Default)]
struct Stream(Rc<RefCell<Vec<u8>>>);

impl std::io::Write for Stream {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

struct Run {
    interp: Interp,
    out: Stream,
    err: Stream,
}

fn interp(max_steps: u64) -> Run {
    let (out, err) = (Stream::default(), Stream::default());
    let mut i = Interp::new(Kernel::ephemeral(Mode::Run));
    i.out = Box::new(out.clone());
    i.err = Box::new(err.clone());
    i.set_max_steps(max_steps);
    // `args`, read as a value by the prelude programs.
    i.set_args(&["one".to_string(), "two".to_string()]);
    Run {
        interp: i,
        out,
        err,
    }
}

fn outcome(r: Result<(), Diagnostic>, run: &Run) -> (Outcome, u64) {
    let exit = run.interp.exit_requested;
    let text = |s: &Stream| String::from_utf8_lossy(&s.0.borrow()).into_owned();
    (
        Outcome {
            printed: text(&run.out),
            logged: text(&run.err),
            exit,
            // `exit()` stops the tree-walker cleanly and the VM with the
            // request recorded: both are the exit, not an error.
            end: r
                .err()
                .filter(|_| exit.is_none())
                .map(|d| (d.code.to_string(), d.message, d.hint, d.line, d.col)),
        },
        run.interp.steps(),
    )
}

/// The tree-walker, as `cig run` runs a script, and the steps it counted.
fn tree_walker(src: &str, max_steps: u64) -> (Outcome, u64) {
    let program = cigscript::syntax::parse(src).expect("parses");
    let mut run = interp(max_steps);
    let r = run.interp.run_program(&program);
    outcome(r, &run)
}

/// The VM, through its public entry points: `verify_module`, `vm::load`,
/// `vm::run`. A script has no top-level `snuff`, so the top level leaves
/// null, or the map of the names it declares; what it computed comes out
/// through `exhale`, which both write through the interpreter's one
/// writer.
fn vm(m: &Module, max_steps: u64) -> (Outcome, u64) {
    let verified = verify_module(m).unwrap_or_else(|e| panic!("does not verify: {e}"));
    let program =
        cigscript::vm::load(verified).unwrap_or_else(|e| panic!("does not load: {}", e.message));
    let mut run = interp(max_steps);
    let r = cigscript::vm::run(&mut run.interp, &program).map(|v| {
        assert!(
            matches!(v.type_name(), "null" | "map"),
            "the top level leaves null or its names: {}",
            v.repr()
        );
    });
    outcome(r, &run)
}

/// The tree-walker recurses on the native stack: deep recursion needs
/// more than a test thread's default.
fn big_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(512 << 20)
        .spawn(f)
        .expect("a thread")
        .join()
        .expect("the run does not panic")
}

fn compile(src: &str, level: u8) -> Module {
    match bc::compile(src, "t.cig", &pass::level(level)) {
        Ok(m) => m,
        Err(CompileError::Bytecode(e)) => panic!("-O{level}: {e}\n{src}"),
        Err(e) => panic!("-O{level}: {e:?}\n{src}"),
    }
}

// ----- the corpus -------------------------------------------------------------------

/// Small programs inside what the lowering covers. Each prints what it
/// computed with `exhale`, or stops on an error first.
fn corpus() -> Vec<(String, String)> {
    let mut c: Vec<(String, String)> = Vec::new();
    let mut add = |name: &str, src: &str| c.push((name.to_string(), src.to_string()));

    // Arithmetic at the i64 edges, and division by zero.
    add(
        "max-plus-one",
        "roll a = 9223372036854775807\nroll b = 1\nexhale a + b\n",
    );
    add(
        "min-minus-one",
        "roll a = -9223372036854775807 - 1\nroll b = 1\nexhale a - b\n",
    );
    add(
        "min-negated",
        "roll a = -9223372036854775807 - 1\nexhale -a\n",
    );
    add("mul-overflow", "roll a = 3037000500\nexhale a * a\n");
    add("mul-edge", "roll a = 3037000499\nexhale a * a\n");
    add(
        "min-div-minus-one",
        "roll a = -9223372036854775807 - 1\nroll b = -1\nexhale a / b\n",
    );
    add(
        "min-mod-minus-one",
        "roll a = -9223372036854775807 - 1\nroll b = -1\nexhale a % b\n",
    );
    add("div-zero", "roll a = 7\nroll b = 0\nexhale a / b\n");
    add("mod-zero", "roll a = 7\nroll b = 0\nexhale a % b\n");
    add(
        "float-div-zero",
        "roll a = 7.0\nroll b = 0.0\nexhale a / b\n",
    );
    add("int-div", "roll a = -7\nroll b = 2\nexhale a / b\n");
    add("int-mod", "roll a = -7\nroll b = 2\nexhale a % b\n");
    add("mixed", "roll a = 7\nroll b = 2.5\nexhale a * b - a / b\n");
    add("strings", "roll a = \"ci\"\nroll b = \"g\"\nexhale a + b\n");
    add("str-plus-int", "roll a = \"n\"\nroll b = 1\nexhale a + b\n");
    add(
        "big-constant",
        "roll a = 123456789012\nroll b = 40000\nexhale a + b - 70000\n",
    );
    add(
        "compound",
        "roll a = 10\na += 5\na -= 3\na *= 4\na /= 6\nexhale a\n",
    );

    // Every comparison across types.
    let operands = [
        "1", "2", "-3", "2.5", "0.0", "\"a\"", "\"b\"", "true", "false", "null",
    ];
    for (i, x) in operands.iter().enumerate() {
        for (j, y) in operands.iter().enumerate() {
            for op in ["==", "!=", "<", "<=", ">", ">="] {
                add(
                    &format!("cmp-{i}-{op}-{j}"),
                    &format!("roll x = {x}\nroll y = {y}\nexhale x {op} y\n"),
                );
            }
        }
    }
    add(
        "nan",
        "roll z = 0.0\nroll n = z / z\nroll o = 1.0\nexhale n < o\n",
    );
    add("not", "roll t = 0\nexhale not t\n");

    // Short-circuit logic and `??`.
    add(
        "short",
        "roll a = false and int(\"x\")\nroll b = true or int(\"x\")\nroll c = null ?? 3\nroll d = 4 ?? int(\"x\")\nroll e = 0 and 1\nroll f = \"\" or \"s\"\nroll g = 1 and 2\nroll h = false or null\nexhale str(a) + str(b) + str(c) + str(d) + str(e) + f + str(g) + str(h)\n",
    );

    // Nested `if`.
    add(
        "nested-if",
        "roll n = 0\nroll i = 0\nwhile i < 12 {\n  i += 1\n  if i % 2 == 0 {\n    if i % 3 == 0 {\n      n += 100\n    } else if i % 4 == 0 {\n      n += 10\n    } else {\n      n += 1\n    }\n  } else if i > 9 {\n    n -= 1\n  }\n}\nexhale n\n",
    );

    // `while` with `break` and `continue`, nested.
    add(
        "while-break-continue",
        "roll total = 0\nroll i = 0\nwhile i < 20 {\n  i += 1\n  if i == 3 {\n    continue\n  }\n  roll j = 0\n  while true {\n    j += 1\n    if j > i {\n      break\n    }\n    if j % 2 == 0 {\n      continue\n    }\n    total += j\n  }\n  if i == 15 {\n    break\n  }\n}\nexhale total\n",
    );
    add(
        "while-false",
        "roll n = 0\nwhile n > 0 {\n  n -= 1\n}\nexhale n\n",
    );

    // Pulls, lambdas, `snuff`, recursion (a pull that calls itself
    // through a parameter: one that names itself captures itself).
    add(
        "pulls",
        "pull add(a, b) {\n  snuff a + b\n}\npull none() {\n  roll x = 1\n}\nstick sq = pack(x) => x * x\nexhale str(add(sq(3), 4)) + str(none())\n",
    );
    add(
        "fact",
        "pull fact(self, n) {\n  if n <= 1 {\n    snuff 1\n  }\n  snuff n * self(self, n - 1)\n}\nexhale fact(fact, 20)\n",
    );
    add(
        "fact-overflow",
        "pull fact(self, n) {\n  if n <= 1 {\n    snuff 1\n  }\n  snuff n * self(self, n - 1)\n}\nexhale fact(fact, 25)\n",
    );
    add(
        "fib",
        "pull fib(self, n) {\n  if n < 2 {\n    snuff n\n  }\n  snuff self(self, n - 1) + self(self, n - 2)\n}\nexhale fib(fib, 10)\n",
    );
    add(
        "deep",
        "pull down(self, n) {\n  if n == 0 {\n    snuff 0\n  }\n  snuff 1 + self(self, n - 1)\n}\nexhale down(down, 3000)\n",
    );
    add(
        "too-deep",
        "pull down(self, n) {\n  if n == 0 {\n    snuff 0\n  }\n  snuff 1 + self(self, n - 1)\n}\nexhale down(down, 5000)\n",
    );
    add(
        "callee-type-error",
        "pull f(a) {\n  roll b = a * 2\n  snuff b + \"x\"\n}\nroll i = 0\nwhile i < 3 {\n  i += 1\n}\nexhale f(i)\n",
    );
    add(
        "arity",
        "pull f(a, b) {\n  snuff a\n}\nroll g = f\nexhale g(1)\n",
    );
    add("call-a-number", "roll g = 3\nexhale g(1)\n");
    add(
        "loop-in-callee",
        "pull spin(n) {\n  roll i = 0\n  while i < n {\n    i += 1\n  }\n  snuff i\n}\nroll t = 0\nroll k = 0\nwhile k < 4 {\n  k += 1\n  t += spin(k)\n}\nexhale t\n",
    );
    add(
        "early-snuff-in-loop",
        "pull find(n) {\n  roll i = 0\n  while true {\n    i += 1\n    if i * i > n {\n      snuff i\n    }\n  }\n}\nexhale find(50) + find(1000)\n",
    );
    add(
        "top-level-break-in-loop",
        "roll i = 0\nwhile true {\n  i += 1\n  if i == 7 {\n    exhale i\n    break\n  }\n}\n",
    );
    add(
        "nested-pull",
        "pull outer(a) {\n  pull inner(b) {\n    snuff b + 1\n  }\n  snuff inner(a) * 2\n}\nexhale outer(20)\n",
    );

    // Builtin calls, and their errors.
    add(
        "builtins",
        "roll a = str(12)\nroll b = len(a)\nroll c = int(\"41\")\nroll d = type_of(2.5)\nexhale a + str(b) + str(c + 1) + d\n",
    );
    add("builtin-arity", "roll a = len()\nexhale a\n");
    add("builtin-error", "roll a = int(\"x\")\nexhale a\n");
    add(
        "assert",
        "roll n = 2\nassert(n == 3, \"n is not three\")\nexhale n\n",
    );

    // Nothing to say.
    add("silent", "roll n = 1\nn += 1\n");
    // ----- closures that capture, and named recursion -----
    add("fib-by-name", "pull fib(n) {\n  if n < 2 {\n    snuff n\n  }\n  snuff fib(n - 1) + fib(n - 2)\n}\nexhale fib(15)\n");
    add("mutual", "pull even(n) {\n  if n == 0 {\n    snuff true\n  }\n  snuff odd(n - 1)\n}\npull odd(n) {\n  if n == 0 {\n    snuff false\n  }\n  snuff even(n - 1)\n}\nexhale even(10), odd(7), even(3)\n");
    add("deep-by-name", "pull down(n) {\n  if n == 0 {\n    snuff 0\n  }\n  snuff 1 + down(n - 1)\n}\nexhale down(5000)\n");
    add("counter", "pull make() {\n  roll n = 0\n  snuff pack() {\n    n += 1\n    snuff n\n  }\n}\nstick a = make()\nstick b = make()\nexhale a(), a(), b(), a()\n");
    add("per-turn-for", "roll fs = []\nfor i in 0..3 {\n  fs.push(pack() => i)\n}\nfor f in fs {\n  exhale f()\n}\n");
    add("per-turn-for-list", "roll fs = []\nfor s in [\"a\", \"b\"] {\n  fs.push(pack() => s + s)\n}\nexhale fs[0](), fs[1]()\n");
    add("per-turn-while", "roll fs = []\nroll k = 0\nwhile k < 3 {\n  roll j = k * 10\n  fs.push(pack() => j)\n  k += 1\n}\nexhale fs[0](), fs[1](), fs[2]()\n");
    add("shared-before-loop", "roll fs = []\nroll n = 0\nwhile n < 3 {\n  fs.push(pack() => n)\n  n += 1\n}\nexhale fs[0](), fs[2]()\n");
    add("three-levels", "pull outer(a) {\n  roll b = a * 2\n  pull mid(c) {\n    snuff pack(d) => a + b + c + d\n  }\n  snuff mid(100)\n}\nstick f = outer(1)\nexhale f(1000)\n");
    add("captured-param", "pull adder(x) {\n  snuff pack(y) => x + y\n}\nstick add5 = adder(5)\nexhale add5(1), adder(10)(2)\n");
    add("closure-writes", "roll total = 0\nstick bump = pack(x) {\n  total += x\n  snuff total\n}\nbump(3)\nbump(4)\nexhale total\n");
    add("nested-pulls-call-each-other", "pull run(n) {\n  pull a(x) {\n    if x <= 0 {\n      snuff 0\n    }\n    snuff b(x - 1) + 1\n  }\n  pull b(x) {\n    snuff a(x - 1) + n\n  }\n  snuff a(6)\n}\nexhale run(10)\n");
    add("callback", "roll seen = 0\nroll ys = [1, 2, 3].map(pack(x) {\n  seen += 1\n  snuff x * seen\n})\nexhale ys, seen\n");
    add(
        "callback-error",
        "roll ys = [1, \"a\"].map(pack(x) => x * 2)\nexhale ys\n",
    );
    add(
        "pull-as-value",
        "pull twice(x) {\n  snuff x * 2\n}\nexhale [1, 2].map(twice)\n",
    );
    // ----- lists and maps -----
    add("literals", "roll xs = [1, \"two\", [3, 4], {k: null}]\nroll m = {a: 1, \"b c\": [2], d: {e: true}}\nexhale xs, m\nexhale xs[2][1], m.d.e, m[\"b c\"][0]\n");
    add(
        "negative-index",
        "roll xs = [1, 2, 3]\nroll s = \"héllo\"\nexhale xs[-1], s[1], s[-1]\n",
    );
    add("index-past-end", "roll xs = [1, 2]\nexhale xs[5]\n");
    add("string-index-past-end", "roll s = \"ab\"\nexhale s[9]\n");
    add(
        "index-type",
        "roll xs = [1, 2]\nroll k = \"a\"\nexhale xs[k]\n",
    );
    add("map-key-type", "roll m = {a: 1}\nroll k = 1\nexhale m[k]\n");
    add("index-into-int", "roll n = 5\nexhale n[0]\n");
    add("missing-key-index", "roll m = {a: 1}\nexhale m[\"b\"]\n");
    add("missing-member", "roll m = {a: 1}\nexhale m.b\n");
    add("member-of-null", "roll m = null\nexhale m.b\n");
    add("member-of-int", "roll m = 3\nexhale m.b\n");
    add("safe-member", "roll m = {a: 1, n: null}\nroll z = null\nroll s = \"x\"\nexhale m?.a, m?.b, m?.n, z?.a\nexhale s?.a\n");
    add(
        "safe-member-shadowed",
        "roll m = {keys: 1, contains: 2, a: 3}\nexhale m?.a, m?.keys, m?.zz\n",
    );
    add("stores", "roll xs = [1, 2, 3]\nroll m = {a: 1}\nxs[0] = 9\nxs[-1] += 10\nm[\"b\"] = 2\nm.c = 3\nm.a += 5\nm[\"b\"] *= 7\nexhale xs, m\n");
    add("store-past-end", "roll xs = [1]\nxs[3] = 1\n");
    add(
        "store-index-type",
        "roll xs = [1]\nroll k = \"a\"\nxs[k] = 1\n",
    );
    add("store-map-key-type", "roll m = {}\nroll k = 2\nm[k] = 1\n");
    add("store-into-int", "roll n = 4\nroll k = 0\nn[k] = 1\n");
    add(
        "store-into-string",
        "roll s = \"ab\"\nroll k = 0\ns[k] = \"x\"\n",
    );
    add(
        "compound-into-string",
        "roll s = \"ab\"\nroll k = 0\ns[k] += \"x\"\n",
    );
    add("compound-missing-key", "roll m = {a: 1}\nm[\"b\"] += 1\n");
    add("compound-missing-member", "roll m = {a: 1}\nm.b += 1\n");
    add("compound-past-end", "roll xs = [1]\nxs[2] -= 1\n");
    add("compound-type", "roll xs = [\"a\"]\nxs[0] -= 1\n");
    add("set-member-on-int", "roll n = 1\nn.k = 2\n");
    add("compound-member-on-int", "roll n = 1\nn.k += 2\n");
    add(
        "member-compound-type",
        "roll m = {a: \"s\"}\nm.a *= \"t\"\n",
    );
    add(
        "dynamic-keys",
        "roll k = \"x\"\nroll n = 7\nroll m = {[k]: 1, [n]: 2, plain: 3}\nexhale m\n",
    );
    add(
        "dynamic-key-type",
        "roll f = 1.5\nroll m = {[f]: 1}\nexhale m\n",
    );
    add(
        "aliasing",
        "roll a = [1]\nroll b = a\nb.push(2)\nroll m = {l: a}\nm.l.push(3)\nexhale a, b, m\n",
    );
    // ----- for -----
    add("for-range", "roll t = 0\nfor i in 0..10 {\n  if i == 3 {\n    continue\n  }\n  if i == 8 {\n    break\n  }\n  t += i\n}\nexhale t\n");
    add("for-range-empty-and-back", "roll n = 0\nfor i in 5..5 {\n  n += 1\n}\nfor i in 5..2 {\n  n += 10\n}\nfor i in -3..-1 {\n  n += i\n}\nexhale n\n");
    add(
        "for-range-bounds",
        "roll a = 2\nroll b = a * 3\nfor i in a..b {\n  i = 100\n  exhale i\n}\n",
    );
    add(
        "for-range-float",
        "roll t = 0\nfor i in 1..2.5 {\n  t += i\n}\n",
    );
    add(
        "for-range-too-big",
        "roll t = 0\nfor i in 0..100000000 {\n  t += i\n}\n",
    );
    add("for-nested", "roll t = 0\nfor i in 0..4 {\n  for j in 0..i {\n    if j == 2 {\n      break\n    }\n    t += i * j\n  }\n}\nexhale t\n");
    add("for-list-map-text", "roll out = []\nfor x in [1, [2], null] {\n  out.push(x)\n}\nfor k in {b: 1, a: 2} {\n  out.push(k)\n}\nfor c in \"hé!\" {\n  out.push(c)\n}\nfor e in [] {\n  out.push(e)\n}\nexhale out\n");
    add("for-mutating", "roll xs = [1, 2]\nfor x in xs {\n  xs.push(x * 10)\n}\nroll m = {a: 1}\nfor k in m {\n  m[k + k] = 2\n}\nexhale xs, m\n");
    add(
        "for-not-iterable",
        "roll n = 5\nfor x in n {\n  exhale x\n}\n",
    );
    add("for-continue-list", "roll t = []\nfor x in [1, 2, 3, 4] {\n  if x % 2 == 0 {\n    continue\n  }\n  t.push(x)\n}\nexhale t\n");
    add("for-in-pull", "pull total(xs) {\n  roll t = 0\n  for x in xs {\n    t += x\n  }\n  snuff t\n}\nroll s = 0\nfor i in 0..3 {\n  s += total([i, i])\n}\nexhale s\n");
    // ----- interpolation, exhale, method calls -----
    add("interp", "roll n = 3\nroll xs = [1, \"a\"]\nroll m = {k: 2.5}\nexhale \"n=${n} xs=${xs} m=${m} f=${1.0} ${null} ${true}\"\n");
    add(
        "interp-sees-before",
        "roll xs = [1]\nexhale \"${xs} then ${xs.push(2)} ${xs}\"\n",
    );
    add(
        "exhale-sees-before",
        "roll xs = [1]\nexhale xs, xs.push(2), xs\n",
    );
    add(
        "exhale-many",
        "exhale 1, \"two\", 3.5, null, [true]\nexhale \"\"\n",
    );
    add("methods", "roll s = \"Hello\"\nroll xs = [3, 1, 2]\nexhale s.upper(), s.len(), xs.len(), xs.contains(2)\nroll ys = xs.filter(pack(x) => x > 1)\nexhale ys, xs.map(pack(x) => x * x)\n");
    add("method-unknown", "roll xs = [1]\nexhale xs.lenn()\n");
    add("method-arity", "roll xs = [1]\nxs.push()\n");
    add(
        "safe-method",
        "roll z = null\nroll s = \"a\"\nexhale z?.upper(), s?.upper()\n",
    );
    add(
        "map-holds-function",
        "roll m = {f: pack(x) => x + 1}\nexhale m.f(1)\n",
    );
    add("exit", "exhale 1\nexit(3)\nexhale 2\n");
    add(
        "interp-lines",
        "pull f(x) {\n  roll a = 1\n  snuff \"${a} ${x / 0}\"\n}\nexhale f(1)\n",
    );
    add(
        "interp-index",
        "roll xs = [1]\nroll k = \"a\"\nexhale \"v=${xs[k]}\"\n",
    );
    add(
        "range-values",
        "roll a = 3\nroll b = 0\nexhale 0..4, a..b, -2..1, (0..3).map(pack(x) => x * x)\n",
    );
    add(
        "range-value-float",
        "roll a = 1\nroll b = 2.5\nroll r = a..b\n",
    );
    add("range-value-too-big", "roll a = 0\nroll r = a..100000000\n");
    add("range-value-extremes", "roll a = 9223372036854775807\nroll b = -9223372036854775807 - 1\nexhale a..b\nexhale b..a\n");
    // A computed key is checked before the entry's value runs; a pass
    // that replaces an operand leaves its position where it was.
    add(
        "key-before-failing-value",
        "roll k = true\nexhale {[k]: 1, b: 1 / 0}\n",
    );
    add(
        "key-before-a-call",
        "pull f() {\n  snuff \"v\"\n}\nroll k = \"j\"\nroll m = {[k]: f(), [3]: f()}\nexhale m\n",
    );
    add(
        "key-effect-read-by-value",
        "roll xs = [1]\nroll m = {[str(xs.push(2))]: xs.len(), n: xs}\nexhale m\n",
    );
    add(
        "key-list-after-copy-prop",
        "stick k = [1]\nexhale {[k]: 1}\n",
    );
    add(
        "key-int-after-copy-prop",
        "stick n = 7\nstick m = {[n]: 1}\nexhale m[\"7\"]\n",
    );
    add(
        "index-type-after-copy-prop",
        "stick xs = [1, 2]\nstick k = \"a\"\nexhale xs[k]\n",
    );
    add(
        "cannot-index-after-copy-prop",
        "stick n = 5\nstick k = 0\nexhale n[k]\n",
    );
    add(
        "store-index-type-after-copy-prop",
        "stick xs = [1]\nstick k = \"a\"\nxs[k] = 2\n",
    );
    add("store-into-int-after-copy-prop", "stick n = 5\nn[0] = 1\n");
    add("member-store-after-copy-prop", "stick n = 5\nn.k = 1\n");
    add(
        "member-compound-after-copy-prop",
        "stick n = \"s\"\nn.k += 1\n",
    );
    add(
        "module-call",
        "exhale math.floor(2.5), path.join(\"a\", \"b\"), text.split(\"a,b\", \",\")\n",
    );

    // ----- try, ashtray, finally, cough -----
    add("try-catch", "try {\n  cough \"boom\"\n} ashtray e {\n  exhale e.message, e.kind, e.line\n}\nexhale \"after\"\n");
    add("try-catch-map", "try {\n  cough {message: \"m\", code: 7}\n} ashtray e {\n  exhale e.message, e.code, e\n}\n");
    add(
        "try-catch-value",
        "try {\n  cough [1, 2]\n} ashtray e {\n  exhale e\n}\n",
    );
    add(
        "try-no-binding",
        "try {\n  roll x = 1 / 0\n} ashtray {\n  exhale \"caught\"\n}\nexhale \"after\"\n",
    );
    add(
        "try-builtin-error",
        "try {\n  exhale int(\"x\")\n} ashtray e {\n  exhale e.kind, e.message, e.line\n}\n",
    );
    add(
        "try-no-error",
        "try {\n  exhale 1\n} ashtray e {\n  exhale 2\n} finally {\n  exhale 3\n}\nexhale 4\n",
    );
    add(
        "try-empty-body",
        "try {\n} finally {\n  exhale 1\n}\ntry {\n} ashtray e {\n  exhale 2\n}\n",
    );
    add(
        "finally-fall-through",
        "try {\n  exhale \"body\"\n} finally {\n  exhale \"fin\"\n}\nexhale \"after\"\n",
    );
    add(
        "finally-error",
        "try {\n  roll x = 1 / 0\n} finally {\n  exhale \"fin\"\n}\nexhale \"never\"\n",
    );
    add("finally-after-catch", "try {\n  cough \"a\"\n} ashtray e {\n  exhale \"caught\", e.message\n} finally {\n  exhale \"fin\"\n}\n");
    add("finally-break", "roll i = 0\nwhile true {\n  try {\n    i += 1\n    if i == 3 {\n      break\n    }\n  } finally {\n    exhale \"fin\", i\n  }\n}\nexhale \"out\", i\n");
    add("finally-continue", "roll t = []\nfor i in 0..4 {\n  try {\n    if i % 2 == 0 {\n      continue\n    }\n    t.push(i)\n  } finally {\n    t.push(i * 10)\n  }\n}\nexhale t\n");
    add("finally-snuff", "pull f(x) {\n  try {\n    snuff x * 2\n  } finally {\n    exhale \"fin\"\n    roll y = 100\n    roll z = y + 1\n    exhale z\n  }\n}\nexhale f(5)\n");
    add("finally-snuff-keeps-value", "pull f() {\n  roll x = 1\n  try {\n    snuff x\n  } finally {\n    x = 2\n  }\n}\nexhale f()\n");
    add("snuff-in-catch", "pull f() {\n  try {\n    cough \"x\"\n  } ashtray e {\n    snuff \"from catch \" + e.message\n  } finally {\n    exhale \"fin\"\n  }\n  snuff \"never\"\n}\nexhale f()\n");
    add("snuff-in-try-in-loop", "pull find(xs, t) {\n  for x in xs {\n    try {\n      if x == t {\n        snuff x * 100\n      }\n    } finally {\n      exhale \"check\", x\n    }\n  }\n  snuff null\n}\nexhale find([1, 2, 3], 2), find([4], 9)\n");
    add("snuff-in-try-in-while", "pull f(n) {\n  roll i = 0\n  while true {\n    i += 1\n    try {\n      if i == n {\n        snuff i\n      }\n    } ashtray e {\n      exhale \"no\"\n    }\n  }\n}\nexhale f(4)\n");
    add("break-from-finally", "roll n = 0\nwhile n < 5 {\n  n += 1\n  try {\n    cough \"x\"\n  } finally {\n    break\n  }\n}\nexhale n\n");
    add("continue-from-finally", "roll n = 0\nfor i in 0..3 {\n  try {\n    cough \"x\"\n  } finally {\n    n += 1\n    continue\n  }\n}\nexhale n\n");
    add("snuff-from-finally", "pull f() {\n  try {\n    snuff 1\n  } finally {\n    snuff 2\n  }\n}\npull g() {\n  try {\n    cough \"lost\"\n  } finally {\n    snuff 3\n  }\n}\nexhale f(), g()\n");
    add("snuff-waits-while-another-is-dropped", "pull f(n) {\n  try {\n    snuff n\n  } finally {\n    for i in 0..2 {\n      try {\n        snuff 100 + i\n      } finally {\n        break\n      }\n    }\n  }\n}\npull g(n) {\n  try {\n    cough \"x\"\n  } ashtray e {\n    snuff [n, e.message]\n  } finally {\n    for i in 0..4 {\n      try {\n        if i < 3 {\n          snuff i\n        }\n        exhale \"last\", i\n      } finally {\n        if i < 2 {\n          continue\n        }\n        n = i\n        if i == 2 {\n          continue\n        }\n      }\n    }\n  }\n}\nexhale f(1), f(2), g(3), g(4)\n");
    add("snuff-waits-while-an-error-drops-another", "pull f(n) {\n  try {\n    snuff n\n  } finally {\n    try {\n      try {\n        snuff 100\n      } finally {\n        cough \"in there\"\n      }\n    } ashtray e {\n      exhale e.message\n    }\n  }\n}\nexhale f(1), f([2])\n");
    // One that waits for a finally that is one block for all ways, while the copy of another
    // finally drops one that would have waited for the same.
    add("snuff-waits-while-a-copy-drops-another", "stick seen = []\npull f(n) {\n  try {\n    try {\n      snuff [\"a\", n]\n    } finally {\n      for i in 0..4 {\n        try {\n          snuff [\"b\", i]\n        } finally {\n          if i == n {\n            break\n          }\n          if i < 9 {\n            continue\n          }\n        }\n      }\n    }\n  } finally {\n    seen.push([n].map(pack(v) => v + 1)[0])\n  }\n}\nfor n in 0..6 {\n  exhale f(n)\n}\nexhale seen\n");
    // One that waits in a finally, for the finally around that; and this drops one, too.
    add("snuff-waits-further-out", "pull f(n) {\n  try {\n    try {\n      snuff 1\n    } finally {\n      try {\n        if n > 0 {\n          snuff [n, \"second\"]\n        }\n      } finally {\n        for i in 0..2 {\n          try {\n            snuff 10\n          } finally {\n            continue\n          }\n        }\n      }\n    }\n  } finally {\n    while true {\n      try {\n        snuff 100\n      } finally {\n        try {\n          snuff 1000\n        } finally {\n          break\n        }\n      }\n    }\n    exhale \"out\", n\n  }\n}\nexhale f(0), f(1), f(2)\n");
    add("break-crosses-two", "for i in 0..3 {\n  try {\n    try {\n      if i == 1 {\n        break\n      }\n    } finally {\n      exhale \"a\", i\n    }\n  } finally {\n    exhale \"b\", i\n  }\n}\nexhale \"out\"\n");
    add("continue-in-catch", "for i in 0..3 {\n  try {\n    cough i\n  } ashtray e {\n    if e.value == 1 {\n      continue\n    }\n    exhale \"c\", i\n  } finally {\n    exhale \"f\", i\n  }\n}\n");
    add("nested-handlers", "try {\n  try {\n    cough \"inner\"\n  } ashtray e {\n    exhale \"in\", e.message\n    cough \"again\"\n  } finally {\n    exhale \"inner fin\"\n  }\n} ashtray e {\n  exhale \"out\", e.message\n} finally {\n  exhale \"outer fin\"\n}\n");
    add("try-in-catch", "try {\n  cough 1\n} ashtray e {\n  try {\n    cough 2\n  } ashtray f {\n    exhale e.value, f.value\n  }\n}\n");
    add("error-in-finally-replaces", "try {\n  try {\n    cough \"first\"\n  } finally {\n    cough \"second\"\n  }\n} ashtray e {\n  exhale e.message\n}\n");
    add(
        "error-in-finally-uncaught",
        "try {\n  exhale 1\n} finally {\n  roll x = [1][5]\n}\n",
    );
    add(
        "error-in-handler",
        "try {\n  cough 1\n} ashtray e {\n  roll x = e.nope\n}\nexhale \"never\"\n",
    );
    add(
        "error-in-handler-finally",
        "try {\n  cough 1\n} ashtray e {\n  roll x = 1 / 0\n} finally {\n  exhale \"fin\"\n}\n",
    );
    add("error-in-callee", "pull bad(x) {\n  snuff x / 0\n}\ntry {\n  exhale bad(1)\n} ashtray e {\n  exhale e.message, e.line\n}\n");
    add("error-through-callee-finally", "pull f() {\n  try {\n    cough \"deep\"\n  } finally {\n    exhale \"f fin\"\n  }\n}\npull g() {\n  f()\n}\ng()\n");
    add("error-in-callback", "try {\n  roll ys = [1, \"a\"].map(pack(x) => x - 1)\n} ashtray e {\n  exhale e.message, e.line\n}\n");
    add("cough-in-callback", "try {\n  [1, 2].map(pack(x) {\n    cough \"cb ${x}\"\n  })\n} ashtray e {\n  exhale e.message\n}\n");
    add("catch-in-callback", "exhale [1, 2].map(pack(x) {\n  try {\n    cough x\n  } ashtray e {\n    snuff e.value * 10\n  }\n})\n");
    add("try-in-loop", "roll t = 0\nfor i in 0..5 {\n  try {\n    if i % 2 == 0 {\n      cough i\n    }\n    t += 1\n  } ashtray e {\n    t += e.value * 10\n  }\n}\nexhale t\n");
    add("captured-binding", "roll fs = []\nfor i in 0..3 {\n  try {\n    cough i\n  } ashtray e {\n    fs.push(pack() => e.value)\n  }\n}\nexhale fs[0](), fs[1](), fs[2]()\n");
    add("catch-out-of-loops", "try {\n  for i in 0..3 {\n    roll n = 0\n    while true {\n      n += 1\n      if n > 2 {\n        cough \"x\"\n      }\n    }\n  }\n} ashtray e {\n  exhale e.message\n}\nroll k = 0\nwhile k < 2 {\n  k += 1\n}\nexhale \"done\", k\n");
    add("exit-in-try", "try {\n  exhale \"a\"\n  exit(3)\n} ashtray e {\n  exhale \"caught?\"\n} finally {\n  exhale \"fin\"\n}\n");
    add("cough-top", "roll a = 1\ncough \"top ${a}\"\n");
    add(
        "cough-map-top",
        "cough {message: \"structured\", code: 7}\n",
    );
    add("cough-int-top", "cough 5\n");
    add("recursion-caught", "pull r(n) {\n  snuff r(n + 1)\n}\ntry {\n  r(0)\n} ashtray e {\n  exhale e.kind, e.message\n}\n");
    add("try-in-pull-many", "pull safe(x) {\n  try {\n    snuff 10 / x\n  } ashtray e {\n    snuff -1\n  }\n}\nroll t = []\nfor x in [1, 0, 5, 0] {\n  t.push(safe(x))\n}\nexhale t\n");

    // ----- a prelude value used as a value -----
    add("prelude-builtin", "roll f = len\nstick p = path\nexhale f(\"abc\"), p.join(\"a\", \"b\"), type_of(f), type_of(p)\n");
    add("prelude-module", "roll m = math\nexhale m.floor(2.7), m\n");
    add(
        "prelude-args",
        "exhale args, len(args)\nroll a = args\na.push(\"x\")\nexhale args\n",
    );
    add("prelude-callback", "roll g = str\nexhale [1, 2].map(g)\n");
    add("prelude-wrong-arg", "roll f = len\nexhale f(5)\n");
    add(
        "prelude-shadowed",
        "roll len = 5\nexhale len\npull f(path) {\n  snuff path\n}\nexhale f(1)\n",
    );

    // ----- a pull named again by a later declaration -----
    // Once the read of the pull's name is propagated away, the alias is
    // declared with the closure's own value. A direct call still reads the
    // pull's slot: the alias's is empty until its statement runs, and may
    // be assigned again after it (#254).
    add(
        "pull-aliased-after-a-call",
        "pull o() {\n  pull f() {\n    snuff 1\n  }\n  exhale f()\n  roll g = f\n  exhale g()\n}\no()\no()\n",
    );
    add(
        "pull-aliased-then-the-alias-assigned",
        "pull o() {\n  pull f() {\n    snuff 1\n  }\n  roll g = f\n  g = pack() => 2\n  exhale [f(), g()]\n}\no()\no()\n",
    );
    add(
        "pull-aliased-at-the-top",
        "pull f() {\n  snuff 1\n}\nexhale f()\nstick g = f\nexhale [f(), g()]\n",
    );
    add(
        "pull-aliased-in-an-inner-block",
        "pull o() {\n  pull f() {\n    snuff 1\n  }\n  for n in [1, 2] {\n    stick g = f\n    exhale g() + f() + n\n  }\n  snuff f()\n}\nexhale o()\n",
    );
    add(
        "pull-aliased-twice-and-kept",
        "roll kept = []\npull o() {\n  pull f() {\n    snuff len(kept)\n  }\n  stick g = f\n  roll h = g\n  kept.push(h)\n  snuff [f(), g(), h()]\n}\nexhale o()\nexhale o()\nexhale kept.map(pack(k) => k())\n",
    );
    for (name, src) in FINALLYS {
        add(name, src);
    }
    // More ways out than the copies are worth.
    let ways = |n: u32| -> String {
        let way = |k| format!("    if n == {k} {{\n      snuff n + 1\n    }}\n");
        (0..n).map(way).collect()
    };
    for n in [20, 60] {
        let ways = ways(n);
        let of = format!("pull f(n) {{\n  try {{\n{ways}    if n > 70 {{\n      cough \"far\"\n    }}\n  }} finally {{\n    exhale \"fin\", n, n + 1, n + 2\n  }}\n  snuff n\n}}\n");
        let calls = "for i in [0, 7, 59, 60, 70] {\n  exhale f(i)\n}\nf(71)\n";
        add(
            &format!("a-finally-with-{n}-ways-into-it"),
            &format!("{of}{calls}"),
        );
    }
    // One that has a function in it keeps its one block, and records say who came there.
    const LAST: &str = "finally {\n";
    let kept = format!("{LAST}exhale [1].map(pack(kept_) => kept_)\n");
    let has_one = c.iter().filter(|(_, src)| src.contains(LAST));
    let more =
        has_one.map(|(name, src)| (format!("{name}-in-one-place"), src.replace(LAST, &kept)));
    let more: Vec<(String, String)> = more.collect();
    c.extend(more);
    c
}

/// What a `finally` can do and have done to it, where there is a copy of it for each way out.
const FINALLYS: [(&str, &str); 14] = [
    (
        "a-value-waits-beside-another",
        "pull f(n) {
  try {
    snuff n * 2
  } finally {
    for i in 0..3 {
      try {
        snuff 100 + i
      } finally {
        if i > 0 {
          break
        }
        continue
      }
    }
    n = 7
  }
}
exhale f(1), f(2)
",
    ),
    (
        "a-snuff-in-a-copy",
        "pull f(n) {
  try {
    for i in 0..3 {
      try {
        snuff [n, i]
      } finally {
        if n == i {
          snuff \"${n} from the copy\"
        }
        try {
          if n > 5 {
            snuff \"dropped\"
          }
        } finally {
          if n > 6 {
            continue
          }
        }
      }
    }
  } finally {
    exhale \"out\", n
    n = 9
  }
  snuff [\"behind\", n]
}
exhale f(0), f(1), f(6), f(7)
",
    ),
    (
        "a-written-one-between-two-kept-ones",
        "pull f(n) {
  for i in 0..4 {
    try {
      try {
        try {
          if i == n {
            snuff [n, i]
          }
          if i == 1 {
            continue
          }
          if i == 2 {
            break
          }
        } finally {
          exhale [\"inner\", i].map(pack(x) => x)
        }
      } finally {
        exhale \"middle\", i
      }
    } finally {
      exhale [\"outer\", i].map(pack(x) => x)
    }
  }
  snuff \"none\"
}
exhale f(0)
exhale f(1)
exhale f(3)
",
    ),
    (
        "a-written-one-behind-a-kept-one",
        "pull f(n) {
  try {
    try {
      for i in 0..3 {
        if i == n {
          snuff [\"found\", i]
        }
      }
    } finally {
      exhale [\"first\", n].map(pack(x) => x)
      exhale \"a\", 1.5, \"b\", 2.5, \"c\"
    }
  } finally {
    exhale \"last\", n, 7
  }
}
exhale f(1)
exhale f(5)
",
    ),
    (
        "the-names-that-a-finally-sees",
        "pull f(x) {
  roll y = 1
  try {
    roll x = 20
    roll y = x + 1
    for x in [5, 6] {
      if x == y - 15 {
        snuff [x, y]
      }
    }
    y = 2
  } finally {
    exhale x, y
    roll z = x + y
    y = z
  }
  snuff [x, y]
}
exhale f(3)
exhale f(4)
",
    ),
    (
        "what-is-returned-is-what-it-was",
        "pull f(xs, n) {
  roll last = xs[0]
  try {
    if n == 0 {
      snuff last
    }
    if n == 1 {
      snuff last + n
    }
    if n == 2 {
      snuff [last, n]
    }
    if n == 3 {
      snuff xs
    }
    snuff n == 4 and last
  } finally {
    last = \"over\"
    n = -1
    xs.push(n)
  }
}
for n in 0..6 {
  exhale f([10, 20], n)
}
",
    ),
    (
        "a-finally-with-loops-of-its-own",
        "pull f(n) {
  roll s = 0
  for i in 0..5 {
    try {
      if i == n {
        break
      }
      if i == n - 1 {
        continue
      }
      s += i
    } finally {
      for k in 0..4 {
        if k == 1 {
          continue
        }
        if k == 3 {
          break
        }
        s += 10
      }
      roll w = 0
      while true {
        w += 1
        if w > i {
          break
        }
      }
      s += w * 1000
    }
  }
  snuff s
}
exhale f(0), f(2), f(4), f(9)
",
    ),
    (
        "ways-out-of-a-catch",
        "pull f(n) {
  for i in 0..4 {
    try {
      cough i
    } ashtray e {
      if e.value == n {
        snuff \"caught ${e.value}\"
      }
      if e.value == 1 {
        continue
      }
      if e.value == 2 {
        break
      }
      exhale \"in the catch\", i
    } finally {
      exhale \"fin\", i
    }
    exhale \"behind\", i
  }
  snuff \"after\"
}
exhale f(0)
exhale f(1)
exhale f(9)
",
    ),
    (
        "an-error-in-each-copy",
        "pull f(n) {
  for i in 0..3 {
    try {
      try {
        if i == 0 {
          continue
        }
        if n == 1 {
          snuff \"no\"
        }
        if n == 2 {
          cough \"first\"
        }
      } ashtray e {
        exhale \"never the copy's\", e.message
      } finally {
        roll x = 10 / (i - n)
        exhale \"x\", x
      }
    } ashtray e {
      exhale \"out\", e.message, e.line
      if n == 2 {
        snuff \"left\"
      }
    }
  }
  snuff \"end\"
}
exhale f(0)
exhale f(1)
exhale f(2)
exhale f(3)
",
    ),
    (
        "errors-that-wait-in-each-other",
        "pull f(n) {
  try {
    try {
      cough \"a\"
    } finally {
      try {
        if n > 0 {
          cough \"b\"
        }
      } finally {
        try {
          if n > 1 {
            cough {message: \"c\", code: n}
          }
        } ashtray e {
          exhale \"in\", e.message, e.code
          if n > 2 {
            cough \"d\"
          }
        } finally {
          exhale \"innermost\"
          if n > 3 {
            snuff \"dropped all\"
          }
        }
      }
    }
  } ashtray e {
    snuff e.message
  }
}
for n in 0..5 {
  exhale f(n)
}
",
    ),
    (
        "exit-goes-through-every-finally",
        "pull f(n) {
  try {
    try {
      exit(n)
    } ashtray e {
      exhale \"never\"
    } finally {
      exhale \"first\"
      try {
        cough \"x\"
      } ashtray e {
        exhale \"nor here\"
      }
    }
  } ashtray e {
    exhale \"never\"
  } finally {
    exhale \"second\"
  }
}
try {
  f(3)
} finally {
  exhale \"third\"
}
",
    ),
    (
        "a-finally-writes-what-a-function-shares",
        "roll open = 0
roll log = []
pull f(a) {
  roll t = 0
  stick add = pack(x) {
    t += x
    snuff t
  }
  open += 1
  try {
    if a == 2 {
      cough \"two\"
    }
    snuff add(a)
  } finally {
    open -= 1
    t = 100
    log.push([open, add(1)])
  }
}
for a in 0..4 {
  try {
    exhale f(a), open
  } ashtray e {
    exhale e.message, open
  }
}
exhale log
",
    ),
    (
        "at-the-top-of-a-script",
        "roll n = 0
for x in [1, 2, 3, 4] {
  try {
    if x == 2 {
      continue
    }
    n += x
    if x == 3 {
      break
    }
  } ashtray {
    exhale \"no\"
  } finally {
    n *= 10
  }
}
try {
  n += 1
} finally {
  try {
    n += 2
  } finally {
    n += 3
  }
}
exhale n
",
    ),
    (
        "a-list-walked-while-it-changes",
        "roll xs = [1, 2, 3]
roll n = 0
for x in xs {
  try {
    if x % 2 == 0 {
      continue
    }
    for y in xs {
      if y == x {
        break
      }
      n += y
    }
  } finally {
    if len(xs) < 9 {
      xs.push(x + 3)
    }
  }
}
exhale n, xs
",
    ),
];

// ----- item 4: run it -----------------------------------------------------------

/// Every corpus program at -O0 and -O1: the value the top level leaves,
/// or the error's code, message, line and column, equal to the
/// tree-walker's; and the same number of steps.
#[test]
fn the_lowered_program_runs_like_the_interpreter() {
    big_stack(|| {
        let (mut runs, mut errors) = (0, 0);
        for (name, src) in corpus() {
            let (want, want_steps) = tree_walker(&src, 0);
            errors += usize::from(want.end.is_some());
            for level in [0, 1] {
                let m = compile(&src, level);
                let (got, got_steps) = vm(&m, 0);
                assert_eq!(got, want, "{name} -O{level}:\n{src}");
                assert_eq!(got_steps, want_steps, "{name} -O{level}: steps");
                runs += 1;
            }
        }
        println!(
            "{runs} runs agree ({} programs, {errors} of them stop on an error)",
            corpus().len()
        );
    });
}

/// A spent step budget (E515) is an error a `try` catches like any other:
/// the catch runs, and its first step mark raises it again; a catch with
/// no mark swallows it and the next mark after the `try` raises it. A
/// loop that never ends inside the body, so only the budget stops it.
#[test]
fn a_spent_budget_is_caught_and_raised_again_at_the_next_mark() {
    let cases = [
        (
            "try {\n  while true {\n    roll n = 1\n  }\n} ashtray e {\n  exhale e.message\n}\nexhale \"after\"\n",
            6,
        ),
        (
            "try {\n  while true {\n    roll n = 1\n  }\n} ashtray e {\n}\nexhale \"after\"\n",
            7,
        ),
        (
            "for i in 0..3 {\n  try {\n    while true {\n    }\n  } finally {\n    exhale i\n  }\n}\n",
            6,
        ),
    ];
    for (src, line) in cases {
        for level in [0, 1] {
            let m = compile(src, level);
            for max in [1, 2, 3, 10, 51, 200] {
                let (want, want_steps) = tree_walker(src, max);
                let (got, got_steps) = vm(&m, max);
                assert_eq!(got, want, "-O{level} --max-steps {max}:\n{src}");
                assert_eq!(got_steps, want_steps, "-O{level} --max-steps {max}: steps");
                if max >= 10 {
                    let end = got.end.as_ref().expect("the budget stops it");
                    assert_eq!((end.0.as_str(), end.3), ("E515", Some(line)), "{src}");
                }
            }
        }
    }
}

/// For each corpus program and every `--max-steps` from 1 to its total
/// (and one past it): the same stop, line, column and code, or the same
/// value when the budget is enough.
#[test]
fn the_step_budget_stops_on_the_same_line_through_bytecode() {
    big_stack(|| {
        let mut budgets = 0u64;
        for (name, src) in corpus() {
            let (_, total) = tree_walker(&src, 0);
            let m = compile(&src, 1);
            // Every budget up to 2,000 steps; past that (the deep
            // recursions), every 97th and the last fifty, which keeps the
            // run linear.
            let budgets_of =
                (1..=total + 1).filter(|b| total <= 2000 || b % 97 == 0 || *b + 50 > total);
            for max in budgets_of {
                let (want, _) = tree_walker(&src, max);
                let (got, _) = vm(&m, max);
                assert_eq!(got, want, "{name} with --max-steps {max}:\n{src}");
                budgets += 1;
            }
        }
        println!("{budgets} budgets agree");
    });
}

/// The repository's program generator: every program either lowers to a
/// module that verifies, or is refused with a construct this part does
/// not cover. Each generated program is then shrunk the way the
/// differential suite shrinks one, dropping the top-level statement a
/// refusal (or a check that a drop broke) names until it lowers; what
/// lowers verifies, and runs in the VM as it runs in the tree-walker.
#[test]
fn every_lowered_module_verifies() {
    big_stack(|| {
        const SEEDS: u64 = 3000;
        let (mut lowered, mut refused) = (0, 0);
        let mut constructs: std::collections::BTreeMap<String, u32> = Default::default();
        let (mut shrunk, mut kept_stmts, mut ran) = (0, 0, 0);
        // The generator's burns write under `out/`: here, a temporary
        // directory's, emptied before each side runs.
        let tmp = tempfile::tempdir().expect("a temporary directory");
        let out = tmp.path().join("out");
        let rooted = format!("\"{}/", out.to_string_lossy().replace('\\', "/"));
        let fresh = || {
            let _ = std::fs::remove_dir_all(&out);
        };
        let mut computed = 0;
        for seed in 0..SEEDS {
            let mut stmts: Vec<String> = gen::program(seed)
                .into_iter()
                .enumerate()
                .map(|(k, s)| computed_labels(&s.replace("\"out/", &rooted), seed + k as u64))
                .collect();
            let text = stmts.join("\n") + "\n";
            match bc::compile(&text, "gen.cig", &pass::default_passes()) {
                Ok(m) => {
                    verify_module(&m).unwrap_or_else(|e| panic!("seed {seed}: {e}\n{text}"));
                    lowered += 1;
                    if register_labeled(&m.main) {
                        computed += 1;
                    }
                }
                Err(CompileError::Bytecode(Error::Refused { construct, .. })) => {
                    *constructs.entry(construct).or_default() += 1;
                    refused += 1;
                }
                Err(e) => panic!("seed {seed}: {e:?}\n{text}"),
            }
            // Shrink to the part this lowering covers.
            loop {
                if stmts.is_empty() {
                    break;
                }
                let text = stmts.join("\n") + "\n";
                let line = match bc::compile(&text, "gen.cig", &pass::default_passes()) {
                    Ok(m) => {
                        verify_module(&m).unwrap_or_else(|e| panic!("seed {seed}: {e}\n{text}"));
                        shrunk += 1;
                        kept_stmts += stmts.len();
                        fresh();
                        let (got, _) = vm(&m, 0);
                        let got_files = files_under(&out);
                        fresh();
                        let (want, _) = tree_walker(&text, 0);
                        assert_eq!(got, want, "seed {seed}, shrunk:\n{text}");
                        assert_eq!(got_files, files_under(&out), "seed {seed}: files");
                        ran += 1;
                        break;
                    }
                    Err(CompileError::Bytecode(Error::Refused { span, .. })) => span.line,
                    Err(CompileError::Lower(cigscript::lower::cir::LowerError::Diagnostic(d))) => {
                        d.line.unwrap_or(1)
                    }
                    Err(e) => panic!("seed {seed}: {e:?}\n{text}"),
                };
                // The statement that holds that line.
                let mut first = 1;
                let mut drop = stmts.len() - 1;
                for (k, st) in stmts.iter().enumerate() {
                    let n = st.lines().count().max(1) as u32;
                    if line < first + n {
                        drop = k;
                        break;
                    }
                    first += n;
                }
                stmts.remove(drop);
            }
        }
        println!(
            "{lowered} of {SEEDS} generated programs lowered as they are, {refused} refused: {constructs:?}"
        );
        println!(
            "shrunk to this part: {shrunk} programs lowered ({kept_stmts} top-level statements), every one verified, {ran} ran like the tree-walker"
        );
        println!("{computed} of them burn under a computed label");
        assert_eq!(lowered + refused, SEEDS);
        assert!(shrunk > SEEDS / 2, "{shrunk}");
        assert!(computed > 0, "no generated burn has a computed label");
    });
}

/// The generator's labeled burns, `burn ("w") {`, some with the label
/// computed: `str("w")`, a state and `"w" + str(n)`, and now and then an
/// int (`len("w")`, the tree-walker's error at the label); the rest kept.
fn computed_labels(stmt: &str, seed: u64) -> String {
    let mut out = String::new();
    let mut rest = stmt;
    let mut k = seed;
    while let Some(at) = rest.find("burn (\"") {
        let (head, tail) = rest.split_at(at);
        out.push_str(head);
        let Some(end) = tail.find("\") {") else {
            out.push_str(tail);
            return out;
        };
        let word = &tail["burn (\"".len()..end];
        out.push_str(&match k % 7 {
            0 | 1 => format!("burn (str(\"{word}\")) {{"),
            2 | 3 => format!("burn (st_, \"{word}\" + str({})) {{", k % 5),
            4 if k % 21 == 4 => format!("burn (len(\"{word}\")) {{"),
            _ => format!("burn (\"{word}\") {{"),
        });
        rest = &tail[end + "\") {".len()..];
        k = k.wrapping_mul(31).wrapping_add(7);
    }
    out.push_str(rest);
    out
}

/// Some burn of `f` or a function under it takes its label from a
/// register.
fn register_labeled(f: &cigscript::cig_bytecode::Function) -> bool {
    f.regions
        .iter()
        .any(|r| matches!(r.label, cigscript::cig_bytecode::RegionLabel::Reg(_)))
        || f.children.iter().any(register_labeled)
}

/// What the bytecode cannot carry stops the lowering with an ordinary
/// error naming it and its position: a `pack` root that runs a pull or a
/// function (it could burn first, which the VM's `pack` refuses and the
/// tree-walker's does not).
#[test]
fn a_program_outside_this_part_is_refused_with_its_construct() {
    let cases = [
        (
            "pack { root() }\npull root() {\n  snuff \"./build\"\n}\n",
            "a `pack` root that runs a pull or a function",
            1,
            1,
        ),
        (
            "pack { [\"./b\"].map(pack(x) => x)[0] }\n",
            "a `pack` root that runs a pull or a function",
            1,
            1,
        ),
    ];
    for (src, construct, line, col) in cases {
        match bc::compile(src, "t.cig", &pass::level(0)) {
            Err(CompileError::Bytecode(Error::Refused { construct: c, span })) => {
                assert_eq!(c, construct, "{src}");
                assert_eq!((span.line, span.col), (line, col), "{src}: {c}");
            }
            other => panic!("{src}: {:?}", other.map(|_| ())),
        }
    }
}

/// Every CIR instruction kind, lowered or refused whatever its operands.
/// Every kind lowers; what is refused is refused for its operands (a
/// `pack` root that runs code). A new kind does not
/// compile here until it is added.
#[test]
fn every_cir_kind_is_lowered_or_refused() {
    fn name(k: &Kind) -> &'static str {
        match k {
            Kind::Step(_) => "step",
            Kind::Const(_) => "const",
            Kind::Prelude(_) => "prelude",
            Kind::Load(_) => "load",
            Kind::Decl(..) => "decl",
            Kind::Store(..) => "store",
            Kind::Unary(..) => "unary",
            Kind::Binary(..) => "binary",
            Kind::Short { .. } => "short",
            Kind::MakeList(_) => "list",
            Kind::MakeMap(_) => "map",
            Kind::Key(_) => "key",
            Kind::Interp(_) => "interp",
            Kind::Member { .. } => "member",
            Kind::Index { .. } => "index",
            Kind::SetIndex { .. } => "set.index",
            Kind::SetMember { .. } => "set.member",
            Kind::Closure(_) => "closure",
            Kind::BurnOp { .. } => "burn.op",
            Kind::CallBuiltin { .. } => "call.builtin",
            Kind::CallUser { .. } => "call.user",
            Kind::CallValue { .. } => "call.value",
            Kind::CallMethod { .. } => "call.method",
            Kind::MakeChain { .. } => "chain",
            Kind::PackDecl(_) => "pack",
            Kind::Exhale(_) => "exhale",
            Kind::Burn(_) => "burn",
            Kind::Try { .. } => "try",
            Kind::LeaveTry { .. } => "leave",
            Kind::If { .. } => "if",
            Kind::Loop { .. } => "loop",
            Kind::ForEach { .. } => "foreach",
            Kind::Yield(_) => "yield",
            Kind::Ret(_) => "ret",
            Kind::Break => "break",
            Kind::Continue => "continue",
            Kind::Throw(_) => "throw",
        }
    }
    let v = ValueId(0);
    let kinds = vec![
        Kind::Step(StepSite::Stmt),
        Kind::Const(Const::Null),
        Kind::Prelude("args".into()),
        Kind::Load(VarId(0)),
        Kind::Decl(VarId(0), v),
        Kind::Store(VarId(0), v),
        Kind::Unary(UnOp::Neg, v),
        Kind::Binary(BinOp::Add, v, v),
        Kind::Short {
            op: ShortOp::And,
            subject: v,
            rhs: Block::default(),
        },
        Kind::MakeList(vec![]),
        Kind::MakeMap(vec![(MapKey::Static("k".into()), v)]),
        Kind::Key(v),
        Kind::Interp(vec![Piece::Lit("x".into())]),
        Kind::Member {
            obj: v,
            name: "k".into(),
            safe: false,
        },
        Kind::Index {
            obj: v,
            idx: v,
            idx_at: Span::default(),
        },
        Kind::SetIndex {
            obj: v,
            idx: v,
            op: AssignOp::Set,
            val: v,
            obj_at: Span::default(),
            idx_at: Span::default(),
        },
        Kind::SetMember {
            obj: v,
            name: "k".into(),
            op: AssignOp::Set,
            val: v,
            obj_at: Span::default(),
        },
        Kind::Closure(FuncId(1)),
        Kind::BurnOp {
            kind: OpKind::Write,
            callee: "fs.write_text".into(),
            effect: Effect::Write,
            args: vec![],
        },
        Kind::CallBuiltin {
            callee: "len".into(),
            args: vec![],
        },
        Kind::CallUser {
            func: FuncId(1),
            args: vec![],
        },
        Kind::CallValue { f: v, args: vec![] },
        Kind::CallMethod {
            recv: v,
            name: "len".into(),
            args: vec![],
        },
        Kind::MakeChain {
            name: VarId(0),
            steps: vec![],
        },
        Kind::PackDecl(vec![]),
        Kind::Exhale(vec![]),
        Kind::Burn(Box::new(BurnNode {
            region: RegionId(1),
            class: BurnClass::Normal,
            state: None,
            label: None,
            body: Block::default(),
            compensate: None,
            unburn_src: None,
            unburn_at: None,
            label_at: None,
        })),
        Kind::Try {
            id: TryId(1),
            body: Block::default(),
            catch: None,
            finally: None,
        },
        Kind::LeaveTry {
            of: TryId(1),
            run: None,
        },
        Kind::If {
            cond: v,
            then: Block::default(),
            otherwise: None,
        },
        Kind::Loop {
            cond: Block::default(),
            body: Block::default(),
        },
        Kind::ForEach {
            iter: v,
            var: VarId(0),
            body: Block::default(),
        },
        Kind::Yield(v),
        Kind::Ret(v),
        Kind::Break,
        Kind::Continue,
        Kind::Throw(v),
    ];
    let table: Vec<String> = kinds
        .iter()
        .map(|k| match bc::refused_kind(k) {
            None => format!("{} lowered", name(k)),
            Some(c) => format!("{} refused: {c}", name(k)),
        })
        .collect();
    let want = [
        "step lowered",
        "const lowered",
        "prelude lowered",
        "load lowered",
        "decl lowered",
        "store lowered",
        "unary lowered",
        "binary lowered",
        "short lowered",
        "list lowered",
        "map lowered",
        "key lowered",
        "interp lowered",
        "member lowered",
        "index lowered",
        "set.index lowered",
        "set.member lowered",
        "closure lowered",
        "burn.op lowered",
        "call.builtin lowered",
        "call.user lowered",
        "call.value lowered",
        "call.method lowered",
        "chain lowered",
        "pack lowered",
        "exhale lowered",
        "burn lowered",
        "try lowered",
        "leave lowered",
        "if lowered",
        "loop lowered",
        "foreach lowered",
        "yield lowered",
        "ret lowered",
        "break lowered",
        "continue lowered",
        "throw lowered",
    ];
    assert_eq!(table, want);
}

// ----- operands past 8 and 16 bits ---------------------------------------------------

/// Three hundred slots: registers past 255 take the `WIDE` forms, and the
/// program still runs like the interpreter.
#[test]
fn a_frame_past_255_registers_uses_wide_operands() {
    let mut src = String::new();
    for k in 0..300 {
        src.push_str(&format!("roll v{k} = {k}\n"));
    }
    src.push_str("roll s = 0\n");
    for k in (0..300).step_by(7) {
        src.push_str(&format!("s += v{k} * 3 - v{} \n", 299 - k));
    }
    src.push_str("exhale s + len(str(v299))\n");
    big_stack(move || {
        let m = compile(&src, 0);
        assert!(m.main.reg_count > 256, "{}", m.main.reg_count);
        let text = bc::disassemble(&m);
        assert!(text.contains(" w "), "a wide instruction");
        assert_eq!(vm(&m, 0), tree_walker(&src, 0));
    });
}

/// A loop whose body is longer than a 16-bit jump: the function is
/// lowered again with wide jumps.
#[test]
fn a_jump_past_16_bits_is_wide() {
    let mut src = String::from("roll n = 0\nroll i = 0\nwhile i < 3 {\n  i += 1\n");
    for _ in 0..17000 {
        src.push_str("  n += i\n");
    }
    src.push_str("}\nexhale n\n");
    big_stack(move || {
        let m = compile(&src, 0);
        assert!(m.main.instrs.len() > 32768, "{}", m.main.instrs.len());
        assert_eq!(vm(&m, 0), tree_walker(&src, 0));
    });
}

// ----- item 3: see it ---------------------------------------------------------------

/// `--emit bc`'s text, byte for byte: tests/lower/bc/<name>.bc from
/// tests/lower/bc/<name>.cig at -O1. After a deliberate change,
/// BC_UPDATE_GOLDEN=1 writes them again.
#[test]
fn the_disassembly_matches_its_golden_text() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/lower/bc");
    let lf = |t: String| t.replace("\r\n", "\n");
    let mut names: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| {
            let p = e.unwrap().path();
            if p.extension()? != "cig" {
                return None;
            }
            Some(p.file_stem()?.to_string_lossy().into_owned())
        })
        .collect();
    names.sort();
    assert!(!names.is_empty());
    for name in names {
        let file = format!("{name}.cig");
        let src = lf(std::fs::read_to_string(dir.join(&file)).unwrap());
        let m = match bc::compile(&src, &file, &pass::default_passes()) {
            Ok(m) => m,
            Err(e) => panic!("{file}: {e:?}"),
        };
        let text = bc::disassemble(&m);
        let golden = dir.join(format!("{name}.bc"));
        if std::env::var_os("BC_UPDATE_GOLDEN").is_some() {
            std::fs::write(&golden, &text).unwrap();
        }
        assert_eq!(
            text,
            lf(std::fs::read_to_string(&golden).unwrap_or_default()),
            "{file}: BC_UPDATE_GOLDEN=1 writes it again"
        );
    }
}

/// The passes shape the bytecode: a constant expression -O1 folds is
/// one load, where -O0 computes it (`addk`, the constant an operand).
#[test]
fn the_level_shapes_the_bytecode() {
    let src = "stick a = 2 + 3\nexhale a * 4\n";
    let o0 = compile(src, 0);
    let o1 = compile(src, 1);
    let ops = |m: &Module| bc::disassemble(m).matches(" add").count();
    assert_eq!(ops(&o0), 1);
    assert_eq!(ops(&o1), 0);
    let _: &[&dyn Pass] = &pass::level(1);
}

/// More live slots than a frame can hold: an ordinary error at the
/// statement that crosses the limit, not a module the verifier refuses.
#[test]
fn a_frame_past_the_limit_is_an_error() {
    let mut src = String::new();
    for k in 0..65_540 {
        src.push_str(&format!("roll v{k} = 1\n"));
    }
    match bc::compile(&src, "t.cig", &pass::level(0)) {
        Err(CompileError::Bytecode(Error::Limit { what, span })) => {
            assert_eq!(
                what,
                "the function needs more than 65536 registers, the frame limit"
            );
            // Each slot is made in its own register, the first at R0.
            assert_eq!(span.line, 65_537);
        }
        other => panic!("{:?}", other.map(|_| ())),
    }
}

/// How far stage B is from real programs: every script of the CigScript
/// checkout `CIGSCRIPT_SRC` names (`examples`, `tests/scripts`,
/// `tests/corpus`, as the differential suite reads them) and
/// `orchestrate.cig` of the checkout `CIGO_SRC` names, each lowered at
/// -O1 or named by the construct that first refuses it. A count, not a
/// gate: what lowers verifies, and nothing may fail inside the lowering.
#[test]
fn real_programs_lower_or_name_what_refuses_them() {
    let mut scripts = Vec::new();
    // This checkout's scripts, or another's when `CIGSCRIPT_SRC` names one.
    {
        let src = std::env::var_os("CIGSCRIPT_SRC")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")));
        for dir in ["examples", "tests/scripts", "tests/corpus"] {
            if let Ok(rd) = std::fs::read_dir(src.join(dir)) {
                let mut found: Vec<_> = rd
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.extension().is_some_and(|x| x == "cig"))
                    .collect();
                found.sort();
                scripts.extend(found.into_iter().map(|p| (format!("{dir}/"), p)));
            }
        }
    }
    if let Some(src) = std::env::var_os("CIGO_SRC").map(std::path::PathBuf::from) {
        scripts.push((String::new(), src.join("orchestrate.cig")));
    }
    if scripts.is_empty() {
        eprintln!("note: skipping; set CIGSCRIPT_SRC and CIGO_SRC to checkouts");
        return;
    }
    let (mut lowered, mut refused, mut unchecked, mut ran) = (0, 0, 0, 0);
    let mut firsts: std::collections::BTreeMap<String, u32> = Default::default();
    for (dir, path) in &scripts {
        let name = format!("{dir}{}", path.file_name().unwrap().to_string_lossy());
        let src = std::fs::read_to_string(path).unwrap();
        let what = match bc::compile(&src, &name, &pass::default_passes()) {
            Ok(m) => {
                verify_module(&m).unwrap_or_else(|e| panic!("{name}: {e}"));
                lowered += 1;
                // The language scripts that burn nothing need no files: run
                // them both ways here. The others run in an empty directory
                // of their own, for real and as a dry run, and leave the
                // same files, journal and plan (a script that burns would
                // otherwise write into the directory the tests run in); one
                // that starts a process runs only where CIG_BC_RUN_PROCS is
                // set (the test box).
                if dir == "tests/scripts/" && !src.contains("burn") {
                    let src = src.clone();
                    let (got, want) =
                        big_stack(move || (vm(&m, 1_000_000), tree_walker(&src, 1_000_000)));
                    assert_eq!(got, want, "{name}");
                    ran += 1;
                    "lowered, and runs like the tree-walker".to_string()
                } else if src.contains("proc.") && std::env::var_os("CIG_BC_RUN_PROCS").is_none() {
                    "lowered (it starts a process: run with CIG_BC_RUN_PROCS on the test box)"
                        .to_string()
                } else {
                    script_agrees(path, &name);
                    ran += 1;
                    "lowered, and runs like the tree-walker in a directory of its own".to_string()
                }
            }
            Err(CompileError::Bytecode(Error::Refused { construct, span })) => {
                refused += 1;
                *firsts.entry(construct.clone()).or_default() += 1;
                format!("refused at {}:{}: {construct}", span.line, span.col)
            }
            Err(CompileError::Lower(cigscript::lower::cir::LowerError::Diagnostic(d))) => {
                unchecked += 1;
                format!("does not check: {} {}", d.code, d.message)
            }
            Err(e) => panic!("{name}: {e:?}"),
        };
        println!("{name}: {what}");
    }
    println!(
        "{} scripts: {lowered} lowered ({ran} of them ran like the tree-walker), {refused} refused, {unchecked} do not check; first refusals: {firsts:?}",
        scripts.len()
    );
}

/// The tries of a function that the lowering writes need no record
/// (`cigscript::cig_bytecode::quiet`), unless a burn is opened in one, or one has a `finally`
/// that isn't written out: of every script in this checkout. So a `try` costs a script
/// nothing where it raises nothing, whatever stands around it.
#[test]
fn a_lowered_functions_tries_need_no_record_without_a_burn_and_a_long_finally() {
    use cigscript::cig_bytecode::{decode_table, module::Function, Op, Quiet, RESERVED_U32};
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut todo: Vec<_> = ["bench", "docs", "examples", "tests"]
        .map(|dir| root.join(dir))
        .to_vec();
    let mut scripts = corpus();
    for (name, src, files) in burn_corpus() {
        // Compiled, not run: any path will do.
        let path = |src: String, k| src.replace(&format!("P{k}"), &format!("\"f{k}\""));
        let src = (0..files.len()).rev().fold(src.to_string(), path);
        scripts.push((name.to_string(), src));
    }
    while let Some(at) = todo.pop() {
        for e in std::fs::read_dir(at).into_iter().flatten().flatten() {
            let path = e.path();
            if path.is_dir() {
                todo.push(path);
            } else if path.extension().is_some_and(|x| x == "cig") {
                let name = path.display().to_string();
                scripts.push((name, std::fs::read_to_string(&path).unwrap_or_default()));
            }
        }
    }
    let (mut quiet, mut written, mut wait, mut burn) = (0, 0, 0, 0);
    for (name, src) in &scripts {
        let Ok(m) = bc::compile(src, name, &pass::default_passes()) else {
            continue;
        };
        let mut all: Vec<&Function> = vec![&m.main];
        while let Some(f) = all.pop() {
            all.extend(&f.children);
            if f.handlers.is_empty() {
                continue;
            }
            let (_, code) = decode_table(&f.instrs).expect("it decodes");
            let has_a_finally = f.handlers.iter().any(|h| h.finally_pc != RESERVED_U32);
            if Quiet::of(f, &code).is_some() {
                quiet += 1;
                written += usize::from(has_a_finally);
                continue;
            }
            // In the body of one, or in the catch, which lies behind it.
            let of = |op: Op| code.iter().flatten().filter(move |d| d.op == op);
            let within = |pc: u32| f.handlers.iter().any(|h| h.pc_start <= pc);
            if of(Op::BURN_ENTER).any(|d| within(d.pc)) {
                burn += 1;
                continue;
            }
            // What keeps its one block has a function in it, or many ways lead there, or
            // the `try` stands in a burn.
            let has_a_function = of(Op::CLOSURE).any(|d| within(d.pc));
            let is_long = of(Op::TRY_LEAVE).count() > 60;
            let in_a_burn = of(Op::BURN_ENTER).count() > 0;
            let why = has_a_finally && (has_a_function || is_long || in_a_burn);
            assert!(why, "{name}: {}", f.name);
            wait += 1;
        }
    }
    let of = scripts.len();
    let said = format!(
        "{quiet} need none, {written} of them with a `finally`; {wait} have one in one place, {burn} a burn, of {of} scripts"
    );
    println!("functions with tries: {said}");
    assert!(
        quiet > 60 && written > 30 && wait > 30 && burn > 0,
        "{said}"
    );
}

/// A loop's constants lie in registers, made once in front of it. A way out of the loop and of
/// a `try` around it has a copy of the `finally` in there, and a loop in that one has constants
/// of its own. The loop that's left keeps the ones it has for the turns that go on.
#[test]
fn a_loop_in_a_copy_of_a_finally_has_constants_of_its_own() {
    let last = "for k in 0..3 {\n      if t > 5000 { t = 6000 }\n    }";
    let src = format!(
        "pull f(n) {{\n  roll t = 0\n  try {{\n    for i in 0..n {{\n      if i > 2000 {{ snuff t }}\n      if t > 3000 {{ t = 4000 }}\n      t += i\n    }}\n  }} finally {{\n    {last}\n  }}\n  snuff t\n}}\nexhale f(5), f(9000)\n"
    );
    for level in [0, 1] {
        let m = compile(&src, level);
        assert_eq!(vm(&m, 0), tree_walker(&src, 0), "-O{level}");
        let text = bc::disassemble(&m);
        let loads = |n: u32| text.matches(&format!(", {n}\n")).count();
        // The `finally` is there three times: behind the `snuff`, behind the body, for errors.
        assert_eq!([5000, 6000].map(loads), [3, 3], "-O{level}:\n{text}");
        assert_eq!([2000, 3000, 4000].map(loads), [1; 3], "-O{level}:\n{text}");
    }
}

// ----- burns, `pack` and chains (the fourth part) -------------------------------------

/// Every file under `dir` with its text (`<dir>` for a directory), sorted.
fn files_under(dir: &std::path::Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            let name = p
                .strip_prefix(dir)
                .unwrap_or(&p)
                .to_string_lossy()
                .into_owned();
            if p.is_dir() {
                out.push((name, "<dir>".to_string()));
                todo.push(p);
            } else {
                out.push((name, std::fs::read_to_string(&p).unwrap_or_default()));
            }
        }
    }
    out.sort();
    out
}

/// `path` run in an empty directory of its own as its working directory:
/// this test binary again, running only
/// `a_script_runs_like_the_interpreter_in_its_own_directory`, there, with
/// a scratch home. The working directory is the process's, so it is never
/// moved in this one.
fn script_agrees(path: &std::path::Path, name: &str) {
    script_agrees_with(path, name, &[], &[], false);
}

/// `script_agrees` with the script's `args`, `files` written into its
/// directory before each run, and, with `budget`, each real run again
/// with half the steps it took as its step budget.
fn script_agrees_with(
    path: &std::path::Path,
    name: &str,
    args: &[&str],
    files: &[(&str, &str)],
    budget: bool,
) {
    let seed = tempfile::tempdir().expect("a seed directory");
    for (f, text) in files {
        std::fs::write(seed.path().join(f), text).expect("a seed file");
    }
    let dir = tempfile::tempdir().expect("a temporary directory");
    let home = tempfile::tempdir().expect("a scratch home");
    let h = home.path();
    let path = std::fs::canonicalize(path).expect("the script");
    let o = std::process::Command::new(std::env::current_exe().expect("this test binary"))
        .args([
            "--exact",
            "a_script_runs_like_the_interpreter_in_its_own_directory",
            "--test-threads=1",
            "--nocapture",
        ])
        .current_dir(dir.path())
        .env("CIG_BC_SCRIPT", &path)
        .env("CIG_BC_SCRIPT_NAME", name)
        .env("CIG_BC_SCRIPT_ARGS", args.join("\n"))
        .env("CIG_BC_SCRIPT_SEED", seed.path())
        .env("CIG_BC_SCRIPT_BUDGET", if budget { "1" } else { "" })
        .env("CIGO_HOME", h.join(".cig-orchestrator"))
        .env("HOME", h)
        .env("CIGSCRIPT_HOME", h.join(".cigscript"))
        .env("XDG_CONFIG_HOME", h.join(".config"))
        .env("XDG_DATA_HOME", h.join(".local/share"))
        .env("XDG_CACHE_HOME", h.join(".cache"))
        .env("XDG_STATE_HOME", h.join(".local/state"))
        .env("CIG_SEAL_KEY", "file")
        .env("CIG_AUTO_LOWER", "off")
        .output()
        .expect("the test binary runs");
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(
        o.status.success() && out.contains("1 passed"),
        "{name}:\n{out}\n{}",
        String::from_utf8_lossy(&o.stderr)
    );
    if budget {
        for l in out.lines().filter_map(|l| l.find(name).map(|at| &l[at..])) {
            println!("{l}");
        }
    }
}

/// cigo's own program, `orchestrate.cig` of the checkout `CIGO_SRC`
/// names, on the commands that start no process and need no box or
/// network: `--version`, `help`, `list` and `list --all` in a directory
/// with a small `cig-tasks.json`, `list` with none, an unknown command.
/// Each lowered at -O1 and run as a script, for real and as a dry run,
/// and the real run again with half its steps as the budget, held to
/// the tree-walker. Its whole suite against a compiled cigo runs on the
/// test box.
#[test]
fn cigos_program_runs_like_the_interpreter_without_a_box() {
    let Some(src) = std::env::var_os("CIGO_SRC").map(std::path::PathBuf::from) else {
        eprintln!("note: skipping; set CIGO_SRC to a cig-orchestrator checkout");
        return;
    };
    let path = src.join("orchestrate.cig");
    let tasks = "{\n  \"project\": \"demo\",\n  \"tasks\": {\n    \"lint\": {\"cmd\": [\"python3\", \"lint.py\"], \"desc\": \"style\"},\n    \"build\": {\"cmd\": [\"sh\", \"build.sh\"], \"needs\": [\"lint\"], \"desc\": \"the app\"},\n    \"test\": {\"cmd\": [\"sh\", \"test.sh\"], \"needs\": [\"build\"], \"timeout_ms\": 1000}\n  }\n}\n";
    let with = [("cig-tasks.json", tasks)];
    // Each command's arguments and the files its directory starts with.
    type Command<'a> = (&'a [&'a str], &'a [(&'a str, &'a str)]);
    let runs: [Command; 6] = [
        (&["--version"], &[]),
        (&["help"], &[]),
        (&["list"], &with),
        (&["list", "--all"], &with),
        (&["list"], &[]),
        (&["no-such-command"], &with),
    ];
    for (args, files) in runs {
        script_agrees_with(&path, "orchestrate.cig", args, files, true);
    }
}

/// The script `CIG_BC_SCRIPT` names on the tree-walker and, lowered at
/// -O1, on the VM as a script (`vm::run_script`), each in the emptied
/// working directory (the seed's files copied in) and an emptied scratch
/// home, with the arguments `CIG_BC_SCRIPT_ARGS` gives, for real and as a
/// dry run: the same output, ending, steps, journal, plan, rollback and
/// files; with `CIG_BC_SCRIPT_BUDGET`, the real run again with half its
/// steps as the budget. Started by `script_agrees`; without
/// `CIG_BC_SCRIPT` it does nothing.
#[test]
fn a_script_runs_like_the_interpreter_in_its_own_directory() {
    let Some(path) = std::env::var_os("CIG_BC_SCRIPT") else {
        return;
    };
    let name = std::env::var("CIG_BC_SCRIPT_NAME").unwrap_or_default();
    let args: Vec<String> = std::env::var("CIG_BC_SCRIPT_ARGS")
        .unwrap_or_default()
        .lines()
        .map(String::from)
        .collect();
    let seed = std::env::var_os("CIG_BC_SCRIPT_SEED").map(std::path::PathBuf::from);
    let budget = std::env::var("CIG_BC_SCRIPT_BUDGET").is_ok_and(|b| b == "1");
    // The scratch home `script_agrees` made, emptied too: never another.
    let home = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .filter(|h| h.starts_with(std::env::temp_dir()));
    let src = std::fs::read_to_string(&path).expect("the script");
    big_stack(move || {
        let dir = std::env::current_dir().expect("a working directory");
        // What is emptied before each run is the temporary directory
        // `script_agrees` started this process in: never any other.
        let tmp = std::env::temp_dir()
            .canonicalize()
            .expect("the temporary directory");
        assert!(
            dir.canonicalize()
                .is_ok_and(|d| d != tmp && d.starts_with(&tmp)),
            "{}: `CIG_BC_SCRIPT` is for `script_agrees`, which starts this test in a temporary directory of its own",
            dir.display()
        );
        let clear = |d: &std::path::Path| {
            for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
                let p = e.path();
                let _ = std::fs::remove_dir_all(&p);
                let _ = std::fs::remove_file(&p);
            }
        };
        let empty = || {
            clear(&dir);
            if let Some(h) = &home {
                clear(h);
            }
            for e in seed
                .iter()
                .flat_map(|s| std::fs::read_dir(s).into_iter().flatten().flatten())
            {
                std::fs::copy(e.path(), dir.join(e.file_name())).expect("a seed file");
            }
        };
        let m = match bc::compile(&src, &name, &pass::default_passes()) {
            Ok(m) => m,
            Err(e) => panic!("{name}: {e:?}"),
        };
        let program = cigscript::syntax::parse(&src).expect("parses");
        let verified = verify_module(&m).unwrap_or_else(|e| panic!("{name}: {e}"));
        let p = cigscript::vm::load(verified).unwrap_or_else(|e| panic!("{name}: {}", e.message));
        let both = |mode: Mode, max_steps: u64| {
            empty();
            let want = burn_run(&[], Some(&dir), mode, max_steps, |i| {
                i.set_args(&args);
                i.run_program(&program)
            });
            empty();
            let got = burn_run(&[], Some(&dir), mode, max_steps, |i| {
                i.set_args(&args);
                cigscript::vm::run_script(i, &p)
            });
            assert_eq!(got, want, "{name} {args:?} {mode:?} budget {max_steps}");
            want
        };
        for mode in [Mode::Run, Mode::DryRun] {
            let left = both(mode, if budget { 1_000_000_000 } else { 1_000_000 });
            println!(
                "{name} {args:?} {mode:?}: {} steps, {} printed bytes, exit {:?}, ending {:?}, {} journaled, {} planned",
                left.steps,
                left.outcome.printed.len(),
                left.outcome.exit,
                left.outcome.end.as_ref().map(|e| e.0.as_str()),
                left.journal.len(),
                left.plan.len()
            );
            if budget && mode == Mode::Run {
                let half = both(mode, (left.steps / 2).max(1));
                println!(
                    "{name} {args:?} with a budget of {}: ending {:?}",
                    left.steps / 2,
                    half.outcome.end.as_ref().map(|e| (e.0.as_str(), e.3, e.4))
                );
            }
        }
        empty();
    });
}

/// What a run left, with its burns: the bytes printed and logged (the
/// chain runner's times taken out), the ending, the steps, the files, the
/// journal without its times, the plan, and what a rollback did and left.
#[derive(Debug, PartialEq)]
struct Left {
    outcome: Outcome,
    steps: u64,
    files: Vec<Option<String>>,
    journal: Vec<serde_json::Value>,
    plan: Vec<String>,
    rollback: Vec<(String, String)>,
    rolled_back: Vec<Option<String>>,
    /// Every file under the run's directory, before and after the
    /// rollback, when it has one.
    tree: Vec<(String, String)>,
    tree_rolled_back: Vec<(String, String)>,
    still_burning: bool,
}

fn files_now(paths: &[String]) -> Vec<Option<String>> {
    paths
        .iter()
        .map(|p| {
            let p = std::path::Path::new(p);
            if p.is_dir() {
                Some("<dir>".to_string())
            } else {
                std::fs::read_to_string(p).ok()
            }
        })
        .collect()
}

/// `text` without the times the chain runner prints, `(14 ms)`.
fn untimed(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(" (") {
        let (head, tail) = rest.split_at(at);
        out.push_str(head);
        let inner = &tail[2..];
        match inner.find(" ms)") {
            Some(end) if inner[..end].chars().all(|c| c.is_ascii_digit()) => {
                rest = &inner[end + 4..];
            }
            _ => {
                out.push_str(" (");
                rest = inner;
            }
        }
    }
    out.push_str(rest);
    out
}

/// One run in `mode` with the files `paths` gone first: `go` runs the
/// program on the interpreter it is given.
fn burn_run(
    paths: &[String],
    under: Option<&std::path::Path>,
    mode: Mode,
    max_steps: u64,
    go: impl FnOnce(&mut Interp) -> Result<(), Diagnostic>,
) -> Left {
    for p in paths {
        let p = std::path::Path::new(p);
        let _ = std::fs::remove_dir_all(p);
        let _ = std::fs::remove_file(p);
    }
    let mut run = interp(max_steps);
    run.interp.kernel = Kernel::ephemeral(mode);
    let r = go(&mut run.interp);
    let (mut outcome, steps) = outcome(r, &run);
    outcome.logged = untimed(&outcome.logged);
    let i = &mut run.interp;
    let journal = i
        .kernel
        .journal()
        .entries()
        .iter()
        .map(|e| {
            let mut v = serde_json::to_value(e).expect("an entry is json");
            if let Some(o) = v.as_object_mut() {
                o.remove("at");
            }
            v
        })
        .collect();
    let plan = i
        .kernel
        .planned
        .iter()
        .map(|p| serde_json::to_string(p).expect("a planned op is json"))
        .collect();
    let files = files_now(paths);
    let tree = under.map(files_under).unwrap_or_default();
    let report = i.kernel.rollback();
    Left {
        tree,
        tree_rolled_back: under.map(files_under).unwrap_or_default(),
        outcome,
        steps,
        files,
        journal,
        plan,
        rollback: report.actions,
        rolled_back: files_now(paths),
        still_burning: i.in_burn() || i.in_unlit(),
    }
}

/// `template` with `P0`, `P1`, .. replaced by the paths of `names` in a
/// fresh directory, run by the tree-walker and, lowered at -O0 and -O1, by
/// the VM, for real and as a dry run, with `max_steps`: everything they
/// leave is the same. Returns the tree-walker's real run and dry run.
fn burns_agree(template: &str, names: &[&str], max_steps: u64) -> (Left, Left) {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let paths: Vec<String> = names
        .iter()
        .map(|n| dir.path().join(n).to_string_lossy().into_owned())
        .collect();
    // One pass over the template: a temporary path may itself hold `P1`.
    let src = regex::Regex::new(r"P(\d+)")
        .expect("a literal pattern")
        .replace_all(template, |c: &regex::Captures| {
            format!("{:?}", paths[c[1].parse::<usize>().expect("digits")])
        })
        .into_owned();
    let program = cigscript::syntax::parse(&src).expect("parses");
    let modules: Vec<(u8, Module)> = [0, 1].into_iter().map(|l| (l, compile(&src, l))).collect();
    let mut runs = Vec::new();
    for mode in [Mode::Run, Mode::DryRun] {
        let want = burn_run(&paths, None, mode, max_steps, |i| i.run_program(&program));
        assert!(
            !want.still_burning,
            "the tree-walker left a burn open:\n{src}"
        );
        for (level, m) in &modules {
            let verified = verify_module(m).unwrap_or_else(|e| panic!("does not verify: {e}"));
            let p = cigscript::vm::load(verified)
                .unwrap_or_else(|e| panic!("does not load: {}", e.message));
            let got = burn_run(&paths, None, mode, max_steps, |i| {
                cigscript::vm::run(i, &p).map(|_| ())
            });
            assert_eq!(got, want, "-O{level} {mode:?}:\n{src}");
        }
        runs.push(want);
    }
    let dry = runs.pop().expect("a dry run");
    (runs.pop().expect("a real run"), dry)
}

/// The burn instructions (`burn.enter`, `comp.enter`, `comp.leave`,
/// `burn.leave`) of `f` and its children that no run reaches: from pc 0
/// and every handler's `handler_pc` and `finally_pc`, along every
/// fall-through (none after `ret`, `tailcall`, `throw`, `jmp`, `loop`) and
/// every jump operand. Each is `(function, pc, mnemonic)`.
fn unreached_burn_instrs(f: &cigscript::cig_bytecode::Function, at: &str) -> Vec<String> {
    use cigscript::cig_bytecode::{instr::walk, Op, OperandKind};
    let decoded: Vec<_> = walk(&f.instrs).map(|d| d.expect("decodes")).collect();
    let index: std::collections::HashMap<u32, usize> =
        decoded.iter().enumerate().map(|(k, d)| (d.pc, k)).collect();
    let mut seen = vec![false; decoded.len()];
    let mut todo = vec![0u32];
    for h in &f.handlers {
        todo.push(h.handler_pc);
        if h.finally_pc != cigscript::cig_bytecode::RESERVED_U32 {
            todo.push(h.finally_pc);
        }
    }
    while let Some(pc) = todo.pop() {
        let Some(&k) = index.get(&pc) else {
            continue;
        };
        if std::mem::replace(&mut seen[k], true) {
            continue;
        }
        let d = decoded[k];
        let info = d.op.info();
        let next = d.pc + d.width;
        if info.b == OperandKind::Jump {
            todo.push((next as i64 + d.b_s as i64) as u32);
        }
        if info.c == OperandKind::Jump {
            todo.push((next as i64 + d.c_s as i64) as u32);
        }
        if !matches!(
            d.op,
            Op::RET | Op::TAILCALL | Op::THROW | Op::JMP | Op::LOOP
        ) {
            todo.push(next);
        }
    }
    let mut out: Vec<String> = decoded
        .iter()
        .zip(&seen)
        .filter(|(d, seen)| {
            !**seen
                && matches!(
                    d.op,
                    Op::BURN_ENTER | Op::COMP_ENTER | Op::COMP_LEAVE | Op::BURN_LEAVE
                )
        })
        .map(|(d, _)| format!("{at}: {:04} {}", d.pc, d.op.mnemonic()))
        .collect();
    for (k, c) in f.children.iter().enumerate() {
        out.extend(unreached_burn_instrs(c, &format!("{at}/{k}")));
    }
    out
}

/// No way out of a burn leaves an instruction after it that no run
/// reaches: `break` and `continue` (out of one burn and out of two),
/// `snuff`, `cough`, a burn ending in another that ends so; nor a burn
/// in a loop, a `try`, a pull. Each program of the burn corpus and the
/// goldens, at -O0 and -O1.
#[test]
fn no_way_out_of_a_burn_leaves_an_instruction_no_run_reaches() {
    let golden = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/lower/bc");
    let mut programs: Vec<(String, String)> = burn_corpus()
        .into_iter()
        .map(|(name, src, files)| {
            // Compiled, not run: any path will do.
            let mut src = src.to_string();
            for k in (0..files.len()).rev() {
                src = src.replace(&format!("P{k}"), &format!("\"f{k}\""));
            }
            (name.to_string(), src)
        })
        .collect();
    for g in ["burns", "loops", "errors"] {
        let src = std::fs::read_to_string(golden.join(format!("{g}.cig"))).unwrap();
        programs.push((format!("{g}.cig"), src.replace("\r\n", "\n")));
    }
    let mut checked = 0;
    for (name, src) in &programs {
        for level in [0, 1] {
            let m = compile(src, level);
            let dead = unreached_burn_instrs(&m.main, "fn0");
            assert!(dead.is_empty(), "{name} -O{level}: {dead:?}");
            checked += 1;
        }
    }
    // The shapes the old lowering wrote dead code for are among them.
    for name in [
        "break",
        "ends-in-break",
        "ends-in-continue",
        "ends-in-snuff",
        "ends-in-cough",
    ] {
        assert!(programs.iter().any(|(n, _)| n == name), "{name}");
    }
    println!("{checked} modules, no burn instruction no run reaches");
}

#[test]
fn burns_run_like_the_interpreter() {
    big_stack(|| {
        let mut n = 0;
        for (name, src, files) in burn_corpus() {
            let (left, dry) = burns_agree(src, &files, 0);
            println!(
                "{name}: {} journaled, {} planned in the dry run, {} rolled back, ending {:?}",
                left.journal.len(),
                dry.plan.len(),
                left.rollback.len(),
                left.outcome.end.as_ref().map(|e| e.0.as_str())
            );
            n += 1;
        }
        println!("{n} burn programs agree, each -O0 and -O1, run and dry run");
    });
}

/// A compensation is recorded with its label, its state's name and the
/// `unburn` block's line, as the tree-walker records it; one whose block
/// failed is not.
#[test]
fn a_compensation_is_journaled_with_its_line_and_label() {
    big_stack(|| {
        let src = "burn (s, \"deploy\") {\n  s.path = P0\n  fs.write_text(P0, \"a\")\n}\n\n\nunburn {\n  fs.rm(s.path)\n}\n";
        let (left, _) = burns_agree(src, &["a.txt"], 0);
        let comp = left
            .journal
            .iter()
            .find_map(|e| e.get("compensation"))
            .expect("a compensation was journaled");
        assert_eq!(comp["label"], "deploy");
        assert_eq!(comp["state_name"], "s");
        assert_eq!(comp["line"], 7);
        assert_eq!(left.rolled_back, vec![None]);
        let (left, _) = burns_agree(
            "burn (s) {\n  fs.write_text(P0, \"a\")\n  cough \"no\"\n} unburn {\n  exhale s\n}\n",
            &["a.txt"],
            0,
        );
        assert!(left.journal.iter().all(|e| e.get("compensation").is_none()));
        assert!(left.outcome.end.is_some());
    });
}

/// Every step budget from 1 to the total (and one past it) stops on the
/// same step, line and column across burns, with the same files, journal
/// and plan.
#[test]
fn the_step_budget_stops_on_the_same_line_across_burns() {
    big_stack(|| {
        let mut budgets = 0;
        for (name, src, files) in burn_corpus() {
            let total = burns_agree(src, &files, 0).0.steps;
            for max in 1..=total + 1 {
                burns_agree(src, &files, max);
                budgets += 1;
            }
            let _ = name;
        }
        println!("{budgets} budgets agree across burns");
    });
}

/// The bytecode a burn is: the state map, `burn.enter` with the region,
/// `comp.enter` on the `unburn`'s line, `comp.leave`, `burn.leave`; the
/// region's label a constant; a pull with an effect outside its own burns
/// marked `requires_burn`, a pull whose effects are all in its own burns
/// not.
#[test]
fn a_burn_lowers_as_the_format_lays_it_out() {
    let src = "pull w(p) {\n  fs.write_text(p, \"a\")\n}\npull v(p) {\n  burn unlit {\n    fs.write_text(p, \"b\")\n  }\n}\nburn (s, \"deploy\") {\n  s.n = 1\n  w(\"x\")\n} unburn {\n  exhale s.n\n}\n";
    let m = compile(src, 0);
    let main = &m.main;
    assert_eq!(main.regions.len(), 1);
    let cigscript::cig_bytecode::RegionLabel::Const(label) = main.regions[0].label else {
        panic!("a literal label is a constant: {:?}", main.regions[0].label);
    };
    assert!(
        matches!(&main.constants[label as usize], cigscript::cig_bytecode::Constant::Str(s) if s == "deploy")
    );
    assert_eq!(main.regions[0].class, 0);
    assert_eq!(main.region_rows.len(), 1);
    let text = bc::disassemble(&m);
    for op in [
        "newmap",
        "burn.enter",
        "comp.enter",
        "comp.leave",
        "burn.leave",
    ] {
        assert!(text.contains(op), "{op}:\n{text}");
    }
    let w = main.children.iter().find(|c| c.name == "w").expect("w");
    let v = main.children.iter().find(|c| c.name == "v").expect("v");
    assert!(w.requires_burn);
    assert!(!v.requires_burn);
    assert_eq!(v.regions[0].class, 1);
    assert!(!main.requires_burn);
    // The `unburn`'s line is `comp.enter`'s row.
    let comp_pc = main
        .instrs
        .iter()
        .position(|i| i.op() == Some(cigscript::cig_bytecode::Op::COMP_ENTER))
        .expect("comp.enter") as u32;
    let row = main.lines.iter().find(|r| r.pc == comp_pc).expect("a row");
    assert_eq!(main.span_base.line + row.line_off, 12);
}

/// The compiler's op kinds and the VM's (`vm::burn_op_kind`) agree for
/// every callee the compiler knows: one kind on each side, the same kind.
#[test]
fn the_op_kinds_are_the_vms() {
    use cigscript::lower::cir::effects::kind_of;
    let mut checked = 0;
    for (_, rows) in cigscript::stdlib::catalogue() {
        for (name, effect, _, _) in rows {
            let ours = kind_of(name);
            let vms = cigscript::vm::burn_op_kind(name).map(|k| cigscript::vm::BURN_OP_KINDS[k]);
            assert_eq!(ours.is_some(), vms.is_some(), "{name}");
            assert_eq!(effect.needs_burn(), ours.is_some(), "{name}");
            let (Some(ours), Some(vms)) = (ours, vms) else {
                continue;
            };
            let want = match ours {
                OpKind::Write => "write",
                OpKind::Append => "append",
                OpKind::Rm => "delete",
                OpKind::Mv => "move",
                OpKind::Cp => "copy",
                OpKind::Mkdir => "mkdir",
                OpKind::Hop => "proc",
                OpKind::EnvSet => "env_set",
                OpKind::EnvUnset => "env_unset",
                OpKind::LayerApply => "layer_apply",
                OpKind::LayerDiscard => "layer_discard",
            };
            assert_eq!(vms, want, "{name}");
            checked += 1;
        }
    }
    assert!(checked >= 20, "{checked}");
    println!("{checked} callees: the compiler's kind is the VM's");
}

/// A `burn.op` past 8 bits (a callee constant past 255, a window past
/// register 255) takes `WIDE`, with the kind in C's low byte and the
/// count in its high byte, and runs.
#[test]
fn a_wide_burn_op_runs() {
    let mut tmpl = String::new();
    for k in 0..300 {
        tmpl.push_str(&format!("roll v{k} = \"k{k}\"\n"));
    }
    tmpl.push_str("burn {\n  fs.write_text(P0, v0 + v299)\n}\nexhale v1\n");
    let tmpl: &'static str = Box::leak(tmpl.into_boxed_str());
    big_stack(move || {
        let m = compile(&tmpl.replace("P0", "\"x\""), 0);
        let text = bc::disassemble(&m);
        assert!(
            text.lines()
                .any(|l| l.contains("burn.op") && l.contains(" w ")),
            "{text}"
        );
        burns_agree(tmpl, &["a.txt"], 0);
    });
}

/// `pack` and chains: each root and step is checked where the tree-walker
/// checks it, so a bad part before one whose evaluation fails, prints or
/// runs is the error, at its own position; then the chains the language
/// scripts build.
#[test]
fn pack_and_chains_run_like_the_interpreter() {
    big_stack(|| {
        let cases = [
            // Roots.
            "pack { 5, 1 / 0 }\nexhale \"no\"\n",
            "pack { 5 }\n",
            "pack { \"./a\", 5, 1 / 0 }\n",
            "pack { \" \" + \"\", 1 / 0 }\n",
            "pack { \"\" + \"\" }\n",
            "pack { \"./a\", null }\n",
            "pack { \"./a\", len(args) }\n",
            "pack { 5, [][1] }\n",
            "pack { \"./a\", \"./b\" }\nexhale \"ok\"\n",
            "pack { str(1) + \"\", \"\" + \"x\" }\nexhale \"ok\"\n",
            // Steps.
            "stick a = pack(x) => x + 1\nchain c { a, 5 }\n",
            "stick a = pack(x) => x + 1\nchain c { 5, 1 / 0 }\n",
            "stick a = pack(x) => x + 1\nchain c { a, 5, [][1] }\n",
            "pull a(x) {\n  snuff x + 1\n}\npull b(x) {\n  snuff x * 2\n}\nchain c { a, b }\nexhale c, c.len, c.steps\nexhale light(c, {quiet: true}).result\n",
            "pull a() {\n  snuff 1\n}\nchain inner { a }\nchain outer { inner, pack(x) => x + 1 }\nexhale outer.steps, light(outer, {quiet: true}).result\n",
            "stick m = {f: pack() => 3}\nchain c { m.f }\nexhale c.steps, light(c, {quiet: true}).result\n",
            "chain c { len }\nexhale c.steps\n",
            "pull f() {\n  chain c { f }\n  snuff c\n}\nexhale f().name\n",
            "for i in 0..2 {\n  chain c { pack() => i }\n  exhale light(c, {quiet: true}).result\n}\n",
            "stick a = pack() => 1\nchain c { a }\nstick g = pack() => c.name\nexhale g()\n",
            "chain c { pack() { cough \"boom\" } }\nexhale light(c).ok\n",
        ];
        let mut n = 0;
        for src in cases {
            let (want, want_steps) = tree_walker(src, 0);
            for level in [0, 1] {
                let m = compile(src, level);
                let (mut got, got_steps) = vm(&m, 0);
                got.logged = untimed(&got.logged);
                let mut want = Outcome {
                    printed: want.printed.clone(),
                    logged: untimed(&want.logged),
                    exit: want.exit,
                    end: want.end.clone(),
                };
                want.logged = untimed(&want.logged);
                assert_eq!(got, want, "-O{level}:\n{src}");
                assert_eq!(got_steps, want_steps, "-O{level} steps:\n{src}");
                n += 1;
            }
        }
        println!("{n} pack and chain runs agree");
    });
}

/// A second `pack`, a `pack` after a burn or inside a block: the checker's
/// E753 stops them before the bytecode, as `cig check` does, and an empty
/// literal root its E755 (a computed one is the run's, above).
#[test]
fn a_misplaced_pack_is_the_checkers_e753() {
    for (src, code) in [
        ("pack { \"./a\" }\npack { \"./b\" }\n", "E753"),
        ("burn {\n  exhale 1\n}\npack { \"./a\" }\n", "E753"),
        ("if true {\n  pack { \"./a\" }\n}\n", "E753"),
        ("pack { \"./a\", \" \" }\n", "E755"),
    ] {
        match bc::compile(src, "t.cig", &pass::level(1)) {
            Err(CompileError::Lower(cigscript::lower::cir::LowerError::Diagnostic(d))) => {
                assert_eq!(d.code, code, "{src}")
            }
            other => panic!("{src}: {:?}", other.map(|_| ())),
        }
    }
}

// ----- the top level's names (`--light`) ----------------------------------------------

/// `cig run --light <name>` after a run: the name looked up in the
/// interpreter's globals, as `cli::run`'s `light_named_chain` does it (the
/// hint that lists the chains left out): a chain is lit, another value is
/// `` `<name>` is a <type>, not a chain ``, a name not there is `E804`.
fn light_after(i: &mut Interp, name: &str) -> Result<(), Diagnostic> {
    use cigscript::diagnostics::Kind as DKind;
    use cigscript::value::Value;
    let value = match i.globals.get(name) {
        Some(v @ Value::Chain(_)) => v,
        Some(other) => {
            return Err(Diagnostic::new(
                DKind::Runtime,
                format!("`{name}` is a {}, not a chain", other.type_name()),
            ))
        }
        None => {
            return Err(Diagnostic::new(
                DKind::Usage,
                format!("no chain named `{name}` in this script"),
            )
            .code("E804"))
        }
    };
    let light = i.globals.get("light").expect("light is in the prelude");
    i.call(&light, vec![value], Default::default()).map(|_| ())
}

/// `src` run, then `--light name`, on the tree-walker (`run_program`) and,
/// lowered at -O0 and -O1, on the VM as a script (`vm::run_script`, which
/// declares the names the top level returns): the run's and the light's
/// output, logs (times out) and endings are the same. Returns the ending.
fn light_agrees(src: &str, name: &str) -> Option<Stop> {
    let program = cigscript::syntax::parse(src).expect("parses");
    let both = |run: &mut Run, r: Result<(), Diagnostic>| {
        let r = r.and_then(|()| light_after(&mut run.interp, name));
        let (mut o, steps) = outcome(r, run);
        o.logged = untimed(&o.logged);
        (o, steps)
    };
    let mut run = interp(0);
    let r = run.interp.run_program(&program);
    let (want, want_steps) = both(&mut run, r);
    for level in [0, 1] {
        let m = compile(src, level);
        let verified = verify_module(&m).unwrap_or_else(|e| panic!("does not verify: {e}"));
        let p = cigscript::vm::load(verified).unwrap_or_else(|e| panic!("{}", e.message));
        let mut run = interp(0);
        let r = cigscript::vm::run_script(&mut run.interp, &p);
        let (got, got_steps) = both(&mut run, r);
        assert_eq!(got, want, "-O{level} --light {name}:\n{src}");
        assert_eq!(
            got_steps, want_steps,
            "-O{level} --light {name} steps:\n{src}"
        );
    }
    want.end
}

/// `--light` answers as the tree-walker's: a chain of the top level (lit,
/// also when declared before `exit()`), a chain inside a block or a pull
/// (`E804`: not a top-level name), a top-level name that is not a chain
/// (a stick, a reassigned and captured roll, a pull, a lambda: "is a
/// <type>, not a chain", with its value at the end), a name not declared
/// (`E804`), a builtin.
#[test]
fn light_answers_like_the_tree_walker() {
    big_stack(|| {
        let src = "pull a() {\n  exhale \"a\"\n  snuff 1\n}\npull b(x) {\n  exhale \"b\", x\n  snuff x + 1\n}\nchain go { a, b }\nstick n = 5\nroll t = \"x\"\nstick f = pack() => t\nt = 2.5\nif true {\n  chain inner { a }\n}\npull mk() {\n  chain made { b }\n  snuff made\n}\nexhale \"ran\", f(), mk().name\n";
        let cases = [
            ("go", None),
            ("n", Some("E500")),
            ("t", Some("E500")),
            ("f", Some("E500")),
            ("a", Some("E500")),
            ("inner", Some("E804")),
            ("made", Some("E804")),
            ("nope", Some("E804")),
            ("len", Some("E500")),
        ];
        let mut n = 0;
        for (name, code) in cases {
            let end = light_agrees(src, name);
            assert_eq!(
                end.as_ref().map(|e| e.0.as_str()),
                code,
                "--light {name}: {end:?}"
            );
            n += 1;
        }
        // A chain declared before `exit()` is still lit.
        let exits = "pull a() {\n  exhale \"a\"\n  snuff 1\n}\nchain go { a }\nexit(2)\n";
        assert_eq!(light_agrees(exits, "go"), None);
        // A chain the top level declares in a burn or a loop is not a
        // top-level name; one it declares after a burn is.
        let blocks = "pull a() {\n  snuff 1\n}\nburn {\n  chain inb { a }\n}\nfor i in 0..1 {\n  chain inl { a }\n}\nchain after { a }\n";
        for (name, code) in [
            ("inb", Some("E804")),
            ("inl", Some("E804")),
            ("after", None),
        ] {
            let end = light_agrees(blocks, name);
            assert_eq!(end.as_ref().map(|e| e.0.as_str()), code, "--light {name}");
        }
        // No top-level name at all: the top level returns null, as before.
        let m = compile("exhale 1\n", 1);
        let p = cigscript::vm::load(verify_module(&m).unwrap()).unwrap();
        let mut run = interp(0);
        let v = cigscript::vm::run(&mut run.interp, &p).unwrap();
        assert_eq!(v.repr(), "null");
        println!("{} --light cases agree, each -O0 and -O1", n + 4);
    });
}

/// `chain.make`'s `C` is 1 for a `chain` statement directly in the top
/// level's block and 0 for every other: in an `if`, a loop, a burn, a
/// pull.
#[test]
fn only_a_top_level_chain_is_declared_by_its_chain_make() {
    use cigscript::cig_bytecode::{instr::walk, Function, Op};
    let src = "pull a() {\n  chain p { a }\n  snuff p\n}\nchain top { a }\nif true {\n  chain i { a }\n}\nfor k in 0..1 {\n  chain l { a }\n}\nburn {\n  chain b { a }\n}\nchain last { top }\n";
    fn cs(f: &Function, out: &mut Vec<u32>) {
        for d in walk(&f.instrs) {
            let d = d.unwrap();
            if d.op == Op::CHAIN_MAKE {
                out.push(d.c);
            }
        }
        for c in &f.children {
            cs(c, out);
        }
    }
    for level in [0, 1] {
        let m = compile(src, level);
        let mut top = Vec::new();
        cs(&m.main, &mut top);
        // fn0 in order: top, i, l, b, last; then the pull's p.
        assert_eq!(top, vec![1, 0, 0, 0, 1, 0], "-O{level}");
    }
}

/// The top level's map costs one `loadk` and one `insertmap` per name, at
/// its one normal end, and no register beyond two: on a script of 600
/// top-level pulls and 600 sticks, the end is `newmap`, 1,200 pairs and
/// `ret`, and the run still answers `--light` like the tree-walker.
#[test]
fn the_top_levels_names_cost_two_instructions_each() {
    big_stack(|| {
        let mut src = String::new();
        for k in 0..600 {
            src.push_str(&format!(
                "pull p{k}() {{\n  snuff {k}\n}}\nstick s{k} = {k}\n"
            ));
        }
        src.push_str("chain c { p0, p599 }\nexhale s599\n");
        let m = compile(&src, 1);
        let main = &m.main;
        let ops: Vec<_> = cigscript::cig_bytecode::instr::walk(&main.instrs)
            .map(|d| d.unwrap().op)
            .collect();
        let end = ops.len() - (2 + 2 * 1201);
        assert_eq!(ops[end], cigscript::cig_bytecode::Op::NEWMAP);
        for pair in ops[end + 1..ops.len() - 1].chunks(2) {
            assert_eq!(pair[0], cigscript::cig_bytecode::Op::LOADK);
            assert_eq!(pair[1], cigscript::cig_bytecode::Op::INSERTMAP);
        }
        assert_eq!(ops[ops.len() - 1], cigscript::cig_bytecode::Op::RET);
        let started = std::time::Instant::now();
        let p = cigscript::vm::load(verify_module(&m).unwrap()).unwrap();
        let mut run = interp(0);
        cigscript::vm::run_script(&mut run.interp, &p).unwrap();
        println!(
            "1,201 top-level names: the top level is {} instructions ({} words, {} constants, {} registers), {} of them the end's map; loaded and run in {:?}",
            ops.len(),
            main.instrs.len(),
            main.constants.len(),
            main.reg_count,
            ops.len() - end,
            started.elapsed()
        );
        for name in ["c", "s599", "p3", "nope"] {
            light_agrees(&src, name);
        }
    });
}

// ----- tight code: operands in place, constants, fused branches, steps ----------

/// Programs for the lowering's tight forms: a slot read with no copy, a
/// value made in its slot, a constant operand (`addk` ... `lek`, a
/// constant left operand swapped only where that is exact), a comparison
/// fused with its branch, and a loop's end folded into the next mark.
/// Each one's errors are the tree-walker's: code, message, line, column.
fn tight_corpus() -> Vec<(&'static str, String)> {
    let mut long_then = String::from("roll a = 1\nif a == 1 {\n");
    for _ in 0..80 {
        long_then.push_str("  exhale a\n");
    }
    long_then.push_str("} else {\n  exhale 0\n}\nif a != 1 {\n  exhale 2\n}\n");
    vec![
        ("addk-overflow", "roll a = 9223372036854775807\nexhale a + 1\n".into()),
        ("subk-type", "roll s = \"x\"\nexhale s - 1\n".into()),
        ("divk-zero", "roll a = 5\nexhale a / 0\n".into()),
        ("modk-zero", "roll a = 5\nexhale a % 0\n".into()),
        ("mulk-string", "roll n = 3\nexhale n * \"ab\"\n".into()),
        ("left-const-dynamic", "roll s = \"a\"\nexhale 1 + s\n".into()),
        ("left-const-eq", "roll s = \"a\"\nexhale 1 == s, \"a\" != s, 2 * 3.5\n".into()),
        ("ltk-type", "roll s = \"a\"\nexhale s < 1\n".into()),
        ("gt-nan", "roll n = math.sqrt(-1.0)\nexhale n > 1.0\n".into()),
        (
            "branch-type",
            "roll s = \"a\"\nif s > 1 {\n  exhale 1\n} else {\n  exhale 2\n}\n".into(),
        ),
        (
            "branch-nan",
            "roll n = math.sqrt(-1.0)\nroll m = 1.0\nif n <= m {\n  exhale 1\n}\n".into(),
        ),
        (
            "every-branch",
            "roll i = 0\nroll seen = []\nwhile i < 6 {\n  if i == 2 {\n    seen.push(\"eq\")\n  }\n  if i != 3 {\n    seen.push(\"ne\")\n  }\n  if i < 1 {\n    seen.push(\"lt\")\n  }\n  if i <= 1 {\n    seen.push(\"le\")\n  }\n  if i > 4 {\n    seen.push(\"gt\")\n  } else {\n    seen.push(\"ngt\")\n  }\n  if i >= 4 {\n    seen.push(\"ge\")\n  }\n  if not (i == 5) {\n    seen.push(\"not\")\n  }\n  i += 1\n}\nroll j = 9\nwhile j >= 7 {\n  j -= 1\n}\nroll k = 0\nwhile k != 3 {\n  k += 1\n}\nroll done = false\nwhile not done {\n  done = true\n}\nexhale seen, j, k\n".into(),
        ),
        (
            "failing-op-keeps-slot",
            "roll a = 9223372036854775807\ntry {\n  a = a + 1\n} ashtray e {\n  exhale e.message\n}\nroll b = 4\ntry {\n  b = b / 0\n} ashtray e {\n  exhale e.code\n}\nroll c = 2\nfor i in 0..3 {\n  try {\n    c *= 4611686018427387904\n  } ashtray e {\n    exhale i, e.message\n  }\n}\nexhale a, b, c\n".into(),
        ),
        (
            "read-then-written",
            "roll a = 1\nroll b = a\na = 5\nexhale a, b\nroll i = 0\nroll prev = 0\nwhile i < 3 {\n  prev = i\n  i += 1\n  exhale prev, i\n}\nroll x = 1\nx = x + x * x\nroll y = x\nx = y - x\nexhale x, y\nroll p = 1\nstick q = p\np = 7\nexhale p, q\nroll u = 2\nstick w = u * u\nu += 1\nexhale w + u, u\n".into(),
        ),
        (
            "loop-end-then-mark",
            "roll k = 0\nif k == 0 {\n  while k < 2 {\n    k += 1\n  }\n} else {\n  k = 9\n}\nroll n = 0\nfor i in 0..3 {\n  roll j = 0\n  while j < i {\n    j += 1\n    n += j\n  }\n  n += 1\n}\nexhale k, n\n".into(),
        ),
        ("long-then", long_then),
    ]
}

/// Every tight-corpus program at -O0 and -O1 runs as the tree-walker
/// does, with every step budget from 1 to one past its total.
#[test]
fn the_tight_forms_run_like_the_interpreter() {
    big_stack(|| {
        for (name, src) in tight_corpus() {
            let (_, total) = tree_walker(&src, 0);
            for level in [0, 1] {
                let m = compile(&src, level);
                for max in std::iter::once(0).chain(1..=total + 1) {
                    let (want, want_steps) = tree_walker(&src, max);
                    let (got, got_steps) = vm(&m, max);
                    assert_eq!(got, want, "{name} -O{level} --max-steps {max}:\n{src}");
                    assert_eq!(got_steps, want_steps, "{name} -O{level} --max-steps {max}");
                }
            }
        }
    });
}

/// The forms are there: a constant operand, a fused branch of each kind,
/// a slot updated in place, and a branch too far for the fused jump's
/// 8-bit offset in the long form.
#[test]
fn the_lowering_writes_the_tight_forms() {
    let text = |src: &str, level| bc::disassemble(&compile(src, level));
    for level in [0, 1] {
        let t = text(
            "roll i = 0\nwhile i < 9 {\n  i += 1\n}\nexhale i % 7\n",
            level,
        );
        assert!(t.contains("ltj       R0,"), "-O{level}:\n{t}");
        assert!(t.contains("addk      R0, R0,"), "-O{level}:\n{t}");
        assert!(t.contains("modk"), "-O{level}:\n{t}");
        let t = text(
            "roll a = 1\nroll b = 2\nif a == b {\n  exhale 1\n}\nif a != b {\n  exhale 2\n}\nif a > b {\n  exhale 3\n}\nif a >= b {\n  exhale 4\n}\n",
            level,
        );
        for op in ["nej", "eqj", "lej", "ltj"] {
            assert!(t.contains(op), "-O{level} {op}:\n{t}");
        }
        assert!(!t.contains("not "), "-O{level}:\n{t}");
        let far = tight_corpus()
            .into_iter()
            .find(|(n, _)| *n == "long-then")
            .map(|(_, s)| s)
            .expect("long-then");
        let t = text(&far, level);
        assert!(!t.contains("nej"), "-O{level}: too far for nej:\n{t}");
        assert!(t.contains("eqj"), "-O{level}: `a != 1` near:\n{t}");
    }
}

// ----- index operations: one instruction, its positions in trailing `nop`s -----

/// Index reads and stores of every kind of object with every kind of
/// index, as plain statements, in a `try`, in a loop, as an argument, as
/// an operand and nested, out of range and with a missing key; plain and
/// compound stores; the operands in `roll`s, so -O1 keeps them as values,
/// and in `stick`s, so -O1 forwards them as constants.
fn index_corpus() -> Vec<(String, String)> {
    let objects = [
        ("list", "[10, 20]"),
        ("string", "\"ab\""),
        ("map", "{a: 1, b: 2}"),
        ("null", "null"),
        ("int", "5"),
        ("bool", "true"),
        ("function", "pack(x) => x"),
    ];
    let indexes = [
        ("int", "0"),
        ("negative", "-1"),
        ("past-end", "5"),
        ("float", "1.5"),
        ("string", "\"a\""),
        ("missing-key", "\"zz\""),
        ("bool", "false"),
        ("null", "null"),
        ("list", "[0]"),
    ];
    let shapes = [
        ("read", "exhale o[k]\n"),
        ("read-spaced", "exhale 1 ==   o[ k ]\n"),
        ("read-arg", "exhale str(o[k]), 1\n"),
        ("read-operand", "roll t = o[k] == 2\nexhale t\n"),
        (
            "read-try",
            "try {\n  exhale o[k]\n} ashtray e {\n  exhale e.message, e.line\n}\nexhale \"after\"\n",
        ),
        (
            "read-loop",
            "for i in 0..2 {\n  exhale i, o[k]\n}\n",
        ),
        ("read-nested", "roll ks = [k]\nexhale o[ks[0]]\n"),
        ("read-nested-outer", "roll w = [o]\nexhale w[0][k]\n"),
        ("store", "o[k] = 7\nexhale o\n"),
        ("store-spaced", "o  [  k ] = 7\nexhale o\n"),
        (
            "store-try",
            "try {\n  o[k] = 7\n} ashtray e {\n  exhale e.message, e.line\n}\nexhale o\n",
        ),
        ("store-loop", "for i in 0..2 {\n  o[k] = i\n}\nexhale o\n"),
        ("store-nested", "roll w = [o]\nw[0][k] = 7\nexhale w\n"),
        ("store-index-of-index", "roll ks = [k]\no[ks[0]] = 7\nexhale o\n"),
        ("compound", "o[k] += 1\nexhale o\n"),
        ("compound-nested", "roll w = [o]\nw[0][k] *= 2\nexhale w\n"),
    ];
    let mut c = Vec::new();
    for (on, o) in objects {
        for (kn, k) in indexes {
            for (sn, s) in shapes {
                for decl in ["roll", "stick"] {
                    c.push((
                        format!("{on}[{kn}] {sn} {decl}"),
                        format!("{decl} o = {o}\n{decl} k = {k}\n{s}"),
                    ));
                }
            }
        }
    }
    c
}

/// Every index program at -O0 and -O1 runs as the tree-walker does, with
/// no budget and with every step budget from 1 to one past its total:
/// the value, or the error's code, message, hint, line and column.
#[test]
fn an_index_error_is_raised_where_the_tree_walker_raises_it() {
    big_stack(|| {
        let (mut runs, mut errors) = (0, 0);
        for (name, src) in index_corpus() {
            let (want, total) = tree_walker(&src, 0);
            errors += usize::from(want.end.is_some());
            for level in [0, 1] {
                let m = compile(&src, level);
                for max in std::iter::once(0).chain(1..=total + 1) {
                    let (want, want_steps) = tree_walker(&src, max);
                    let (got, got_steps) = vm(&m, max);
                    assert_eq!(got, want, "{name} -O{level} --max-steps {max}:\n{src}");
                    assert_eq!(got_steps, want_steps, "{name} -O{level} --max-steps {max}");
                    runs += 1;
                }
            }
        }
        println!(
            "{runs} runs agree ({} programs, {errors} of them stop on an error)",
            index_corpus().len()
        );
    });
}

/// Member reads and stores of every kind of object: plain, `?.` and
/// compound, as plain statements, in a `try`, in a loop, as an argument, as
/// an operand and nested, with a constant, a variable and a call that
/// changes the object on the right.
fn member_corpus() -> Vec<(String, String)> {
    let objects = [
        ("map", "{k: 3, j: 1}"),
        ("map-float", "{j: 0, k: 1.5}"),
        ("map-string", "{k: \"s\"}"),
        ("map-null", "{k: null}"),
        ("map-without", "{j: 1}"),
        ("empty", "{}"),
        ("list", "[10, 20]"),
        ("string", "\"ab\""),
        ("null", "null"),
        ("int", "5"),
        ("bool", "true"),
        ("function", "pack(x) => x"),
    ];
    let shapes = [
        ("read", "exhale o.k\n"),
        ("safe", "exhale o?.k\n"),
        ("safe-spaced", "exhale 1 ==   o  ?.  k\n"),
        ("safe-chained", "exhale o?.k?.j\n"),
        ("safe-default", "exhale o?.k ?? 7, o?.zz ?? 8\n"),
        ("safe-arg", "exhale str(o?.k), 1\n"),
        ("safe-over-itself", "roll p = o\np = p?.k\nexhale p\n"),
        (
            "safe-try",
            "try {\n  exhale o?.k\n} ashtray e {\n  exhale e.message, e.line\n}\nexhale \"after\"\n",
        ),
        (
            "safe-loop",
            "roll os = [o, {k: 1}, null, {}, o]\nfor p in os {\n  exhale p?.k\n}\n",
        ),
        ("store", "o.k = 7\nexhale o\n"),
        ("add", "o.k += 1\nexhale o\n"),
        ("add-spaced", "o  .  k += 1\nexhale o\n"),
        ("sub", "o.k -= 1.5\nexhale o\n"),
        ("mul", "o.k *= 2\nexhale o\n"),
        ("div", "o.k /= 0\nexhale o\n"),
        ("add-text", "o.k += \"t\"\nexhale o\n"),
        ("add-null", "o.k += null\nexhale o\n"),
        ("add-variable", "roll n = 4\no.k += n\nexhale o\n"),
        ("add-itself", "o.k += o.k\nexhale o\n"),
        (
            "add-changed-by-its-right",
            "pull f() {\n  o.k = 10\n  snuff 1\n}\no.k += f()\nexhale o\n",
        ),
        (
            "add-try",
            "try {\n  o.k += 1\n} ashtray e {\n  exhale e.message, e.line\n}\nexhale o\n",
        ),
        ("add-loop", "for i in 0..3 {\n  o.k += i\n}\nexhale o\n"),
        ("add-nested", "roll w = [o]\nw[0].k += 1\nexhale w\n"),
        ("add-in-a-map", "roll w = {o: o}\nw.o.k *= 2\nexhale w\n"),
        ("add-to-a-new-key", "o.zz += 1\nexhale o\n"),
    ];
    let mut c = Vec::new();
    for (on, o) in objects {
        for (sn, s) in shapes {
            for decl in ["roll", "stick"] {
                c.push((
                    format!("{on}.k {sn} {decl}"),
                    format!("{decl} o = {o}\n{s}"),
                ));
            }
        }
    }
    c
}

/// Every member program at -O0 and -O1 runs as the tree-walker does, with
/// no budget and with every step budget from 1 to one past its total:
/// the value, or the error's code, message, hint, line and column.
#[test]
fn a_member_error_is_raised_where_the_tree_walker_raises_it() {
    big_stack(|| {
        let (mut runs, mut errors) = (0, 0);
        for (name, src) in member_corpus() {
            let (want, total) = tree_walker(&src, 0);
            errors += usize::from(want.end.is_some());
            for level in [0, 1] {
                let m = compile(&src, level);
                for max in std::iter::once(0).chain(1..=total + 1) {
                    let (want, want_steps) = tree_walker(&src, max);
                    let (got, got_steps) = vm(&m, max);
                    assert_eq!(got, want, "{name} -O{level} --max-steps {max}:\n{src}");
                    assert_eq!(got_steps, want_steps, "{name} -O{level} --max-steps {max}");
                    runs += 1;
                }
            }
        }
        println!(
            "{runs} runs agree ({} programs, {errors} of them stop on an error)",
            member_corpus().len()
        );
    });
}

/// The instructions of the pull `f`, by name, but for its step counts, and
/// a `nop` with what it says.
fn ops_of_f(m: &cig_bytecode::Module) -> Vec<String> {
    let listing = bc::disassemble(m);
    let lines = listing.lines().map(str::trim_start);
    lines
        .skip_while(|l| !(l.starts_with("fn ") && l.contains(" f (")))
        .skip(1)
        .take_while(|l| !l.starts_with("fn "))
        .filter_map(|l| {
            let mut words = l.split_whitespace();
            words.next()?.parse::<u32>().ok()?;
            let op = words.next().filter(|op| *op != "steps")?;
            Some(match (op, words.next()) {
                ("nop", Some(said)) => format!("nop {said}"),
                _ => op.to_string(),
            })
        })
        .collect()
}

/// A short form is one read, what it computes and one store: no builtin is
/// asked what the operands are, and a constant is read from the pool. The
/// `nop`s after the read say which read it is.
#[test]
fn a_short_form_reads_once_and_asks_no_builtin() {
    let cases = [
        ("o.k += 1", &["getfield", "nop", "addk", "setfield"][..]),
        ("o.k -= n", &["getfield", "nop", "sub", "setfield"]),
        ("o[n] *= 2", &["getindex", "nop", "nop", "mulk", "setindex"]),
        ("o[n] /= n", &["getindex", "nop", "nop", "div", "setindex"]),
        ("n = o?.k", &["getfield", "nop 1"]),
    ];
    for level in [0, 1] {
        for (form, want) in cases {
            let src =
                format!("pull f(o, n) {{\n  {form}\n  snuff n\n}}\nexhale f({{k: 1}}, \"k\")\n");
            let ops = ops_of_f(&compile(&src, level));
            assert_eq!(&ops[..want.len()], want, "-O{level} {form}: {ops:?}");
            // And the value back, with a move at the most.
            let rest: Vec<&str> = ops[want.len()..].iter().map(String::as_str).collect();
            let more = rest.iter().all(|op| ["mov", "ret"].contains(op));
            assert!(more && rest.len() <= 3, "-O{level} {form}: {ops:?}");
        }
    }
}

/// An index read is one `getindex` and a `nop`, a plain store one
/// `setindex` and two `nop`s, with no `type_of`; the `nop`s carry the
/// index's and the object's positions.
#[test]
fn an_index_is_one_instruction_and_its_positions() {
    for level in [0, 1] {
        let m = compile(
            "roll xs = [1, 2]\nroll i = 1\nroll v = xs[i]\nxs [ i] = v\nexhale xs\n",
            level,
        );
        let t = bc::disassemble(&m);
        assert!(!t.contains("callb"), "-O{level}:\n{t}");
        assert!(!t.contains("eqk"), "-O{level}:\n{t}");
        let ops: Vec<&str> = t
            .lines()
            .filter_map(|l| l.split_whitespace().nth(1))
            .collect();
        let at = |op: &str| ops.iter().position(|o| *o == op).expect(op);
        let (g, s) = (at("getindex"), at("setindex"));
        assert_eq!(ops[g + 1], "nop", "-O{level}:\n{t}");
        assert_ne!(ops[g + 2], "nop", "-O{level}:\n{t}");
        assert_eq!(&ops[s + 1..s + 3], ["nop", "nop"], "-O{level}:\n{t}");
        // The rows: the read at 3:10, its index at 3:13; the store at
        // 4:1, its index at 4:6, its object at 4:1.
        let lines = t.lines().find(|l| l.starts_with("; fn 0 lines:")).unwrap();
        for row in ["@3:10", "@3:13", "@4:6"] {
            assert!(lines.contains(row), "-O{level} {row}: {lines}");
        }
    }
}

// ----- call arguments made in their window --------------------------------------

/// Calls whose arguments are made in their place in the window: by name,
/// by value, to builtins and to methods; nested calls in a later
/// argument, a value block between an argument and its call, arguments
/// that fail (in a `try` and not), in loops and in recursion, a closure,
/// a list, a map, an index, a member and an interpolation as arguments,
/// a captured slot and a slot read with no copy beside them.
fn window_corpus() -> Vec<(&'static str, &'static str)> {
    vec![
        ("by-name", "pull f(a, b) {\n  snuff a * 10 + b\n}\nroll x = 3\nexhale f(x + 1, x * 2), f(1, 2)\n"),
        ("nested", "pull f(a, b) {\n  snuff a - b\n}\npull g(a, b, c) {\n  snuff a + b * c\n}\nroll x = 2\nexhale f(x + 1, g(x * 2, f(x - 1, 7), x + 5)), g(f(1, x), x, x + x)\n"),
        ("value-block-between", "pull f(a, b, c) {\n  snuff [a, b, c]\n}\nroll n = null\nroll y = 4\nexhale f(y + 1, n ?? 9, y > 3 and y < 9), f(y - 1, y or 0, n?.k)\n"),
        ("fails-in-try", "pull f(a, b) {\n  snuff a + b\n}\nroll z = 0\nroll s = \"x\"\ntry {\n  exhale f(1 / z, 2)\n} ashtray e {\n  exhale e.message, e.line\n}\ntry {\n  exhale f(2, s - 1)\n} ashtray e {\n  exhale e.message, e.line\n}\nexhale f(3, 4)\n"),
        ("fails-top", "pull f(a, b) {\n  snuff a + b\n}\nroll xs = [1]\nexhale f(5, xs[3])\n"),
        ("fails-second", "roll m = {a: 1}\nexhale str(m.a + 1), str(m.zz)\n"),
        ("loop", "roll t = []\nfor i in 0..5 {\n  t.push(i * 2)\n  t.push(str(i + 1))\n}\nroll j = 0\nwhile j < 3 {\n  t.push(len(\"${j}x\"))\n  j += 1\n}\nexhale t\n"),
        ("recursion", "pull fib(n) {\n  if n < 2 {\n    snuff n\n  }\n  snuff fib(n - 1) + fib(n - 2)\n}\npull fact(n, acc) {\n  if n <= 1 {\n    snuff acc\n  }\n  snuff fact(n - 1, acc * n)\n}\nexhale fib(12), fact(10, 1)\n"),
        ("by-value", "roll f = pack(a, b) => a + b\nroll g = f\nroll x = 1\nexhale g(x + 1, x * 3), [f][0](x, x + 9)\n"),
        ("methods", "roll xs = [3, 1, 2]\nroll s = \"abc\"\nexhale xs.map(pack(x) => x * 2), s.contains(\"b\"), xs.filter(pack(x) => x > 1).len(), s.replace(\"a\", str(xs[0] + 1))\n"),
        ("made-values", "pull f(a, b, c, d) {\n  snuff \"${a} ${b} ${c} ${d}\"\n}\nroll m = {k: 5}\nroll xs = [7, 8]\nexhale f([1, xs[1]], {q: m.k}, \"v${m.k}\", xs[0]), len([m.k, 2]), keys({z: 1})\n"),
        ("captured", "roll c = 1\nroll inc = pack() {\n  c += 1\n  snuff c\n}\npull f(a, b) {\n  snuff a * 100 + b\n}\nexhale f(c + 1, inc()), f(inc(), c * 2), c\n"),
        ("slot-beside", "pull f(a, b, c) {\n  snuff a - b - c\n}\nroll a = 10\nroll b = 3\nexhale f(a, b + 1, a), f(b * 2, a, b)\nb = f(b + 1, b, b - 1)\nexhale b\n"),
        ("arg-then-write", "pull f(a, b) {\n  snuff [a, b]\n}\nroll x = 1\nroll y = x + 1\nx = 5\nexhale f(y + 0, x), f(x + 1, x)\nx = f(x * 2, x)[0]\nexhale x\n"),
        ("builtins", "roll n = 16\nexhale math.sqrt(n * 1.0), str(n % 5), type_of(n / 2), range(n - 14, n - 10)\n"),
        ("error-positions", "pull f(a, b) {\n  snuff a\n}\nroll s = \"x\"\nroll n = 1\nexhale f(n, s * s)\n"),
        ("repeated", "roll n = 3\npull more(x) {\n  n += x\n  exhale \"more\", n\n  snuff n\n}\nexhale [0].repeat(n), [null].repeat(more(1)), [\"a\"].repeat(more(2)).len()\nexhale [n].repeat(more(1)), [1.5, n].repeat(more(-5)), [\"a${n}\"].repeat(more(1))\nfor wrong in [\"x\", null, 2.5, -9] {\n  try {\n    exhale [true].repeat(more(wrong))\n  } ashtray e {\n    exhale e.message, e.line, n\n  }\n  try {\n    exhale [true].repeat(wrong)\n  } ashtray e {\n    exhale e.message, e.line\n  }\n}\nexhale [1]?.repeat(2), [1].repeat(1), [1].repeat(0)\nexhale [7].repeat(more(\n  2))\nexhale [7].repeat(\n  \"at its own place\")\n"),
    ]
}

/// Every window program at -O0 and -O1 runs as the tree-walker does,
/// with no budget and with every step budget from 1 to one past its
/// total.
#[test]
fn arguments_made_in_their_window_run_like_the_interpreter() {
    big_stack(|| {
        let mut runs = 0;
        for (name, src) in window_corpus() {
            let (_, total) = tree_walker(src, 0);
            for level in [0, 1] {
                let m = compile(src, level);
                for max in std::iter::once(0).chain(1..=total + 1) {
                    let (want, want_steps) = tree_walker(src, max);
                    let (got, got_steps) = vm(&m, max);
                    assert_eq!(got, want, "{name} -O{level} --max-steps {max}:\n{src}");
                    assert_eq!(got_steps, want_steps, "{name} -O{level} --max-steps {max}");
                    runs += 1;
                }
            }
        }
        println!("{runs} runs agree");
    });
}

/// An argument read only by its call is made in the window: `fib`'s two
/// calls move nothing, and a slot read with no copy is still moved.
#[test]
fn an_argument_is_made_in_its_window() {
    for level in [0, 1] {
        let t = bc::disassemble(&compile(
            "pull fib(n) {\n  if n < 2 {\n    snuff n\n  }\n  snuff fib(n - 1) + fib(n - 2)\n}\nexhale fib(5)\n",
            level,
        ));
        let pull = t.split("fn 1 fib (").nth(1).expect("the pull");
        let pull = pull.split("\n\n").next().unwrap_or(pull);
        assert!(!pull.contains("mov "), "-O{level}:\n{t}");
        // By index: `fib` needs no closure, so no `getup` reads one.
        assert_eq!(pull.matches("callf ").count(), 2, "-O{level}:\n{t}");
        assert!(
            !pull.contains("call ") && !pull.contains("getup"),
            "-O{level}:\n{t}"
        );
        let t = bc::disassemble(&compile("roll a = 1\nexhale str(a)\n", level));
        assert!(
            t.contains("mov "),
            "-O{level}: a slot read with no copy is moved:\n{t}"
        );
    }
}

/// A list of one constant that is repeated is made when the count is there: whoever makes it can
/// have the room for all of it at once. Any other is made where it's written.
#[test]
fn a_list_to_be_repeated_is_made_when_its_count_is_known() {
    let constants = ["0", "null", "true", "2.5", "\"a\""].map(|one| (one, true));
    let others = ["n", "\"a${n}\"", "1, 2", "", "[0]", "n + 1"].map(|other| (other, false));
    for (items, is_last) in constants.into_iter().chain(others) {
        let src = format!("pull f(n) {{\n  snuff [{items}].repeat(n % 7)\n}}\nexhale f(9)\n");
        for level in [0, 1] {
            let ops = ops_of_f(&compile(&src, level));
            let of = |names: &[&str]| ops.iter().rposition(|op| names.contains(&op.as_str()));
            let (made, count) = (of(&["listof", "newlist"]), of(&["modk", "mod"]));
            let both = made.zip(count).expect("a list and its count");
            assert_eq!(both.0 > both.1, is_last, "-O{level} [{items}]: {ops:?}");
        }
    }
}

// ----- a forwarded value made in its slot ---------------------------------------

/// Values -O1 forwards past their `stick` (or that a store also reads)
/// with readers after the store: in the same block, in a branch, in a
/// loop's condition and body, as a `for`'s bounds, in a `try` and its
/// catch, beside a slot written in a nested block, redeclared each turn
/// of a loop, and captured by a closure.
fn slot_corpus() -> Vec<(&'static str, &'static str)> {
    vec![
        ("same-block", "roll x = 3\nstick d = x * 2 + 1\nstick e = d * d\nexhale d, e, d + e\n"),
        ("nested-loops", "stick w = 4\nstick h = 3\nroll n = 0\nfor y in 0..h {\n  for x in 0..w {\n    stick c = 2.0 * x / w - 1.5\n    roll k = 0\n    while k < 3 and c < 1.0 {\n      n += 1\n      k += 1\n    }\n    if c > 0.0 {\n      n += 10\n    }\n  }\n}\nexhale n\n"),
        ("branches", "roll a = 5\nstick b = a - 2\nif b > 1 {\n  exhale b\n} else {\n  exhale -b\n}\nwhile b < 0 {\n  exhale \"never\"\n}\nexhale b\n"),
        ("for-bounds", "roll s = 2\nstick n = 3 * s\nroll t = 0\nfor i in 0..n {\n  t += i + n\n}\nexhale t, n\n"),
        ("try-catch", "roll z = 0\nstick q = z + 7\ntry {\n  exhale q / z\n} ashtray e {\n  exhale e.message, q\n}\nexhale q\n"),
        ("slot-written-nested", "roll a = 1\nroll b = a + 1\nexhale b\nfor i in 0..3 {\n  b = b + i\n}\nexhale b\nroll c = a * 4\nif a == 1 {\n  c = 0\n}\nexhale c\n"),
        ("redeclared-per-turn", "roll out = []\nfor i in 0..4 {\n  stick sq = i * i\n  if sq % 2 == 0 {\n    out.push(sq)\n  }\n  roll j = 0\n  while j < sq {\n    j += 3\n  }\n  out.push(j - sq)\n}\nexhale out\n"),
        ("captured", "roll base = 2\nstick k = base * 5\nroll f = pack(x) => x + k\nexhale f(1), k\n"),
        ("stored-again", "roll a = 2\nroll v = a * 3\nroll w = v\nv = 1\nexhale v, w\nroll p = a + 1\nroll q = p\nfor i in 0..2 {\n  q += p\n}\nexhale p, q\n"),
        ("index-member-into-slot", "roll xs = [[1, 2], [3]]\nroll m = {inner: {k: 5}, n: 1}\nroll x = 0\nfor i in 0..3 {\n  try {\n    x = xs[i]\n  } ashtray e {\n    exhale e.message, e.line, x\n  }\n}\nroll y = 9\ntry {\n  y = m.zz\n} ashtray e {\n  exhale e.message, y\n}\nroll ys = xs\nys = ys[0]\nys = ys[1]\nroll mm = m\nmm = mm.inner\nmm = mm.k\nstick c = xs[1]\nstick d = m.n\nfor j in 0..2 {\n  exhale c, d + j\n}\nexhale x, y, ys, mm\n"),
        ("fails-into-slot", "roll a = 9223372036854775807\nroll b = 0\nfor i in 0..2 {\n  try {\n    b = a + i\n  } ashtray e {\n    exhale e.message, b\n  }\n}\nexhale b\n"),
    ]
}

/// Every slot program at -O0 and -O1 runs as the tree-walker does, with
/// no budget and every step budget from 1 to one past its total.
#[test]
fn a_forwarded_value_made_in_its_slot_runs_like_the_interpreter() {
    big_stack(|| {
        let mut runs = 0;
        for (name, src) in slot_corpus() {
            let (_, total) = tree_walker(src, 0);
            for level in [0, 1] {
                let m = compile(src, level);
                for max in std::iter::once(0).chain(1..=total + 1) {
                    let (want, want_steps) = tree_walker(src, max);
                    let (got, got_steps) = vm(&m, max);
                    assert_eq!(got, want, "{name} -O{level} --max-steps {max}:\n{src}");
                    assert_eq!(got_steps, want_steps, "{name} -O{level} --max-steps {max}");
                    runs += 1;
                }
            }
        }
        println!("{runs} runs agree");
    });
}

/// -O1 writes no more instructions than -O0 where it forwards a `stick`
/// into a nested loop: the value is made in its slot, with no move.
#[test]
fn a_forwarded_stick_is_made_in_its_slot() {
    let src = "stick w = 4\nroll n = 0\nfor x in 0..w {\n  stick c = 2.0 * x / w - 1.5\n  roll k = 0\n  while k < 3 {\n    n += c\n    k += 1\n  }\n}\nexhale n\n";
    let count = |level| {
        let t = bc::disassemble(&compile(src, level));
        t.lines()
            .filter(|l| l.starts_with("  0") || l.starts_with("    0"))
            .count()
    };
    assert!(count(1) <= count(0), "-O1 {} > -O0 {}", count(1), count(0));
    let t = bc::disassemble(&compile(src, 1));
    assert!(
        !t.contains("subk") || {
            let after = t.split("subk").nth(1).unwrap_or("");
            let next = after.lines().nth(1).unwrap_or("");
            !next.contains("mov ")
        },
        "-O1: the value is moved into its slot:\n{t}"
    );
}

/// The slot a value is made in must hold it at every reader. A pass that
/// forwards a value to a reader past a store of its slot (none of ours
/// does: they forward `stick`s) leaves the value read where the slot was
/// written over: then the value keeps its own register. The CIR here is
/// the lowered source with the reader pointed at the first value by hand,
/// so the expected output is the CIR's, not the source's.
#[test]
fn a_value_is_not_made_in_a_slot_written_before_its_reader() {
    /// Point the `exhale`s numbered in `which` (in lowering order) at
    /// `to`.
    fn point(b: &mut Block, which: &[usize], seen: &mut usize, to: ValueId) {
        for i in &mut b.instrs {
            if let Kind::Exhale(vs) = &mut i.kind {
                if which.contains(seen) {
                    vs[0] = to;
                }
                *seen += 1;
            }
            for nested in i.kind.blocks_mut() {
                point(nested, which, seen, to);
            }
        }
    }
    let cases = [
        // Written in a nested block of the reader's own instruction.
        (
            "roll x = 1\nroll a = x + 1\nfor i in 0..3 {\n  exhale a\n  a = i * 10\n}\n",
            0,
            "2\n2\n2\n",
        ),
        // Written between the store and the reader.
        (
            "roll x = 1\nroll a = x + 1\nexhale a\na = 7\nexhale a\n",
            1,
            "2\n2\n",
        ),
    ];
    for (src, which, want) in cases {
        let mut m = cigscript::lower::cir::lower_source(src, "t.cig").expect("lowers");
        let main = &mut m.funcs[0];
        let first = main
            .body
            .instrs
            .iter()
            .filter_map(|i| match i.kind {
                Kind::Decl(_, v) => Some(v),
                _ => None,
            })
            .nth(1)
            .expect("the decl of `a`");
        // That `exhale a` reads the first value.
        point(&mut main.body, &[which], &mut 0, first);
        let module = bc::lower(&m).expect("lowers to bytecode");
        let (got, _) = vm(&module, 0);
        assert_eq!(got.printed, want, "{src}\n{}", bc::disassemble(&module));
    }
}

// ----- constants made once, before their loop -----------------------------------

/// Loops whose constants are made once before the outermost loop around
/// them: a loop entered no times and then twice, left by `break` and
/// entered again, `continue`, a `try` around a loop that fails mid-turn
/// and is entered again, a failing turn caught inside the loop, a call
/// and a recursive call inside the loop, a call inside an argument,
/// nested loops sharing a constant, closures made in the loop, every
/// kind of constant (null, a bool, a small and a large int, a float, a
/// string) as an operand, a comparison, an index and an item, and a
/// function with more than 255 registers live around its loop.
fn hoist_corpus() -> Vec<(&'static str, String)> {
    let mut wide = String::new();
    for k in 0..260 {
        wide.push_str(&format!("roll v{k} = {k}\n"));
    }
    // A list literal takes its constants from the pool; `exhale` reads its
    // parts from registers, so its constants are the ones to be made.
    wide.push_str("roll t = []\nroll i = 0\nwhile i < 3 {\n  t.push([i, 2.5, \"w\", null, i == 1])\n  exhale i, 2.5, \"w\"\n  i += 1\n}\nexhale t, v0 + v259\n");
    vec![
        ("zero-then-twice", "pull f(n) {\n  roll out = []\n  roll i = 0\n  while i < n {\n    out.push([i * 2.5, \"c\", null, i == 3, 70000])\n    i += 1\n  }\n  snuff out\n}\nexhale f(0), f(2), f(0), f(4)\n".into()),
        ("break-and-again", "roll t = []\nfor r in 0..3 {\n  roll k = 0\n  while true {\n    if k >= 2 {\n      break\n    }\n    t.push([k, 100000, -70000])\n    k += 1\n  }\n  for j in 0..r {\n    if j == 1 {\n      continue\n    }\n    t.push([j, -7, false])\n  }\n}\nexhale t\n".into()),
        ("fails-mid-turn", "roll xs = [1, 0, 2, \"q\"]\nroll s = 0\nfor x in xs {\n  try {\n    s += 10 / x\n    s += [5, 6][1]\n  } ashtray e {\n    exhale e.message, e.line, 7.5\n  }\n}\nexhale s\n".into()),
        ("loop-in-try", "pull g(n) {\n  roll acc = []\n  try {\n    for i in 0..n {\n      acc.push([i, \"x\" + str(i), 3 - i])\n      roll q = 6 / (2 - i)\n      acc.push(q)\n    }\n  } ashtray e {\n    acc.push(e.message)\n  } finally {\n    acc.push(\"done\")\n  }\n  snuff acc\n}\nfor r in 0..4 {\n  exhale g(r + 1)\n}\n".into()),
        ("recursion-in-loop", "pull walk(d) {\n  roll out = 0\n  roll i = 0\n  while i < 3 {\n    if d > 0 {\n      out += walk(d - 1) * 2\n    }\n    out += [10, 20, 30][i]\n    i += 1\n  }\n  snuff out\n}\nexhale walk(3)\n".into()),
        ("call-in-argument", "pull f(a, b) {\n  snuff a * 10 + b\n}\nroll t = 0\nfor i in 0..4 {\n  t += f(f(i, 2), f(3, i)) - [1, 2][0]\n  t = t % 1000\n  exhale t, 1000\n}\n".into()),
        ("every-kind", "roll n = null\nroll out = []\nroll i = 0\nwhile i < 3 {\n  if n == null {\n    out.push(\"null\")\n  }\n  if (i == 1) == true {\n    out.push(\"one\")\n  }\n  if i * 1.5 > 2.0 {\n    out.push(1.5 * i)\n  }\n  if \"a${i}\" == \"a2\" {\n    out.push(\"two\")\n  }\n  out.push(-40000 + i)\n  out.push([null, true, false, 0.0, -0.0, \"\"])\n  i += 1\n}\nexhale out\n".into()),
        ("nested-shared", "roll t = []\nfor a in 0..3 {\n  t.push([a, 9])\n  for b in 0..2 {\n    t.push([b, 9, \"s\"])\n    roll c = 0\n    while c < 2 {\n      t.push([\"s\", 9])\n      c += 1\n    }\n  }\n}\nexhale t.len(), t[5], t[17]\n".into()),
        ("closures-in-loop", "roll fs = []\nfor i in 0..3 {\n  stick k = i * 2\n  fs.push(pack(x) => x + k + 100)\n}\nroll out = []\nfor f in fs {\n  out.push([f(1), 5])\n}\nexhale out\n".into()),
        ("store-of-constant", "roll a = 0\nroll b = 0\nroll i = 0\nwhile i < 3 {\n  a = 4\n  exhale a, b\n  b = \"z\"\n  a = a + i\n  i += 1\n}\nexhale a, b\n".into()),
        ("past-255", wide),
    ]
}

/// Every program whose loops have constants made before them runs as
/// the tree-walker does, at -O0 and -O1, with no budget and with every
/// step budget from 1 to one past its total.
#[test]
fn constants_made_before_their_loop_run_like_the_interpreter() {
    big_stack(|| {
        let mut runs = 0;
        for (name, src) in hoist_corpus() {
            let (_, total) = tree_walker(&src, 0);
            for level in [0, 1] {
                let m = compile(&src, level);
                for max in std::iter::once(0).chain(1..=total + 1) {
                    let (want, want_steps) = tree_walker(&src, max);
                    let (got, got_steps) = vm(&m, max);
                    assert_eq!(got, want, "{name} -O{level} --max-steps {max}:\n{src}");
                    assert_eq!(got_steps, want_steps, "{name} -O{level} --max-steps {max}");
                    runs += 1;
                }
            }
        }
        println!("{runs} runs agree");
    });
}

/// The pcs from a loop's first `steps k, 0` to its last back-edge.
fn loop_text(t: &str) -> String {
    let lines: Vec<&str> = t.lines().collect();
    let first = lines
        .iter()
        .position(|l| l.contains("steps     1, 0"))
        .expect("a loop");
    let last = lines
        .iter()
        .rposition(|l| l.contains(" loop ") || l.contains(" forloop "))
        .expect("a back-edge");
    lines[first..=last].join("\n")
}

/// A constant an instruction in a loop reads from a register is made
/// once, before the loop, in a register below the loop's call windows
/// (a call that makes a frame has one: the callee's registers lie over
/// everything above it); one stored into a slot is made in the slot; one
/// a list form reads is read from the pool and never made; past 255
/// registers it is made where it is read.
#[test]
fn a_loops_constants_are_made_before_it() {
    for level in [0, 1] {
        let src = "pull id(x) {\n  snuff x\n}\nroll is = [true, true, true, true]\nroll m = 0\nroll n = 3\nwhile m <= n {\n  is[m] = false\n  exhale id(m), str(m), 2.5, \"x\"\n  m += 1\n}\nexhale is\n";
        let t = bc::disassemble(&compile(src, level));
        let body = loop_text(&t);
        assert!(!body.contains("load"), "-O{level}:\n{t}");
        let before = t.split("steps     1, 0").next().unwrap_or("");
        assert!(before.contains("loadbool"), "-O{level}:\n{t}");
        // Below the call's window.
        let reg = |line: &str| -> u32 {
            line.split_whitespace()
                .nth(2)
                .and_then(|r| r.trim_start_matches('R').trim_end_matches(',').parse().ok())
                .expect("a register")
        };
        let made = before
            .lines()
            .filter(|l| l.contains("loadbool") || l.contains("loadk"))
            .map(reg)
            .max()
            .expect("the constants");
        let window = body
            .lines()
            .find(|l| l.contains(" callf "))
            .map(reg)
            .expect("a call");
        assert!(made < window, "-O{level}: R{made} >= R{window}:\n{t}");
        // `str(m)` reads `m` where it lies, and a list form's constant is
        // an operand of its list: nothing is loaded for either.
        assert!(body.contains("callb.l"), "-O{level}:\n{t}");
        let t = bc::disassemble(&compile(
            "roll t = []\nroll i = 0\nwhile i < 2 {\n  t = [i, 2.5, \"w\", true]\n  i += 1\n}\nexhale t\n",
            level,
        ));
        assert!(!loop_text(&t).contains("load"), "-O{level}:\n{t}");
        assert!(
            t.contains("L0 [R1, K0 (float 2.5), K1 (\"w\"), K2 (bool true)]"),
            "-O{level}:\n{t}"
        );
        // A constant stored into a slot is made there.
        let t = bc::disassemble(&compile(
            "roll a = 0\nroll i = 0\nwhile i < 2 {\n  a = 4\n  i += 1\n}\nexhale a\n",
            level,
        ));
        assert!(loop_text(&t).contains("loadint"), "-O{level}:\n{t}");
    }
    let wide = hoist_corpus()
        .into_iter()
        .find(|(n, _)| *n == "past-255")
        .map(|(_, s)| s)
        .expect("the wide program");
    big_stack(move || {
        let t = bc::disassemble(&compile(&wide, 0));
        assert!(loop_text(&t).contains("loadk"), "{t}");
    });
}

// ----- a bool constant as an operand ----------------------------------------------

/// A bool constant on either side of `==` and `!=`, and on the right of
/// every other operator, including the ones that fail (`+`, `<`) in a
/// `try` and not.
fn bool_k_corpus() -> Vec<(&'static str, &'static str)> {
    vec![
        ("compare", "roll xs = [true, false, null, 1, \"true\"]\nroll out = []\nfor x in xs {\n  roll a = x == true\n  roll b = false != x\n  roll c = true == x\n  out.push([a, b, c, x != false])\n}\nexhale out\n"),
        ("fails", "roll n = 1\ntry {\n  exhale n + true\n} ashtray e {\n  exhale e.message, e.line\n}\ntry {\n  exhale n < false\n} ashtray e {\n  exhale e.message, e.line\n}\nroll s = \"a\"\ntry {\n  exhale s * true\n} ashtray e {\n  exhale e.message, e.line\n}\nexhale n - false\n"),
    ]
}

/// The bool programs run as the tree-walker does at -O0 and -O1 and
/// every step budget; `== true` is one `eqk` with no `loadbool`.
#[test]
fn a_bool_constant_is_an_operand() {
    big_stack(|| {
        for (name, src) in bool_k_corpus() {
            let (_, total) = tree_walker(src, 0);
            for level in [0, 1] {
                let m = compile(src, level);
                for max in std::iter::once(0).chain(1..=total + 1) {
                    let (want, want_steps) = tree_walker(src, max);
                    let (got, got_steps) = vm(&m, max);
                    assert_eq!(got, want, "{name} -O{level} --max-steps {max}:\n{src}");
                    assert_eq!(got_steps, want_steps, "{name} -O{level} --max-steps {max}");
                }
            }
        }
    });
    for level in [0, 1] {
        let t = bc::disassemble(&compile(
            "roll x = len(\"ab\") > 1\nroll a = x == true\nexhale a\n",
            level,
        ));
        assert!(
            t.contains("eqk") && !t.contains("loadbool"),
            "-O{level}:\n{t}"
        );
    }
}

// ----- value blocks and callees made where they are read -------------------------

/// Value blocks (`and`, `or`, `??`, `?.`) whose subject or right side is
/// made in the block's register: each kind with subjects and right sides
/// of every kind, nested on either side, as a call's argument, as a
/// receiver, in a loop's condition, with a right side that fails (in a
/// `try` and not); callees and receivers made in their window: a list,
/// a map, a member, an index, a closure, a value block, a prelude name,
/// one that fails, a call inside an argument, and recursion.
fn short_corpus() -> Vec<(&'static str, &'static str)> {
    vec![
        ("each-kind", "roll n = null\nroll m = {a: {b: 2}, z: null}\nroll xs = [0, 1, \"\", \"s\", null, false, true, 2.5]\nroll out = []\nfor x in xs {\n  out.push([x and [x], x or 7, x ?? \"dflt\", m.a?.b, m.z?.b, n?.q, x == 1 or x == 2.5, not x and 3])\n}\nexhale out\n"),
        ("made-subjects", "roll m = {k: [1, 2], s: \"t\"}\nroll i = 1\nexhale m.k[i] and m.s, -i or 5, [i] ?? 0, \"${i}\" and {q: i}, (i < 2) or i, m.k ?? 1, len(m.s) and i * 3\n"),
        ("nested", "roll a = 0\nroll b = null\nroll c = 3\nexhale a and (b or c), (a or b) ?? c, b ?? (a and c) ?? 9, (c > 1 and (b ?? c) > 2) or a, a or b or c, a and b and c\n"),
        ("loop-condition", "roll k = 0\nroll done = false\nroll t = 0\nwhile k < 50 and not done {\n  t += k\n  if t > 100 {\n    done = true\n  }\n  k += 1\n}\nroll j = 0\nwhile j < 3 or (t > 1000 and j < 9) {\n  j += 1\n}\nexhale k, t, j\n"),
        ("rhs-fails", "roll s = \"x\"\nroll v = 1\nfor i in 0..3 {\n  try {\n    v = (i > 0) and s - i\n  } ashtray e {\n    exhale e.message, e.line, v\n  }\n}\ntry {\n  exhale null ?? s * s\n} ashtray e {\n  exhale e.message\n}\nroll w = 2\ntry {\n  w = w or s - 1\n  w = null ?? [1][4]\n} ashtray e {\n  exhale e.message, e.line, w\n}\nexhale v, w\n"),
        ("as-argument", "pull f(a, b) {\n  snuff [a, b]\n}\nroll n = null\nroll x = 4\nexhale f(n ?? x, x and x + 1), str(x > 3 or n), f(f(n?.k, x or 0), n ?? (x ?? 2))\n"),
        ("callees", "roll fs = [pack(a) => a + 1, pack(a) => a * 2]\nroll m = {f: pack(a) => a - 1, g: {h: pack() => \"h\"}}\nroll n = null\nexhale fs[1](5), m.f(3), m.g.h(), [3, 1, 2].len(), {q: 1}.keys(), (pack(x) => x * 10)(4), (n ?? fs[0])(1), \"abc\".len(), len(\"ab\")\n"),
        ("callee-fails", "roll fs = [pack(a) => a]\nroll m = {}\ntry {\n  exhale fs[3](1)\n} ashtray e {\n  exhale e.message, e.line\n}\ntry {\n  exhale m.nope(1)\n} ashtray e {\n  exhale e.message, e.line\n}\ntry {\n  exhale (null ?? 5)(1)\n} ashtray e {\n  exhale e.message\n}\nexhale fs[0](fs[0](2))\n"),
        ("recursion", "pull fib(n) {\n  snuff (n < 2 and n) or fib(n - 1) + fib(n - 2)\n}\npull walk(t) {\n  snuff t?.l and (walk(t.l) + walk(t.r)) or 1\n}\nexhale fib(10), walk({l: {l: null, r: null}, r: {l: {l: null, r: null}, r: null}})\n"),
        ("receiver-in-loop", "roll out = []\nfor i in 0..4 {\n  out.push([i, i + 1].map(pack(x) => x * i).len() + {a: i}.keys().len())\n  roll t = (i > 1 and [i]) or []\n  out.push(t.len())\n}\nexhale out\n"),
    ]
}

/// Every value-block and callee program at -O0 and -O1 runs as the
/// tree-walker does, with no budget and every step budget from 1 to
/// one past its total.
#[test]
fn values_made_where_their_block_or_call_reads_them_run_like_the_interpreter() {
    big_stack(|| {
        let mut runs = 0;
        for (name, src) in short_corpus() {
            let (_, total) = tree_walker(src, 0);
            for level in [0, 1] {
                let m = compile(src, level);
                for max in std::iter::once(0).chain(1..=total + 1) {
                    let (want, want_steps) = tree_walker(src, max);
                    let (got, got_steps) = vm(&m, max);
                    assert_eq!(got, want, "{name} -O{level} --max-steps {max}:\n{src}");
                    assert_eq!(got_steps, want_steps, "{name} -O{level} --max-steps {max}");
                    runs += 1;
                }
            }
        }
        println!("{runs} runs agree");
    });
}

/// `k < 50 and not done` as a loop's condition makes both sides in the
/// block's register: no `mov`. A callee made by an index is made in its
/// window, with no `mov`.
#[test]
fn a_value_block_makes_its_sides_in_its_register() {
    for level in [0, 1] {
        let t = bc::disassemble(&compile(
            "roll k = 0\nroll done = false\nwhile k < 50 and not done {\n  k += 1\n}\nexhale k\n",
            level,
        ));
        assert!(!loop_text(&t).contains("mov "), "-O{level}:\n{t}");
        let t = bc::disassemble(&compile(
            "roll fs = [pack(a) => a + 1]\nexhale fs[0](2)\n",
            level,
        ));
        let call = t
            .lines()
            .position(|l| l.contains(" call "))
            .expect("a call");
        let before: Vec<&str> = t.lines().take(call).collect();
        assert!(
            before.iter().rev().take(3).all(|l| !l.contains("mov ")),
            "-O{level}:\n{t}"
        );
    }
}

// ----- a condition's `and`, `or` and `not` are jumps --------------------------------

/// A condition over values of either truth and of several kinds,
/// comparisons, one of which raises for a text, and calls that say they
/// were made; `depth` operators deep at the most.
fn condition(rng: &mut u64, depth: u32) -> String {
    let mut below = |n: u64| {
        *rng ^= *rng << 13;
        *rng ^= *rng >> 7;
        *rng ^= *rng << 17;
        *rng % n
    };
    let (what, atom) = (below(9), below(14) as usize);
    if depth == 0 || what == 0 {
        let atoms = [
            "p",
            "q",
            "z",
            "n",
            "n < 2",
            "n > 1",
            "n >= 2",
            "n <= 1",
            "n != 1",
            "s == \"b\"",
            "say(p)",
            "say(n > 1)",
            "say(q)",
            "n < q",
        ];
        return atoms[atom].to_string();
    }
    let left = condition(rng, depth - 1);
    match what {
        1 => format!("not {left}"),
        2 => format!("not ({left})"),
        3..=5 => format!("({left} and {})", condition(rng, depth - 1)),
        6 | 7 => format!("({left} or {})", condition(rng, depth - 1)),
        _ => format!("(({left}) ?? ({}))", condition(rng, depth - 1)),
    }
}

/// Conditions of every form, in an `if`, in a loop and as values, run as the
/// tree-walker runs them: which side is evaluated, in what order, what each
/// call prints, and where a comparison raises. Every fifth is the condition of
/// a body too long for a short jump, and every fifth reads registers past 255.
#[test]
fn a_condition_runs_like_the_interpreter() {
    big_stack(|| {
        let mut rng = 0x9E37_79B9_7F4A_7C15;
        for n in 0..300 {
            let depth = 1 + n % 4;
            let [a, b, c] = [(); 3].map(|()| condition(&mut rng, depth));
            let long = if n % 5 == 1 {
                "k += 0\n".repeat(140)
            } else {
                String::new()
            };
            let first = match n % 5 {
                2 => (0..270).map(|i| format!("roll r{i} = {i}\n")).collect(),
                _ => String::new(),
            };
            let src = format!(
                "roll said = 0\npull say(v) {{\n  said += 1\n  exhale \"say\", v\n  snuff v\n}}\n\
                 pull f(x, y) {{\n{first}roll p = x\nroll q = y\nroll z = null\nroll n = 0\n\
                 for t in [\"a\", \"b\"] {{\nroll s = t\nn += 1\nroll k = 0\ntry {{\n\
                 if {a} {{\n{long}exhale \"yes\"\n}} else {{\n{long}exhale \"no\"\n}}\n\
                 while k < 2 and {b} {{\n{long}k += 1\n}}\n\
                 roll v = {c}\nexhale k, v\n\
                 }} ashtray e {{\nexhale e.message, e.line\n}}\n}}\n}}\n\
                 for x in [true, false] {{\nfor y in [0, \"t\"] {{\nf(x, y)\n}}\n}}\nexhale said\n"
            );
            let (want, want_steps) = tree_walker(&src, 0);
            assert!(want.end.is_none(), "{want:?}:\n{src}");
            for level in [0, 1] {
                let m = compile(&src, level);
                if !first.is_empty() {
                    let f = functions(&m).into_iter().map(|f| f.reg_count).max();
                    assert!(f > Some(256), "{f:?}");
                }
                // Held to the steps it should take: a loop that does not end
                // is stopped.
                let (got, got_steps) = vm(&m, want_steps + 1);
                assert_eq!(got, want, "-O{level}:\n{src}");
                assert_eq!(got_steps, want_steps, "-O{level}:\n{src}");
            }
        }
    });
}

/// A condition holds no register past the test that reads it: it needs no
/// larger frame than one value tested, and ten need the frame of one.
#[test]
fn a_condition_holds_no_register() {
    let frame = |cond: &str, times: usize, level: u8| {
        let body = format!("  if {cond} {{\n    exhale 1\n  }}\n").repeat(times);
        let src = format!("pull f(xs, r) {{\n{body}}}\nf([1, 2], {{k: 1}})\n");
        let m = compile(&src, level);
        let f = functions(&m).into_iter().find(|f| f.name == "f");
        f.expect("f").reg_count
    };
    for level in [0, 1] {
        let value = frame("xs[0]", 1, level);
        for cond in [
            "xs[0] and xs[1]",
            "r.k or xs[1] - 2",
            "not (xs[1] and r.k) or xs[0]",
            "(xs[0] or r.k) and (r.k and xs[1])",
        ] {
            let one = frame(cond, 1, level);
            assert!(one <= value, "-O{level} {cond}: {one} over {value}");
            assert_eq!(frame(cond, 10, level), one, "-O{level} {cond}, ten times");
        }
    }
}

/// A condition something else reads as well keeps its value. (No pass of ours
/// leaves one read twice next to its branch: the CIR here is the lowered
/// source with the `exhale` pointed at the condition by hand.)
#[test]
fn a_condition_read_again_keeps_its_value() {
    for (cond, want) in [
        ("a and b", "1\n2\n"),
        ("a < b", "1\ntrue\n"),
        ("not a", "false\n"),
    ] {
        let src = format!("roll a = 1\nroll b = 2\nif {cond} {{\n  exhale 1\n}}\nexhale a\n");
        let mut m = cigscript::lower::cir::lower_source(&src, "t.cig").expect("lowers");
        let instrs = &mut m.funcs[0].body.instrs;
        let read = instrs.iter().find_map(|i| match &i.kind {
            Kind::If { cond, .. } => Some(*cond),
            _ => None,
        });
        for i in instrs {
            if let Kind::Exhale(vs) = &mut i.kind {
                vs[0] = read.expect("the `if`");
            }
        }
        let module = bc::lower(&m).expect("lowers to bytecode");
        assert_eq!(
            vm(&module, 0).0.printed,
            want,
            "{cond}\n{}",
            bc::disassemble(&module)
        );
    }
}

/// What `if` and `while` read of an `and`, an `or` or a `not` is where to go:
/// no value is made of it, and none is tested twice.
#[test]
fn a_condition_makes_no_value_of_its_parts() {
    let words = |t: &str| {
        let ops = t.lines().filter_map(|l| l.split_whitespace().nth(1));
        ops.map(str::to_string).collect::<Vec<_>>()
    };
    // The instructions of `if COND { .. }`, up to the mark of what is in it.
    let condition = |cond: &str, level: u8| {
        let src = format!(
            "pull f(a, b, c) {{\n  if {cond} {{\n    snuff 1\n  }}\n  snuff 2\n}}\nexhale f(1, 2, 3)\n"
        );
        let listing = bc::disassemble(&compile(&src, level));
        let at = listing.find(" f (").expect("f");
        let ops = words(&listing[at..]);
        let marks: Vec<usize> = (0..ops.len()).filter(|i| ops[*i] == "steps").collect();
        ops[marks[0] + 1..marks[1]].join(" ")
    };
    for level in [0, 1] {
        for (cond, want) in [
            ("a and b", "testn testn"),
            ("a or b", "test testn"),
            ("not (a or b)", "test test"),
            ("not (a and b)", "testn test"),
            ("not not a", "testn"),
            ("(a and b) or c", "testn test testn"),
            ("(a or b) and not c", "test testn test"),
            ("a > b and b >= c", "lej ltj"),
            ("a == b or b != c", "eqj eqj"),
            ("not (a < b) and c", "ltj testn"),
            // Only a branch takes it as jumps.
            ("(a and b) == c", "mov testn mov nej"),
        ] {
            assert_eq!(condition(cond, level), want, "-O{level} {cond}");
        }
        let src =
            "roll k = 0\nroll done = false\nwhile k < 50 and not done {\n  k += 1\n}\nexhale k\n";
        let turn = words(&loop_text(&bc::disassemble(&compile(src, level))));
        assert_eq!(
            turn.join(" "),
            "steps ltj jmp test steps steps addk loop",
            "-O{level}"
        );
    }
}

// ----- a call's window sits above every live register (cig-script#230 step 3) ------

/// A value made after a call's window was taken (its first argument is
/// made in it) and read after the call: the window moves to the top, so
/// the callee's frame lies over no live register, and the module keeps
/// `read-before-write`.
#[test]
fn a_value_made_above_a_taken_window_moves_the_call_to_the_top() {
    let src = "pull f(a, b) {\n  snuff len(a) + b\n}\nroll x = 1\nexhale f([x], x * 2)\nexhale 0\n";
    let mut m = cigscript::lower::cir::lower_source(src, "t.cig").expect("lowers");
    let main = &mut m.funcs[0];
    let twice = main
        .body
        .instrs
        .iter()
        .find_map(|i| match i.kind {
            Kind::Binary(BinOp::Mul, ..) => i.result,
            _ => None,
        })
        .expect("x * 2");
    // The second `exhale` reads `x * 2` too: it lives past the call.
    let mut seen = 0;
    for i in &mut main.body.instrs {
        if let Kind::Exhale(vs) = &mut i.kind {
            if seen == 1 {
                vs[0] = twice;
            }
            seen += 1;
        }
    }
    let module = bc::lower(&m).expect("lowers to bytecode");
    verify_module(&module).expect("verifies");
    let dis = bc::disassemble(&module);
    let (got, _) = vm(&module, 0);
    assert_eq!(got.printed, "3\n2\n", "{dis}");
    // The call's window is above the register `x * 2` is in.
    let reg = |op: &str| -> u32 {
        dis.lines()
            .map(|l| l.split_whitespace().collect::<Vec<_>>())
            .find(|t| t.get(1) == Some(&op))
            .and_then(|t| {
                t.get(2)?
                    .trim_start_matches('R')
                    .trim_end_matches(',')
                    .parse()
                    .ok()
            })
            .unwrap_or_else(|| panic!("no {op}: {dis}"))
    };
    assert!(reg("callf") > reg("mulk"), "{dis}");
}

// ----- calls by index: the free set ---------------------------------------------

/// A module's functions in its own numbering (pre-order).
fn functions(m: &Module) -> Vec<&cigscript::cig_bytecode::Function> {
    let mut out = Vec::new();
    let mut stack = vec![&m.main];
    while let Some(f) = stack.pop() {
        out.push(f);
        stack.extend(f.children.iter().rev());
    }
    out
}

/// What each function of a module calls, as the lowering wrote it: by
/// function (`main`, a pull's name, `lambda`), its upvalue count and its
/// `call`s and `callf`s in order, a `callf` with the name of the function
/// its table of callees gives. A function that calls nothing is left out.
fn calls_of(m: &Module) -> Vec<(String, usize, Vec<String>)> {
    use cigscript::cig_bytecode::{decode_table, FuncKind, Op};
    let fns = functions(m);
    let name = |f: &cigscript::cig_bytecode::Function| match f.kind {
        FuncKind::Main => "main".to_string(),
        FuncKind::Lambda => "lambda".to_string(),
        FuncKind::Pull => f.name.clone(),
    };
    let mut out = Vec::new();
    for f in &fns {
        let (_, code) = decode_table(&f.instrs).expect("decodes");
        let mut calls = Vec::new();
        for d in code.iter().flatten() {
            match d.op {
                Op::CALL => calls.push("call".to_string()),
                Op::TAILCALL => calls.push("tailcall".to_string()),
                Op::CALLF => {
                    let callee = fns[f.callees[d.c as usize] as usize];
                    assert_eq!(callee.kind, FuncKind::Pull);
                    assert!(callee.upvalues.is_empty(), "{}", callee.name);
                    assert_eq!(u32::from(callee.arity), d.b_u, "{}", callee.name);
                    calls.push(format!("callf {}", callee.name));
                }
                _ => {}
            }
        }
        if !calls.is_empty() {
            out.push((name(f), f.upvalues.len(), calls));
        }
    }
    out
}

/// The scripts the free set is read off, each with what every function
/// that calls is to hold: its upvalue count, and its calls in order.
#[allow(clippy::type_complexity)]
fn free_set_corpus() -> Vec<(
    &'static str,
    &'static str,
    Vec<(&'static str, usize, Vec<&'static str>)>,
)> {
    vec![
        (
            "a pull that names itself has no upvalue for it",
            "pull fib(n) {\n  if n < 2 {\n    snuff n\n  }\n  snuff fib(n - 1) + fib(n - 2)\n}\nexhale fib(12)\n",
            vec![
                ("main", 0, vec!["callf fib"]),
                ("fib", 0, vec!["callf fib", "callf fib"]),
            ],
        ),
        (
            "two pulls that name each other are both in",
            "pull even(n) {\n  if n == 0 {\n    snuff true\n  }\n  snuff odd(n - 1)\n}\npull odd(n) {\n  if n == 0 {\n    snuff false\n  }\n  snuff even(n - 1)\n}\nexhale even(10), odd(7)\n",
            // `odd` is made first: `even`, met first, names it.
            vec![
                ("main", 0, vec!["callf even", "callf odd"]),
                ("odd", 0, vec!["callf even"]),
                ("even", 0, vec!["callf odd"]),
            ],
        ),
        (
            "a pull that captures data is out, and so is the pull that calls it",
            "stick k = len([1, 2, 3])\npull data(a) {\n  snuff a + k\n}\npull via(a) {\n  snuff data(a) * 2\n}\npull far(a) {\n  snuff via(a) + 1\n}\npull plain(a) {\n  snuff a - 1\n}\nexhale via(1), data(2), far(3), plain(3)\n",
            vec![
                ("main", 0, vec!["call", "call", "call", "callf plain"]),
                ("via", 1, vec!["call"]),
                ("far", 1, vec!["call"]),
            ],
        ),
        (
            "a pull read as a value where it is declared is still called by index",
            "pull f(a) {\n  snuff a + 1\n}\nstick g = f\nexhale f(1), g(2), [f][0](3)\n",
            vec![("main", 0, vec!["callf f", "call", "call"])],
        ),
        (
            "a pull that reads itself as a value captures its slot: every call of it reads the closure",
            "pull f(n) {\n  if n == 0 {\n    snuff f\n  }\n  snuff f(n - 1)\n}\npull g(n) {\n  snuff f(n)\n}\nexhale type_of(f(2)), type_of(g(1))\n",
            vec![
                ("main", 0, vec!["call", "call"]),
                ("f", 1, vec!["call"]),
                ("g", 1, vec!["call"]),
            ],
        ),
        (
            "a wrong count stays a call and raises when it is reached; the right count beside it is by index",
            "pull f(a) {\n  snuff a * 3\n}\npull wrong() {\n  snuff f(1, 2)\n}\nexhale f(1)\ntry {\n  exhale f(1, 2)\n} ashtray e {\n  exhale e.message, e.line\n}\ntry {\n  exhale wrong()\n} ashtray e {\n  exhale e.message, e.line\n}\nexhale f()\n",
            vec![
                ("main", 0, vec!["callf f", "call", "call", "call"]),
                ("wrong", 1, vec!["call"]),
            ],
        ),
        (
            "a pull called from inside a lambda: the lambda captures nothing for it",
            "pull f(a) {\n  snuff a * 2\n}\nstick l = pack(x) => f(x) + 1\nexhale l(3), [1, 2].map(pack(x) => f(x))\n",
            vec![
                ("main", 0, vec!["call"]),
                ("lambda", 0, vec!["callf f"]),
                ("lambda", 0, vec!["callf f"]),
            ],
        ),
        (
            "a loop's closure keeps its item and nothing for the pull",
            "pull f(a) {\n  snuff a * 2\n}\nroll fs = []\nfor i in 0..3 {\n  fs.push(pack() => f(i) + i)\n}\nroll out = []\nfor g in fs {\n  out.push(g())\n}\nexhale out\n",
            vec![("main", 0, vec!["call"]), ("lambda", 1, vec!["callf f"])],
        ),
        (
            "a pull called from another three levels down: nothing between hands its slot on",
            "pull f(n) {\n  snuff n * 2\n}\npull a(x) {\n  pull b(y) {\n    pull c(z) {\n      snuff f(z) + 1\n    }\n    snuff c(y) + 10\n  }\n  snuff b(x) + 100\n}\nexhale a(1)\n",
            vec![
                ("main", 0, vec!["callf a"]),
                ("a", 0, vec!["callf b"]),
                ("b", 0, vec!["callf c"]),
                ("c", 0, vec!["callf f"]),
            ],
        ),
        (
            "a pull under a lambda that captures data: the pull is in, the lambda keeps its data",
            "roll total = 0\npull f(n) {\n  snuff n + 1\n}\nstick add = pack(x) {\n  pull twice(y) {\n    snuff f(f(y))\n  }\n  total += twice(x)\n  snuff total\n}\nexhale add(1), add(2)\n",
            vec![
                ("main", 0, vec!["call", "call"]),
                ("lambda", 1, vec!["callf twice"]),
                ("twice", 0, vec!["callf f", "callf f"]),
            ],
        ),
        (
            "what stands between a pull and the data it reads hands the data down, and nothing for the pull it calls",
            "pull f(n) {\n  snuff n * 2\n}\npull a(x) {\n  stick l = pack(y) {\n    pull c(z) {\n      snuff f(z) + x\n    }\n    snuff c(y)\n  }\n  snuff l(x)\n}\nexhale a(1), a(5)\n",
            vec![
                ("main", 0, vec!["callf a", "callf a"]),
                ("a", 0, vec!["call"]),
                ("lambda", 1, vec!["call"]),
                ("c", 1, vec!["callf f"]),
            ],
        ),
        (
            "a pull that makes its own cell is in: only what it reads of others counts",
            "pull counter(n) {\n  roll c = n\n  stick inc = pack() {\n    c += 1\n    snuff c\n  }\n  snuff inc() + inc()\n}\nroll held = 5\nstick bump = pack() {\n  held += 1\n  snuff held\n}\nexhale counter(held), bump(), counter(bump())\n",
            vec![
                ("main", 0, vec!["callf counter", "call", "call", "callf counter"]),
                ("counter", 0, vec!["call", "call"]),
            ],
        ),
    ]
}

/// The free set, script by script: which calls name their callee, which
/// read a closure, and what each function still captures.
#[test]
fn a_pull_that_needs_no_closure_is_called_by_its_index() {
    for (why, src, want) in free_set_corpus() {
        for level in [0, 1] {
            let m = compile(src, level);
            let got = calls_of(&m);
            let want: Vec<(String, usize, Vec<String>)> = want
                .iter()
                .map(|(f, ups, calls)| {
                    let calls = calls.iter().map(|c| c.to_string()).collect();
                    (f.to_string(), *ups, calls)
                })
                .collect();
            assert_eq!(
                got,
                want,
                "{why}, -O{level}:\n{src}\n{}",
                bc::disassemble(&m)
            );
        }
    }
}

/// Every one of those scripts runs as the tree-walker runs it, at -O0 and
/// -O1, with no budget and with every step budget from 1 to one past its
/// total: so out of steps inside a callee (`E515`) too, at its line.
#[test]
fn calls_by_index_run_like_the_interpreter_at_every_step_budget() {
    big_stack(|| {
        let mut runs = 0;
        for (why, src, _) in free_set_corpus() {
            let (_, total) = tree_walker(src, 0);
            for level in [0, 1] {
                let m = compile(src, level);
                for max in std::iter::once(0).chain(1..=total + 1) {
                    let (want, want_steps) = tree_walker(src, max);
                    let (got, got_steps) = vm(&m, max);
                    assert_eq!(got, want, "{why} -O{level} --max-steps {max}:\n{src}");
                    assert_eq!(got_steps, want_steps, "{why} -O{level} --max-steps {max}");
                    runs += 1;
                }
            }
        }
        println!("{runs} runs agree");
    });
}

/// Errors across a call by index are the tree-walker's, with their code,
/// message, hint, line and column: one raised in the callee, one caught
/// by a `try` in the caller (with a `finally`, and a value that lived
/// across the call), the depth's limit (`E506`) in a pull that calls
/// itself and in two that call each other, and a `cough` through three
/// frames.
#[test]
fn errors_across_a_call_by_index_are_the_interpreters() {
    let cases = [
        (
            "raised in the callee",
            "pull half(a, b) {\n  snuff a / b\n}\nexhale half(4, 2)\nexhale half(1, 0)\n",
            "E502",
        ),
        (
            "caught in the caller",
            "pull half(a, b) {\n  snuff a / b\n}\nroll kept = 7\ntry {\n  exhale half(kept, 0)\n} ashtray e {\n  exhale e.message, e.line, kept\n} finally {\n  exhale \"after\", kept\n}\nexhale half(kept, 7)\n",
            "",
        ),
        (
            "caught two frames up, a finally between",
            "pull bad(n) {\n  cough {message: \"no ${n}\", n: n}\n}\npull mid(n) {\n  try {\n    snuff bad(n)\n  } finally {\n    exhale \"mid\", n\n  }\n}\npull top(n) {\n  try {\n    snuff mid(n) + 1\n  } ashtray e {\n    snuff [e.message, e.n, e.line]\n  }\n}\nexhale top(3)\n",
            "",
        ),
        (
            "the depth's limit, a pull that calls itself",
            "pull down(n) {\n  snuff down(n + 1)\n}\nexhale down(0)\n",
            "E506",
        ),
        (
            "the depth's limit, caught and gone on from",
            "pull ping(n) {\n  snuff pong(n + 1)\n}\npull pong(n) {\n  snuff ping(n + 1)\n}\ntry {\n  exhale ping(0)\n} ashtray e {\n  exhale e.message, e.line\n}\nexhale \"on\"\n",
            "",
        ),
        (
            "the depth's limit reached exactly",
            "pull down(n) {\n  if n == 0 {\n    snuff 0\n  }\n  snuff down(n - 1) + 1\n}\nexhale down(3999)\nexhale down(4000)\n",
            "E506",
        ),
    ];
    big_stack(move || {
        for (why, src, code) in cases {
            let (want, want_steps) = tree_walker(src, 0);
            let ended = want.end.as_ref().map_or("", |e| e.0.as_str());
            assert_eq!(ended, code, "{why}: the tree-walker's end: {want:?}");
            for level in [0, 1] {
                let m = compile(src, level);
                let calls = calls_of(&m);
                assert!(
                    calls
                        .iter()
                        .flat_map(|c| &c.2)
                        .all(|c| c.starts_with("callf ")),
                    "{why}: every call is by index: {calls:?}"
                );
                let (got, got_steps) = vm(&m, 0);
                assert_eq!(got, want, "{why} -O{level}:\n{src}");
                assert_eq!(got_steps, want_steps, "{why} -O{level}");
            }
        }
    });
}

/// Scripts whose builtins call back for one element after another, which
/// the VM does on one machine for them all: what the one call leaves behind
/// must not be there for the next.
fn callback_corpus() -> Vec<(&'static str, String)> {
    let long = |n: usize| {
        let items: Vec<String> = (0..n).map(|i| (i * 7 % 11).to_string()).collect();
        format!("[{}]", items.join(", "))
    };
    let mut c: Vec<(&'static str, String)> = Vec::new();
    for n in [0, 1, 3, 20] {
        let xs = long(n);
        c.push((
            "every builtin that calls back",
            format!(
                "pull odd(x) {{\n  snuff x % 2 == 1\n}}\npull say(x) {{\n  exhale x\n}}\nroll xs = {xs}\nexhale xs.map(pack(x) => x + 1), xs.filter(odd)\nexhale xs.reduce(pack(a, x) => a + x, 100), xs.any(odd), xs.all(odd), xs.find(odd)\nexhale xs.sort_by(pack(x) => 0 - x)\nxs.each(say)\n"
            ),
        ));
        c.push((
            "a builtin called back",
            format!("roll xs = {xs}\nexhale xs.map(str), xs.map(float)\n"),
        ));
        c.push((
            "a wrong count is an error at the first element and none of an empty list",
            format!("pull two(a, b) {{\n  snuff a\n}}\nroll xs = {xs}\nexhale xs.map(two)\n"),
        ));
    }
    let mut add = |why: &'static str, src: &str| c.push((why, src.to_string()));
    add(
        "a register the last call wrote is null in the next",
        "pull f(x) {\n  if x > 1 {\n    roll seen = x\n    exhale seen\n  }\n  roll fresh = null\n  if fresh == null {\n    fresh = x\n  }\n  snuff fresh\n}\nexhale [2, 1, 3].map(f)\n",
    );
    add(
        "a variable each call's closure keeps is that call's own",
        "pull keep(x) {\n  roll y = x * 10\n  roll f = pack() => y\n  y = y + 1\n  snuff f\n}\nroll fs = [1, 2, 3].map(keep)\nfor f in fs {\n  exhale f()\n}\n",
    );
    add(
        "a callback that writes what it captured",
        "roll n = 0\nroll seen = []\npull take(x) {\n  n = n + x\n  seen.push(n)\n}\n[1, 2, 3].each(take)\nexhale n, seen\n",
    );
    add(
        "a callback that calls back, and one that calls a pull that does",
        "pull inner(xs) {\n  snuff xs.map(pack(x) => x * 2)\n}\nroll xs = [[1, 2], [], [3]]\nexhale xs.map(pack(ys) => ys.map(pack(y) => y + 1))\nexhale xs.map(inner).map(inner)\n",
    );
    add(
        "a callback whose last call is of a function with a cell, and an error out of one",
        "pull g(x) {\n  roll n = 6 / x\n  roll h = pack() => n\n  n = n + 1\n  snuff h()\n}\npull f(x) {\n  snuff g(x)\n}\npull plain(x) {\n  roll a = x + 1\n  snuff a\n}\nexhale [1, 2, 3].map(f)\ntry {\n  exhale [1, 0, 3].map(f)\n} ashtray e {\n  exhale e.message\n}\nexhale [1, 2].map(plain), [2, 1].map(f)\n",
    );
    add(
        "what a deep callback made, and shallow ones after it",
        "pull deep(n) {\n  roll xs = [n, n]\n  if n == 0 {\n    snuff xs\n  }\n  snuff deep(n - 1)\n}\nexhale [3, 0, 2].map(deep)\n",
    );
    add(
        "the list changes while it is walked",
        "roll xs = [1, 2, 3]\npull grow(x) {\n  xs.push(x + 10)\n  snuff x\n}\nexhale xs.map(grow), xs\n",
    );
    add(
        "an error at the second element, caught, and the same calls again",
        "pull ten(x) {\n  snuff 10 / x\n}\nfor k in 0..2 {\n  try {\n    exhale [1, 0, 2].map(ten)\n  } ashtray e {\n    exhale e.message, e.line, k\n  }\n}\nexhale [1, 2].map(ten)\n",
    );
    add(
        "an error out of a loop in a callback, and a loop after it",
        "pull deep(x) {\n  for i in 0..3 {\n    while true {\n      if i == x {\n        cough \"at ${i}\"\n      }\n      break\n    }\n  }\n  snuff x\n}\ntry {\n  exhale [5, 1].map(deep)\n} ashtray e {\n  exhale e.message\n}\nroll t = 0\nfor i in 0..3 {\n  t = t + i\n}\nexhale t\n",
    );
    add(
        "a try in the callback that catches in one element and not in the next",
        "pull safe(x) {\n  try {\n    snuff 10 / x\n  } ashtray e {\n    snuff e.message\n  } finally {\n    exhale \"done\", x\n  }\n}\nexhale [0, 5, 0].map(safe)\n",
    );
    add(
        "the depth's limit from inside a callback, caught, and calls after it",
        "pull down(n) {\n  snuff down(n + 1)\n}\ntry {\n  exhale [1].map(down)\n} ashtray e {\n  exhale e.message, e.line\n}\nexhale [1, 2].map(pack(x) => x)\n",
    );
    c
}

/// Each of them is the tree-walker's at -O0 and -O1: with no budget, and,
/// where the script takes few steps, with every budget from 1 to one past
/// its total.
#[test]
fn a_builtins_callbacks_run_like_the_interpreter_at_every_step_budget() {
    big_stack(|| {
        let mut runs = 0;
        for (why, src) in callback_corpus() {
            let (_, total) = tree_walker(&src, 0);
            let budgets = if total <= 400 { total + 1 } else { 0 };
            for level in [0, 1] {
                let m = compile(&src, level);
                for max in std::iter::once(0).chain(1..=budgets) {
                    let (want, want_steps) = tree_walker(&src, max);
                    let (got, got_steps) = vm(&m, max);
                    assert_eq!(got, want, "{why} -O{level} --max-steps {max}:\n{src}");
                    assert_eq!(got_steps, want_steps, "{why} -O{level} --max-steps {max}");
                    runs += 1;
                }
            }
        }
        assert!(runs > 500, "only {runs} runs");
    });
}

/// The forms the fast path's second tier runs and the literals the
/// lowering folds, as scripts write them: each is the tree-walker's, its
/// errors' messages and columns too, at -O0 and -O1 and at every budget.
#[test]
fn everyday_forms_run_like_the_interpreter_at_every_step_budget() {
    let cases = [
        "exhale -0.0, 1.0 / -0.0, -2.5, - -3, -(-4), 7 % -1, 3 - -4\n",
        "roll xs = [1, 2, 3]\nxs[-1] = 9\nexhale xs[-1], xs[-3], xs\n",
        "roll xs = [1, 2, 3]\nexhale xs[-4]\n",
        "roll xs = []\nxs[-1] = 1\n",
        "roll s = \"h\u{e9}llo\"\nfor i in -5..5 {\n  exhale s[i]\n}\nexhale s[5]\n",
        "roll s = \"\"\nexhale s[-1]\n",
        "roll s = \"\"\nfor i in 0..3 {\n  s = s + \"ab\"\n  s += \"\u{e9}\"\n}\nexhale s, s.len()\nexhale s + 1\n",
        "roll n = 9223372036854775807\nn = -n - 1\nexhale n\nexhale -n\n",
        "roll t = \"a\"\nexhale -t\n",
        "roll m = {a: 1, b: null}\nexhale m[\"a\"], m[\"b\"], m.has(\"b\"), m.has(\"c\"), m.get(\"c\", -1)\nm[\"c\"] = -1\nexhale m, m.len()\nexhale m[\"zz\"]\n",
        "roll m = {a: 1}\nexhale m[-1]\n",
        "roll m = {}\nfor i in 0..12 {\n  m[\"k${i}\"] = i\n  exhale m.has(\"k${i}\"), m.has(\"k${i + 1}\"), m[\"k0\"]\n}\nm.remove(\"k3\")\nexhale m.get(\"k3\", \"gone\"), m[\"k11\"], m.len()\n",
        "roll m = {get: pack(k) => \"mine ${k}\", len: 3}\nexhale m.get(\"x\"), m.len\n",
        "try {\n  exhale [1][-2]\n} ashtray e {\n  exhale e.message, e.line\n}\nfor i in -2..-1 {\n  exhale i\n}\n",
    ];
    for src in cases {
        let (_, total) = tree_walker(src, 0);
        for level in [0, 1] {
            let m = compile(src, level);
            for max in 0..=total + 1 {
                let (want, want_steps) = tree_walker(src, max);
                let (got, got_steps) = vm(&m, max);
                assert_eq!(got, want, "-O{level} --max-steps {max}:\n{src}");
                assert_eq!(got_steps, want_steps, "-O{level} --max-steps {max}:\n{src}");
            }
        }
    }
}

// ----- operands where they lie: the list forms --------------------------------------

/// How many instructions of each mnemonic a module's functions hold.
fn op_counts(m: &Module) -> std::collections::HashMap<String, usize> {
    use cigscript::cig_bytecode::decode_table;
    let mut out = std::collections::HashMap::new();
    for f in functions(m) {
        let (_, code) = decode_table(&f.instrs).expect("decodes");
        for d in code.iter().flatten() {
            *out.entry(d.op.mnemonic().to_string()).or_insert(0) += 1;
        }
    }
    out
}

/// `n` names, `v0` on, each declared with its number.
fn declared(n: usize) -> String {
    (0..n).map(|k| format!("roll v{k} = {k}\n")).collect()
}

/// `v0, v1, ..`, `n` of them.
fn named(n: usize) -> String {
    (0..n)
        .map(|k| format!("v{k}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Scripts that hold each list form: a register and a constant in each
/// place; the answer into an operand's own slot; a method that raises, a
/// builtin that raises, a wrong count of arguments, a method a map holds
/// as a value; a builtin that calls back; registers with a cell in a
/// list; an argument that writes what an earlier one read; 64 and 65
/// operands; a map literal of one key, sixteen, seventeen, thirty-two and
/// thirty-three, the same literal in two places, a key twice and a
/// computed key; and each form inside a `try`, a loop and a callback.
fn operand_corpus() -> Vec<(&'static str, String)> {
    let mut c: Vec<(&'static str, String)> = [
        (
            "each-place",
            "roll a = \"ab\"\nroll n = 7\nroll xs = [1, 2, 3]\nroll m = {k: 1, w: 2}\nroll key = \"w\"\nexhale xs.len(), \"abc\".len(), a.len(), m.len()\nexhale a.starts_with(\"a\"), \"abc\".starts_with(a), a.starts_with(a)\nexhale m.has(\"k\"), m.has(key), m.get(\"k\", 0), m.get(key, n), m.get(\"zz\", n), m.get(\"zz\", 2.5)\nexhale len(xs), len(\"abc\"), str(n), str(7), str(2.5), str(true), math.max(n, 2.5), math.max(2.5, n), math.min(n, 3, key.len())\nexhale \"${n} x\", \"x ${n}\", \"${a}${n}${a}\", \"${n}\", \"plain\", \"\"\nexhale [1, n], [n, 1], [a], [\"lit\"], [n, 2.5, true, null, a]\nexhale {k: 1, w: n}, {k: n}, {k: \"lit\"}, {a: a, b: null, c: 2.5}\nexhale xs.contains(3), xs.contains(n), xs.index_of(2), a.slice(0, 1), a.replace(\"a\", key)\n",
        ),
        (
            "own-register",
            "roll s = \"  ab  \"\nroll xs = [0]\nroll t = 1\nroll n = 7\nroll u = \"u\"\nfor i in 0..3 {\n  s = s.trim()\n  s = s.repeat(2)\n  xs = [xs, 1]\n  t = {a: t}\n  n = str(n)\n  u = \"${u}!${u}\"\n  n = len(n)\n}\nexhale s, xs, t, n, u\n",
        ),
        (
            "own-register-raises",
            "roll s = \"ab\"\nroll xs = [1]\ntry {\n  s = s.repeat(\"x\")\n} ashtray e {\n  exhale e.message, e.line, s\n}\ntry {\n  xs = len(xs, xs)\n} ashtray e {\n  exhale e.message, e.line, xs\n}\ntry {\n  s = len(7)\n} ashtray e {\n  exhale e.message, e.line, s\n}\ns = s.nope()\nexhale \"not here\"\n",
        ),
        (
            "raises-method",
            "roll a = \"ab\"\nexhale a.repeat(\"x\")\n",
        ),
        (
            "raises-builtin",
            "roll n = 7\nexhale 1\nexhale len(n)\n",
        ),
        (
            "raises-count",
            "roll xs = [1]\nexhale len(xs, xs)\n",
        ),
        (
            "raises-count-method",
            "roll a = \"ab\"\nexhale a.len(1)\n",
        ),
        (
            "raises-no-method",
            "roll n = 7\nroll t = n.len()\n",
        ),
        (
            "raises-in-a-loop",
            "roll vs = [\"ab\", [1, 2], {k: 1}, 7, \"cd\"]\nroll out = []\nfor v in vs {\n  try {\n    out.push(v.len())\n    out.push(len(v))\n    out.push(v.upper())\n  } ashtray e {\n    out.push(e.message)\n    out.push(e.line)\n  } finally {\n    out.push(\"${v}\")\n  }\n}\nexhale out\n",
        ),
        (
            "map-holds-a-function",
            "roll m = {len: pack() => 42, get: pack(k) => \"mine ${k}\", has: 3}\nroll plain = {a: 1}\nfor i in 0..3 {\n  exhale m.len(), m.get(\"x\"), plain.len(), plain.get(\"a\", 0)\n}\nroll both = [plain, plain, m, plain]\nfor x in both {\n  exhale x.len()\n}\nexhale m.has(\"k\")\n",
        ),
        (
            "calls-back",
            "roll xs = [3, 1, 2]\nroll k = 10\nexhale xs.map(pack(x) => x + k), xs.filter(pack(x) => x > 1), xs.reduce(pack(a, x) => a + x, 0)\nexhale xs.sort_by(pack(x) => -x), xs.any(pack(x) => x == 2), xs.find(pack(x) => x > 5)\nexhale xs.map(pack(x) => [x, \"${x}\", str(x), {v: x}, [x].len()])\ntry {\n  exhale xs.map(pack(x) => x.len())\n} ashtray e {\n  exhale e.message, e.line\n}\nexhale xs.map(pack(x) => 10 / (x - 1))\n",
        ),
        (
            "cells",
            "roll c = 1\nstick get = pack() => c\npull bump() {\n  c = c + 1\n  snuff c\n}\nexhale [c, get()], \"${c}\", str(c), {k: c}, math.max(c, 0)\nc = [c, 2]\nexhale get(), c.len(), len(c)\nc = \"${c}!\"\nexhale get()\nc = {a: c}\nexhale get(), c.has(\"a\")\nc = str(7)\nexhale get(), bump(), [c, bump(), c], \"${c}${bump()}${c}\", {a: c, b: bump(), c: c}\n",
        ),
        (
            "an-argument-writes-what-an-earlier-one-read",
            "roll x = 1\npull bump() {\n  x = x + 1\n  snuff x\n}\nexhale [x, bump(), x]\nexhale math.max(x, bump()), math.min(bump(), x)\nexhale \"${x} ${bump()} ${x}\"\nexhale {a: x, b: bump(), c: x}\nroll s = \"a\"\npull grow() {\n  s = s + \"a\"\n  snuff s\n}\nexhale s.replace(s, grow()), s.starts_with(grow()), [s, grow(), s].len()\nroll t = [x, bump()]\nroll u = {a: s, b: grow()}\nexhale t, u, x, s\n",
        ),
        (
            "an-argument-of-a-plain-slot",
            "pull f(n) {\n  roll a = n\n  roll b = [a, a + 1]\n  a = b.len()\n  roll c = [a, b, a]\n  b = [b, a]\n  snuff [a, b, c]\n}\nexhale f(5), f(0)\n",
        ),
    ]
    .into_iter()
    .map(|(name, src): (&'static str, &str)| (name, src.to_string()))
    .collect();
    for n in [64usize, 65] {
        let name: &'static str = if n == 64 { "sixty-four" } else { "sixty-five" };
        let pieces: String = (0..n / 2).map(|k| format!("${{v{k}}}-")).collect();
        let odd = if n % 2 == 1 { "${v0}" } else { "" };
        let src = format!(
            "{}roll xs = [{}]\nexhale xs.len(), xs[{}]\nexhale math.max({})\nexhale \"{pieces}{odd}\"\nroll ys = []\nys.push({})\nexhale ys.len(), ys[{}]\n",
            declared(n),
            named(n),
            n - 1,
            named(n),
            named(n - 1),
            n - 2,
        );
        c.push((name, src));
        // The answer into the slot of one of the operands, a list form
        // (64) and a window (65): the slot is read before it is written.
        let src = format!(
            "{}roll ys = [7]\nfor i in 0..2 {{\n  ys = [ys, {}]\n}}\nexhale ys.len(), ys[0].len(), ys[0][0], ys[{}]\n",
            declared(n),
            named(n - 1),
            n - 1,
        );
        c.push((
            if n == 64 {
                "sixty-four-into-its-own-slot"
            } else {
                "sixty-five-into-its-own-slot"
            },
            src,
        ));
        // One more than a method's list holds: the receiver and `n`.
        let src = format!(
            "{}roll ys = []\nys.push({})\nexhale ys.len()\n",
            declared(n),
            named(n)
        );
        c.push((
            if n == 64 {
                "sixty-four-pushed"
            } else {
                "sixty-five-pushed"
            },
            src,
        ));
    }
    for n in [1usize, 16, 17, 32, 33] {
        let name: &'static str = match n {
            1 => "one-key",
            16 => "sixteen-keys",
            17 => "seventeen-keys",
            32 => "thirty-two-keys",
            _ => "thirty-three-keys",
        };
        let entries: Vec<String> = (0..n).map(|k| format!("k{k}: i + {k}")).collect();
        let src = format!(
            "roll out = []\nfor i in 0..3 {{\n  roll m = {{{}}}\n  out.push(m.k0 + m.k{})\n  out.push(m.len())\n  roll again = {{{}}}\n  out.push(again == m)\n}}\nexhale out\n",
            entries.join(", "),
            n - 1,
            entries.join(", "),
        );
        c.push((name, src));
    }
    c.push((
        "one-literal-in-two-places",
        "pull a(n) {\n  snuff {x: n, y: n + 1}\n}\npull b(n) {\n  snuff {x: n, y: n + 1}\n}\npull c(n) {\n  snuff {y: n, x: n + 1}\n}\nroll out = []\nfor i in 0..4 {\n  roll p = a(i)\n  roll q = b(i)\n  roll r = c(i)\n  out.push(p.x + q.y + r.x + r.y)\n  out.push(p == q)\n  out.push(p == r)\n}\nexhale out\n".to_string(),
    ));
    c.push((
        "a-key-twice-and-a-computed-key",
        "roll k = \"x\"\nroll n = 7\nfor i in 0..2 {\n  exhale {a: i, a: i + 1}, {a: 1, b: 2, a: 3}, {[k]: i, y: n}, {[n]: i}, {x: 1, [k]: 2}\n}\nexhale {[2.5]: 1}\n".to_string(),
    ));
    c.push((
        "in-a-try-and-a-finally",
        "pull f(v) {\n  try {\n    roll m = {k: v, n: v.len()}\n    roll xs = [m, len(v), \"${v}\"]\n    snuff xs\n  } ashtray e {\n    snuff [e.message, e.line, \"${v}\", str(v)]\n  } finally {\n    exhale \"left ${v}\", [v].len()\n  }\n}\nexhale f(\"ab\"), f(7), f([1])\n".to_string(),
    ));
    c.push((
        "nothing-to-read",
        "roll xs = []\nroll m = {}\nfor i in 0..2 {\n  xs = []\n  m = {}\n  xs.push(i)\n  m.set(\"k\", i)\n  roll t = cig.os().len() > 0\n  exhale xs, m, t\n}\n".to_string(),
    ));
    c
}

/// Every script of [`operand_corpus`] prints what the tree-walker prints
/// and stops where it stops: the same output, error, hint, line and
/// column and the same count of steps, at -O0 and -O1, with no budget and
/// with every step budget from 1 to one past the script's total.
#[test]
fn list_forms_run_like_the_interpreter_at_every_step_budget() {
    big_stack(|| {
        let mut runs = 0;
        for (name, src) in operand_corpus() {
            let (_, total) = tree_walker(&src, 0);
            for level in [0, 1] {
                let m = compile(&src, level);
                for max in 0..=total + 1 {
                    let (want, want_steps) = tree_walker(&src, max);
                    let (got, got_steps) = vm(&m, max);
                    assert_eq!(got, want, "{name} -O{level} --max-steps {max}:\n{src}");
                    assert_eq!(got_steps, want_steps, "{name} -O{level} --max-steps {max}");
                    runs += 1;
                }
            }
        }
        println!("{runs} runs agree");
    });
}

/// The list forms inside burns: what the run leaves (files, journal,
/// plan, what a rollback does, the output and the error) is the
/// tree-walker's, for real and as a dry run, at -O0 and -O1 and at every
/// step budget.
#[test]
fn list_forms_in_a_burn_leave_the_journal_the_interpreter_leaves() {
    big_stack(|| {
        let cases = [
            "roll parts = [\"a\", \"b\"]\nburn (s, \"write\") {\n  s.made = [P0, parts.len()]\n  roll text = \"${parts.join(\"-\")}:${len(parts)}\"\n  fs.write_text(P0, text)\n  s.note = {path: P0, n: text.len()}\n  exhale s.note, [text, str(text.len())]\n} unburn {\n  fs.rm(s.made[0])\n}\nexhale fs.read_text(P0).upper()\n",
            "roll n = 0\nfor i in 0..3 {\n  burn (s) {\n    s.at = [i, \"${i}\"]\n    fs.append_text(P0, str(i))\n    n = len(fs.read_text(P0))\n    if {k: n}.k == 2 {\n      roll bad = [n].nope()\n    }\n  } unburn {\n    exhale s.at\n  }\n}\nexhale n\n",
        ];
        let mut budgets = 0;
        for src in cases {
            let total = burns_agree(src, &["a.txt"], 0).0.steps;
            for max in 1..=total + 1 {
                burns_agree(src, &["a.txt"], max);
                budgets += 1;
            }
        }
        println!("{budgets} budgets agree");
    });
}

/// A part of a text, or of an `exhale`, is turned to text where it's evaluated if the code of
/// a later part may change what it shows: a list or a map, by a call. Reading, computing and
/// making something new change nothing, and then the instruction shows it.
#[test]
fn a_part_is_shown_early_only_where_a_later_one_may_change_it() {
    let early = |of: &str, level: u8| {
        let src = format!(
            "pull f(a, b) {{\n  roll m = {{x: 1}}\n  stick s = {of}\n  snuff [s, m]\n}}\nexhale f([1], 2)\n"
        );
        let c = op_counts(&compile(&src, level));
        c.get("interp").copied().unwrap_or(0)
    };
    for level in [0, 1, 2] {
        for (of, want) in [
            ("\"${a}:${b}\"", 0),
            ("\"${a}${m}${b}\"", 0),
            ("\"${a}${m.x + 1}${[b]}${m[\"x\"]}${-b}\"", 0),
            ("\"${a}${len(a)}\"", 1),
            ("\"${a}${a.pop()}${a}\"", 1),
            ("\"${a}${b}${a.push(b)}${a}\"", 2),
            // The call comes first, and nothing behind it.
            ("\"${a.pop()}${a}${b}\"", 0),
            ("\"${a}${b and a.pop()}\"", 1),
        ] {
            assert_eq!(early(of, level), want, "-O{level}: {of}");
        }
    }
}

/// What the lowering writes for each form: a list form where a list holds
/// the operands and the VM runs it for less, each operand where it lies
/// and the answer in the slot it is stored into; the window form for the
/// rest.
#[test]
fn the_lowering_writes_a_list_form_where_a_list_holds_the_operands() {
    for level in [0, 1] {
        let dis = |src: &str| bc::disassemble(&compile(src, level));
        // One instruction a statement, the answer in the slot, a constant
        // in the pool: no move, no load, no window.
        let t = dis("roll a = \"ab\"\nroll n = 7\nroll xs = [1, 2]\nroll m = {k: 1}\nroll t = null\nfor i in 0..2 {\n  t = xs.len()\n  t = len(xs)\n  t = a.upper()\n  t = \"${n} x\"\n  t = [1, n]\n  t = {k: 1, w: n}\n  t = str(n)\n}\nexhale t\n");
        let body = loop_text(&t);
        let line = |op: &str| {
            body.lines()
                .find(|l| l.contains(op))
                .unwrap_or_else(|| panic!("-O{level}: no `{op}`:\n{t}"))
        };
        for (op, list) in [
            ("callm.l   R4, K", "(\"len\"), L"),
            ("callb.l   R4, B0, L", "[R2]"),
            ("(\"upper\"), L", "[R0]"),
            ("interp.l  R4, L", "[R1, K"),
            ("listof    R4, L", "(int 1), R1]"),
            ("mapof     R4, L", "(\"k\"), K"),
        ] {
            assert!(
                line(op).contains(list),
                "-O{level}: `{op}` without `{list}`:\n{t}"
            );
        }
        assert!(line("mapof").ends_with("(\"w\"), R1]"), "-O{level}:\n{t}");
        for never in [
            " mov ",
            " loadk ",
            " loadint ",
            " callm ",
            " callb ",
            " interp ",
            " newlist ",
            " newmap ",
        ] {
            assert!(
                !body.contains(never),
                "-O{level}: a `{}` in the loop:\n{t}",
                never.trim()
            );
        }
        // A call of two or more operands keeps its window: a builtin takes
        // its arguments side by side, and a window has them so.
        let t = dis("roll a = \"ab\"\nroll m = {k: 1}\nroll t = null\nfor i in 0..2 {\n  t = a.starts_with(\"a\")\n  t = m.get(\"k\", 0)\n  t = math.max(i, 2)\n  m.set(\"k\", i)\n}\nexhale t\n");
        let c = op_counts(&compile("roll a = \"ab\"\nroll m = {k: 1}\nroll t = null\nfor i in 0..2 {\n  t = a.starts_with(\"a\")\n  t = m.get(\"k\", 0)\n  t = math.max(i, 2)\n  m.set(\"k\", i)\n}\nexhale t\n", level));
        let has = |op: &str| c.get(op).copied().unwrap_or(0);
        assert_eq!(
            (has("callm"), has("callb"), has("callm.l"), has("callb.l")),
            (3, 1, 0, 0),
            "-O{level}:\n{t}"
        );
        // The answer into an operand's own slot.
        let t = dis("pull f(s, xs, t) {\n  s = s.trim()\n  xs = [xs, 1]\n  t = {a: t}\n  s = \"${s}!\"\n  snuff [s, xs, t]\n}\nexhale f(\" a \", [], 0)\n");
        for want in [
            "callm.l   R0, K0 (\"trim\"), L0 [R0]",
            "listof    R1, L1 [R1, K1 (int 1)]",
            "mapof     R2, L2 [K2 (\"a\"), R2]",
            "interp.l  R0, L3 [R0, K3 (\"!\")]",
        ] {
            assert!(t.contains(want), "-O{level}: no `{want}`:\n{t}");
        }
        // Equal lists of one function are one entry.
        let t = dis("roll xs = [1]\nroll a = xs.len()\nroll b = len(xs)\nroll c = [xs]\nroll d = xs.first()\nexhale a, b, c, d\n");
        assert_eq!(t.matches("L1 [R0]").count(), 4, "-O{level}:\n{t}");
        assert!(
            t.contains(", 2 lists,"),
            "-O{level}: `[1]`'s list and that one:\n{t}"
        );
        // An argument that writes what an earlier one read: the read is
        // copied where it stands, before the call, and the list names the
        // copy; the later read of the same slot is another copy.
        let t =
            dis("roll x = 1\npull bump() {\n  x = x + 1\n  snuff x\n}\nexhale [x, bump(), x]\n");
        let main: Vec<&str> = t.split("\n  fn 1 ").next().unwrap_or("").lines().collect();
        let at = |what: &str| {
            main.iter()
                .position(|l| l.contains(what))
                .unwrap_or_else(|| panic!("-O{level}: no `{what}`:\n{t}"))
        };
        // `x` is `R0`, with a cell: each read of it is a `mov` out of it.
        let (call, listof) = (at(" call      "), at(" listof "));
        let copies: Vec<usize> = (0..listof)
            .filter(|k| main[*k].contains(" mov ") && main[*k].ends_with(", R0"))
            .collect();
        assert_eq!(copies.len(), 2, "-O{level}: both reads are copies:\n{t}");
        assert!(
            copies[0] < call && call < copies[1],
            "-O{level}: one read before the call, one after:\n{t}"
        );
        assert!(
            !main[listof].contains("[R0")
                && !main[listof].contains(" R0]")
                && !main[listof].contains(" R0,"),
            "-O{level}: the list names the copies, not the slot:\n{t}"
        );
        // Sixty-four operands are a list; sixty-five a window.
        for (n, listed) in [(64usize, true), (65, false)] {
            let pieces: String = (0..n).map(|k| format!("${{v{k}}}")).collect();
            let src = format!(
                "{}roll xs = [{}]\nroll s = \"{pieces}\"\nexhale xs, s\n",
                declared(n),
                named(n),
            );
            let c = op_counts(&compile(&src, level));
            let has = |op: &str| c.get(op).copied().unwrap_or(0);
            let want = if listed { (1, 1, 0) } else { (0, 0, 1) };
            assert_eq!(
                (has("listof"), has("interp.l"), has("newlist")),
                want,
                "-O{level}, {n}"
            );
            // No piece is a text of its own first, and neither is `xs` for the
            // `exhale`: reading the ones behind it changes nothing.
            assert_eq!(has("interp"), usize::from(!listed), "-O{level}, {n}");
            assert_eq!(
                has("appendlist"),
                if listed { 0 } else { n },
                "-O{level}, {n}"
            );
        }
        // A map of up to thirty-two keys the script wrote, each once, is a
        // `mapof`; thirty-three, a key twice or a computed key is not.
        let keys = |n: usize| {
            (0..n)
                .map(|k| format!("k{k}: {k}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        for (src, listed) in [
            ("exhale {a: 1}\n".to_string(), true),
            (format!("exhale {{{}}}\n", keys(32)), true),
            (format!("exhale {{{}}}\n", keys(33)), false),
            ("exhale {a: 1, a: 2}\n".to_string(), false),
            ("roll k = \"x\"\nexhale {[k]: 1, b: 2}\n".to_string(), false),
        ] {
            let m = compile(&src, level);
            let c = op_counts(&m);
            let has = |op: &str| c.get(op).copied().unwrap_or(0);
            assert_eq!(has("mapof"), usize::from(listed), "-O{level}:\n{src}");
            // Any other is built entry by entry.
            assert_eq!(has("insertmap") == 0, listed, "-O{level}:\n{src}");
            assert_eq!(has("newmap") == 0, listed, "-O{level}:\n{src}");
        }
        // Nothing to read: the window form, in the slot.
        let t = dis("pull f(xs, m, t) {\n  xs = []\n  m = {}\n  t = cig.os()\n  snuff [xs, m, t]\n}\nexhale f(1, 2, 3).len()\n");
        for want in ["newlist   R0, 0", "newmap    R1, 0", "callb     R2, B"] {
            assert!(t.contains(want), "-O{level}: no `{want}`:\n{t}");
        }
    }
}

/// A function with more lists than a list form's operand can name writes
/// the window form past the last one, and a constant past the pool index
/// a list can hold is loaded into a register the list names: the module
/// verifies and runs as the tree-walker does.
#[test]
fn a_function_past_the_tables_reach_falls_back_to_windows() {
    big_stack(|| {
        // Every list of three of 41 names, each list once: 68,921 lists.
        let mut src = declared(41);
        src.push_str("roll t = []\nroll s = 0\n");
        for a in 0..41 {
            for b in 0..41 {
                for c in 0..41 {
                    src.push_str(&format!("t = [v{a}, v{b}, v{c}]\ns += t[0] + t[2]\n"));
                }
            }
        }
        src.push_str(
            "roll u = \"${s} ${t}\"\nexhale s, t, u, [s, 5].len(), {k: s}.len(), str(s).len()\n",
        );
        let m = compile(&src, 0);
        assert_eq!(m.main.lists.len(), 1 << 16, "the table is full");
        let c = op_counts(&m);
        let has = |op: &str| c.get(op).copied().unwrap_or(0);
        // The lists past the table's last are built in a window.
        assert_eq!(has("listof"), 1 << 16);
        assert_eq!(
            has("newlist"),
            1 + 68_921 - (1 << 16) + 1,
            "`[]`, the rest, and `[s, 5]`"
        );
        assert!(
            has("interp") >= 1 && has("newmap") >= 1 && has("callb") >= 1,
            "{c:?}"
        );
        let (want, want_steps) = tree_walker(&src, 0);
        let (got, got_steps) = vm(&m, 0);
        assert_eq!(got, want);
        assert_eq!(got_steps, want_steps);

        // 80,000 constants: the ones past 65,535 are loaded, and the list
        // names the registers.
        let mut src = String::from("roll t = [0, 0]\nroll s = 0\nroll m = {k: 1}\nm.k += 1\n");
        for k in 0..40_000 {
            src.push_str(&format!("t = [{k}, {}]\ns += t[1] - t[0]\n", k + 100_000));
        }
        // A short form's constant too.
        src.push_str("m.k += 200001\nt[0] -= 200002\n");
        src.push_str("exhale s, t, m, {k: 99999, w: 139999}\n");
        let m = compile(&src, 0);
        assert!(m.main.constants.len() > 70_000);
        let c = op_counts(&m);
        let has = |op: &str| c.get(op).copied().unwrap_or(0);
        assert_eq!(
            (has("listof"), has("newlist")),
            (40_001, 0),
            "every one a list form"
        );
        assert!(
            has("loadk") > 10_000,
            "the late constants are loaded: {}",
            has("loadk")
        );
        assert!(
            m.main.lists.len() < 40_000,
            "lists of two registers are one list"
        );
        let (want, want_steps) = tree_walker(&src, 0);
        let (got, got_steps) = vm(&m, 0);
        assert_eq!(got, want);
        assert_eq!(got_steps, want_steps);
    });
}

// ----- the writer's tables: one for the module, lists for a function -------------

/// The writer asks what an instruction is by its id, in one table for the
/// whole module. A function is answered only about its own instructions:
/// a value whose definition names an instruction of another function is
/// not that instruction's constant, as it was not when each function had
/// a table of its own.
#[test]
fn a_function_is_answered_only_about_its_own_instructions() {
    let src = "roll k = 7\npull f(a, b) {\n  snuff a + b\n}\nexhale f(1, 2)\nexhale k\n";
    let mut m = cigscript::lower::cir::lower_source(src, "t.cig").expect("lowers");
    let seven = m.funcs[0]
        .body
        .instrs
        .iter()
        .find(|i| matches!(i.kind, Kind::Const(Const::Int(7))))
        .map(|i| i.id)
        .expect("the top level's 7");
    let pull = m
        .funcs
        .iter_mut()
        .find(|f| f.kind == cigscript::lower::cir::ir::FuncKind::Pull)
        .expect("the pull");
    let b = pull
        .body
        .instrs
        .iter()
        .find_map(|i| match i.kind {
            Kind::Binary(BinOp::Add, _, b) => Some(b),
            _ => None,
        })
        .expect("a + b");
    // `b`, a read of the parameter, is said to be made by the top level's
    // constant: an id the pull does not hold.
    pull.vals[b.0 as usize].def = seven;
    let module = bc::lower(&m).expect("lowers to bytecode");
    let dis = bc::disassemble(&module);
    let (got, _) = vm(&module, 0);
    assert_eq!(got.printed, "3\n7\n", "{dis}");
    assert!(
        !dis.contains("addk"),
        "`b` is no constant of the pull:\n{dis}"
    );
}

/// An id is one instruction's. A module that gives one to two, in two
/// functions or in one, is refused by the writer itself, whoever hands it
/// over: written, it would have one of the two answered for the other.
#[test]
fn a_module_that_gives_one_id_to_two_instructions_is_refused() {
    let src = "pull f(a, b) {\n  snuff a + b\n}\nexhale f(1, 2)\nexhale 3\n";
    for (func, at) in [(1, 0), (0, 1)] {
        let mut m = cigscript::lower::cir::lower_source(src, "t.cig").expect("lowers");
        bc::lower(&m).expect("as it was lowered");
        m.funcs[func].body.instrs[at].id = m.funcs[0].body.instrs[0].id;
        let refused = match bc::lower(&m) {
            Err(e) => e.to_string(),
            Ok(_) => panic!("function {func} was written with an id of the top level's"),
        };
        assert!(refused.contains("stands in two places"), "{refused}");
    }
}

/// A comparison is its branch's jump only when the branch is its one
/// reader. One that something reads again after the branch is made in a
/// register, and both read it there.
#[test]
fn a_comparison_read_again_after_its_branch_is_made_in_a_register() {
    for (op, want) in [("<", "y\ntrue\n"), (">", "false\n"), ("==", "false\n")] {
        let src = format!("roll a = 1\nroll b = 2\nif a {op} b {{\n  exhale \"y\"\n}}\nexhale a\n");
        let mut m = cigscript::lower::cir::lower_source(&src, "t.cig").expect("lowers");
        let main = &mut m.funcs[0];
        let (at, compared) = main
            .body
            .instrs
            .iter()
            .enumerate()
            .find_map(|(n, i)| match i.kind {
                Kind::Binary(BinOp::Lt | BinOp::Gt | BinOp::Eq, ..) => Some((n, i.result?)),
                _ => None,
            })
            .expect("the comparison");
        assert!(
            matches!(main.body.instrs[at + 1].kind, Kind::If { cond, .. } if cond == compared),
            "the branch stands right after its comparison"
        );
        // The last `exhale` reads the comparison too: a second reader.
        let last = main
            .body
            .instrs
            .iter_mut()
            .rev()
            .find_map(|i| match &mut i.kind {
                Kind::Exhale(vs) => Some(vs),
                _ => None,
            })
            .expect("the last exhale");
        last[0] = compared;
        let module = bc::lower(&m).expect("lowers to bytecode");
        let (got, _) = vm(&module, 0);
        assert_eq!(got.printed, want, "{src}\n{}", bc::disassemble(&module));
    }
}

/// What the writer decides for a value lies in lists by the value's
/// number, and every function numbers its values from zero. A function
/// lowered after another starts with nothing decided: the first one's
/// fused comparison, its constants never loaded, its slot reads with no
/// copy and its hoisted constants are not the second one's, whose values
/// with the same numbers are plain ones.
#[test]
fn a_functions_lists_start_empty() {
    // Each pull's values 0.. are the kinds the pull before it decided
    // something else for.
    let src = "\
pull first(a, b) {
  roll n = 0
  for i in 0..3 {
    if a < b {
      n = n + 1000
    }
  }
  snuff n
}
pull second(a, b) {
  roll t = a + b
  roll u = t * b
  roll s = [t, u, a]
  snuff s
}
pull third(a, b) {
  roll n = 0
  for i in 0..2 {
    if a < b {
      n = n + 1000
    }
  }
  snuff n + a
}
exhale first(1, 2)
exhale second(3, 4)
exhale third(5, 6)
exhale second(1, 1)
";
    for level in [0, 1] {
        let module = compile(src, level);
        let (got, _) = vm(&module, 0);
        let (want, _) = tree_walker(src, 0);
        assert_eq!(
            got.printed,
            want.printed,
            "-O{level}\n{}",
            bc::disassemble(&module)
        );
        assert!(
            got.printed.starts_with("3000\n") && got.printed.contains("\n2005\n"),
            "{}",
            got.printed
        );
    }
    // A function lowered alone is the function lowered after others: the
    // same code, whatever was decided before it.
    let alone = "pull second(a, b) {\n  roll t = a + b\n  roll u = t * b\n  roll s = [t, u, a]\n  snuff s\n}\nexhale second(3, 4)\n";
    let code = |m: &Module, name: &str| {
        let f = m
            .main
            .children
            .iter()
            .find(|f| f.name == name)
            .unwrap_or_else(|| panic!("no `{name}`"));
        (f.instrs.clone(), f.constants.clone(), f.reg_count)
    };
    for level in [0, 1] {
        assert_eq!(
            code(&compile(src, level), "second"),
            code(&compile(alone, level), "second"),
            "-O{level}"
        );
    }
}

/// A value's register is free again after the position it is last read
/// at, not a position sooner and not one later: the frame of a chain of
/// sums is as small as the values live at once, and each sum is right.
#[test]
fn a_register_is_free_right_after_its_values_last_read() {
    // Each line's values are dead at its end: every line fits the same
    // registers.
    let mut src = String::from("pull f(a, b, c) {\n");
    for _ in 0..40 {
        src.push_str("  exhale (a + b) * (b + c) - (a + c)\n");
    }
    src.push_str("  snuff (a * b) + (b * c)\n}\nexhale f(2, 3, 4)\n");
    let module = compile(&src, 0);
    let f = &module.main.children[0];
    let one = {
        let short = "pull f(a, b, c) {\n  exhale (a + b) * (b + c) - (a + c)\n  snuff (a * b) + (b * c)\n}\nexhale f(2, 3, 4)\n";
        compile(short, 0).main.children[0].reg_count
    };
    assert_eq!(
        f.reg_count,
        one,
        "forty lines need the registers of one:\n{}",
        bc::disassemble(&module)
    );
    let (got, _) = vm(&module, 0);
    assert_eq!(got.printed, format!("{}18\n", "29\n".repeat(40)));
    // A value read once more, later, is still in its register then.
    let src = "pull g(a, b) {\n  roll s = a + b\n  roll t = [s, a * b, s - b, b - a]\n  roll u = t.len() + s\n  snuff [u, s, t]\n}\nexhale g(5, 7)\n";
    for level in [0, 1] {
        let module = compile(src, level);
        let (got, _) = vm(&module, 0);
        let (want, _) = tree_walker(src, 0);
        assert_eq!(
            got.printed,
            want.printed,
            "-O{level}\n{}",
            bc::disassemble(&module)
        );
        assert!(got.printed.starts_with("[16, 12, "), "{}", got.printed);
    }
}
