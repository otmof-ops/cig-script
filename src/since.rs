// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! When each part of the language and library arrived, so a script and its
//! pin can be checked against each other before anything runs, and so
//! `cig pin` can infer the version a script needs.
//!
//! The library table names every builtin, module function and method with
//! the release it arrived in, those of 1.0.0 included, and a test holds it
//! to the catalogue in both directions: a name joins the table in the
//! change that adds it to the library. The table is the changelog, read
//! the other way round.
//!
//! **A method is known by its name alone.** `xs.repeat(2)` is `list.repeat`
//! on a list, `string.repeat` on a string, and the script's own function on
//! a map that holds one called `repeat`. The text says which only where the
//! receiver is a literal. Everywhere else such a call has *readings*, every
//! method of that name, and two releases come of them: the oldest, which
//! the script needs for certain (`since`), and the newest, which has the
//! call whatever the receiver turns out to be (`at_most`). `cig check`
//! holds a pin to the first and `cig pin` writes the second, because a pin
//! that is too high is safe and one that is too low is not.

use crate::syntax::ast::*;
use crate::syntax::span::Span;
use crate::update::Version;

/// The builtins, module functions and methods of 1.0.0. A method is named
/// with its receiver (`list.map`).
///
/// This and [`LATER`] are each one string, read when a script is checked
/// or pinned, and not a table of names: the binary is static-pie, and a
/// table of pointers is settled again at every start (cig-script#306).
const FIRST_LIBRARY: &str = "\
len str repr int float bool type_of range keys values entries assert exit stdin light
fs.read_text fs.read_lines fs.exists fs.is_file fs.is_dir fs.size fs.modified_ms fs.list
fs.glob fs.cwd fs.home fs.write_text fs.append_text fs.mkdir fs.rm fs.cp fs.mv
path.join path.base path.dir path.ext path.stem path.with_ext path.normalize path.is_abs
path.abs path.parts
json.parse json.stringify json.load json.save
text.matches text.find text.find_all text.captures text.replace text.split text.template
proc.run proc.which
time.now_ms time.now_iso time.stamp time.sleep_ms time.format_ms
hash.sha256 hash.sha256_file hash.short
math.abs math.min math.max math.floor math.ceil math.round math.sqrt math.pow math.clamp
env.get env.has env.all env.set env.unset
csv.parse csv.stringify csv.read csv.write
log.debug log.info log.warn log.error
string.len string.upper string.lower string.trim string.trim_start string.trim_end
string.split string.lines string.chars string.contains string.starts_with string.ends_with
string.replace string.find string.slice string.repeat string.pad_left string.pad_right
string.reverse string.is_empty string.to_int string.to_float
list.len list.is_empty list.push list.pop list.insert list.remove list.first list.last
list.get list.slice list.contains list.index_of list.map list.filter list.reduce list.each
list.any list.all list.find list.sort list.sort_by list.reverse list.join list.unique
list.flatten list.sum list.min list.max list.zip list.enumerate list.chunks list.copy
map.len map.is_empty map.keys map.values map.entries map.has map.get map.set map.remove
map.merge map.copy
";

/// What arrived after 1.0.0, a release a line, oldest first: the release,
/// then the names that arrived in it. What is on `main` and in no release
/// yet is under the release it will be in.
const LATER: &str = "\
1.1.0 proc.text proc.lines proc.json proc.csv proc.kv proc.pipe proc.shell
1.2.0 cig.version cig.os cig.arch cig.run_id
1.12.0 proc.apply_layer proc.discard_layer
1.20.0 pass.issue pass.find pass.memo pass.check pass.narrow pass.spend pass.show pass.recording
1.26.0 string.count list.repeat list.counts list.count list.extend map.inc
1.27.0 time.mono_ns
";

/// The kinds of value that have methods, as the catalogue names them.
const RECEIVERS: [&str; 3] = ["string", "list", "map"];

/// A hop's options as 1.0.0 read them. The walk says nothing about these;
/// they are here so that a test can hold the two lists to every key
/// `src/stdlib/proc.rs` accepts.
#[cfg(test)]
const FIRST_OPTIONS: &str = "cwd env stdin timeout_ms check";

/// The options of a hop (`proc.run`, `proc.text`, `proc.pipe` and the
/// rest) that arrived after 1.0.0, a release a line, oldest first. A cig
/// refuses an option it does not know, so a script that writes one needs
/// the release that reads it. An option of the box is named with it:
/// `box.contain` is `contain` in the map under `box`.
const LATER_OPTIONS: &str = "\
1.1.0 clean_env encoding grace_ms header ok sep
1.2.0 touches
1.5.0 touches_sealed
1.6.0 box
1.11.0 box.network box.allow_hosts box.pidns box.apply
1.12.0 box.contain box.expect
1.13.0 stream box.quiet
1.14.0 reads
1.18.0 skip
1.20.0 env_reads
1.21.0 box.watch box.decoys box.pass_reads
";

/// Statements and clauses that arrived after 1.0.0, and what an argument
/// or an option's value says that its function or its key did not at
/// first.
const FEATURES: &[(&str, Version)] = &[
    ("finally", Version(1, 1, 0)),
    ("pack { }", Version(1, 1, 0)),
    ("burn (s) { }", Version(1, 1, 0)),
    ("burn (s) { } unburn { }", Version(1, 1, 0)),
    ("burn (s, label) { }", Version(1, 4, 2)),
    ("fs.write_text(path, text, {sensitive})", Version(1, 5, 0)),
    ("proc.apply_layer(layer, {home})", Version(1, 14, 0)),
    ("reads: [paths]", Version(1, 20, 0)),
    ("pack { own_flags: true }", Version(1, 22, 0)),
];

pub const FIRST: Version = Version(1, 0, 0);

/// The rows of a table that is a release a line ([`LATER`],
/// [`LATER_OPTIONS`]): a name and the release it arrived in.
fn rows_of(table: &'static str) -> impl Iterator<Item = (&'static str, Version)> {
    table.lines().flat_map(|line| {
        let mut words = line.split_ascii_whitespace();
        let release = words.next().and_then(Version::parse);
        words.filter_map(move |name| Some((name, release.clone()?)))
    })
}

/// The rows of [`LATER`].
fn later() -> impl Iterator<Item = (&'static str, Version)> {
    rows_of(LATER)
}

/// The names of [`FIRST_LIBRARY`].
fn first() -> impl Iterator<Item = &'static str> {
    FIRST_LIBRARY.split_ascii_whitespace()
}

/// Is `row` the table's name for `name` under `owner` (`proc.pipe` for
/// `pipe` under `proc`)? Compared in place: nothing is built.
fn is_row(row: &str, owner: &str, name: &str) -> bool {
    row.strip_prefix(owner)
        .and_then(|rest| rest.strip_prefix('.'))
        == Some(name)
}

/// The release a row of the library table arrived in: a builtin (`len`), a
/// module's function (`proc.pipe`) or a method named with its receiver
/// (`list.repeat`). 1.0.0 for a name the table does not have.
pub fn builtin_since(qualified: &str) -> Version {
    later()
        .find(|(row, _)| *row == qualified)
        .map_or(FIRST, |(_, since)| since)
}

/// One use of something newer than 1.0.0, or of something that may be.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Use {
    /// What the script uses, as a message names it: `proc.pipe`,
    /// `list.repeat`, `finally`, or `.repeat()` for a method call whose
    /// receiver the text does not give the kind of.
    pub what: String,
    /// The release the script needs for it at the least. For a call with
    /// `readings` that is the oldest of them, since that one may be what is
    /// called.
    pub since: Version,
    /// The release that has it whatever is called: the newest of the
    /// `readings`, and `since` where there are none.
    pub at_most: Version,
    pub span: Span,
    /// For a method call whose receiver the text does not give the kind
    /// of: every method of that name the receiver may have, oldest first.
    /// Empty for everything else.
    pub readings: Vec<(&'static str, Version)>,
    /// For a call with `readings`: the script's text gives a map a key or
    /// a field of that name (`{inc: f}`, `m.inc = f`, `m["inc"] = f`), so
    /// the call may be the script's own function, which needs no release.
    /// `since` is 1.0.0 then, and `at_most` is still the newest reading.
    pub own_field: bool,
}

impl Use {
    /// The row that sets `at_most`: the name `cig pin` says decided a pin.
    pub fn row(&self) -> &str {
        self.readings
            .last()
            .map_or(self.what.as_str(), |(row, _)| row)
    }
}

/// Every use in a program of something newer than 1.0.0, and every method
/// call that may be one, in source order, each reported once.
pub fn uses(program: &Program) -> Vec<Use> {
    uses_by(program, later().collect())
}

/// [`uses`], by a table whose later rows are `later`.
fn uses_by(program: &Program, later: Vec<(&'static str, Version)>) -> Vec<Use> {
    let mut out = Walk::new(program, later);
    for s in &program.body {
        stmt(s, &mut out);
    }
    // The script's own field answers a call by name wherever in the text
    // it is given, so this is settled once the whole of it has been read.
    for u in &mut out.uses {
        let called = u
            .readings
            .first()
            .and_then(|(row, _)| row.rsplit('.').next());
        if called.is_some_and(|name| out.fields.contains(&name)) {
            u.since = FIRST;
            u.own_field = true;
        }
    }
    let mut seen = std::collections::HashSet::new();
    out.uses
        .retain(|u| seen.insert((u.what.clone(), u.readings.len())));
    out.uses
}

/// The lowest version that has everything the program uses for certain:
/// what `cig check` holds a pin to. A method call whose receiver the text
/// does not give the kind of counts as the oldest method of its name, and
/// as nothing where the script gives a map a field of that name.
pub fn minimum(program: &Program) -> Version {
    uses(program)
        .into_iter()
        .map(|u| u.since)
        .max()
        .unwrap_or(FIRST)
}

/// What `cig pin` writes: the lowest version that has everything the
/// program uses whatever its method calls meet, and the row that decided
/// it (`list.repeat`), `None` when nothing in it is newer than 1.0.0. A
/// method call whose receiver the text does not give the kind of counts as
/// the newest method of its name.
pub fn pin(program: &Program) -> (Version, Option<String>) {
    decided(&uses(program))
}

/// [`pin`], of uses already found: the first of the newest decides.
pub fn decided(uses: &[Use]) -> (Version, Option<String>) {
    let mut by: Option<&Use> = None;
    for u in uses {
        if u.at_most > by.map_or(FIRST, |d| d.at_most.clone()) {
            by = Some(u);
        }
    }
    match by {
        Some(u) => (u.at_most.clone(), Some(u.row().to_string())),
        None => (FIRST, None),
    }
}

/// One walk of a program: what it found, and the table as it reads it.
struct Walk {
    uses: Vec<Use>,
    /// [`LATER`]'s rows, read once for the walk.
    later: Vec<(&'static str, Version)>,
    /// The rows of `later` that are builtins (`len` is one: a name with no
    /// module), less the names in `own`.
    builtins: Vec<(&'static str, Version)>,
    /// The prelude's names that the script declares again at its top
    /// level. Such a name is the script's own on every cig: its
    /// `pull span(xs) { }` is what its `span(xs)` calls, and its
    /// `roll proc = {...}` what its `proc.lines()` reads.
    own: Vec<String>,
    /// The names of the methods in `later`, without their receivers.
    tails: Vec<&'static str>,
    /// Those of `tails` that the script's text gives a map as a key or a
    /// field.
    fields: Vec<&'static str>,
}

impl Walk {
    fn new(program: &Program, later: Vec<(&'static str, Version)>) -> Walk {
        let own: Vec<String> = program
            .body
            .iter()
            .filter_map(|s| match s {
                Stmt::Declare { name, .. } => Some(name),
                Stmt::Pull(f) => Some(&f.name),
                _ => None,
            })
            .filter(|name| {
                crate::stdlib::is_prelude_name(name) || later.iter().any(|(row, _)| row == *name)
            })
            .cloned()
            .collect();
        let builtins = later
            .iter()
            .filter(|(row, _)| !row.contains('.') && !own.iter().any(|name| name == row))
            .cloned()
            .collect();
        let mut tails: Vec<&'static str> = Vec::new();
        for (row, _) in &later {
            let tail = RECEIVERS
                .iter()
                .find_map(|kind| row.strip_prefix(kind)?.strip_prefix('.'));
            if let Some(tail) = tail.filter(|tail| !tails.contains(tail)) {
                tails.push(tail);
            }
        }
        Walk {
            uses: Vec::new(),
            later,
            builtins,
            own,
            tails,
            fields: Vec::new(),
        }
    }

    /// The script's text gives a map the key or the field `name`. Only a
    /// name that a method of `later` has is kept: no other is asked about.
    fn gives(&mut self, name: &str) {
        if let Some(tail) = self.tails.iter().find(|tail| **tail == name) {
            if !self.fields.contains(tail) {
                self.fields.push(tail);
            }
        }
    }

    /// The release the function `name` of the module `module` arrived in,
    /// and `None` when the prelude has no such module or the module no
    /// such function: `xs.repeat(2)` is then a method call.
    fn function_since(&self, module: &str, name: &str) -> Option<Version> {
        if !crate::stdlib::is_prelude_name(module) || self.own.iter().any(|name| name == module) {
            return None;
        }
        self.later
            .iter()
            .find(|(row, _)| is_row(row, module, name))
            .map(|(_, since)| since.clone())
            .or_else(|| {
                first()
                    .any(|row| is_row(row, module, name))
                    .then_some(FIRST)
            })
    }

    /// Every method called `name` that one of `receivers` has, with the
    /// release it arrived in, oldest first. Empty when none of them
    /// arrived after 1.0.0: there is nothing to say about such a call.
    fn methods_named(&self, name: &str, receivers: &[&str]) -> Vec<(&'static str, Version)> {
        let has = |row: &str| receivers.iter().any(|kind| is_row(row, kind, name));
        let mut found: Vec<(&'static str, Version)> = self
            .later
            .iter()
            .filter(|(row, _)| has(row))
            .cloned()
            .collect();
        if found.is_empty() {
            return found;
        }
        found.extend(first().filter(|row| has(row)).map(|row| (row, FIRST)));
        found.sort_by(|a, b| a.1.cmp(&b.1));
        found
    }
}

fn note(out: &mut Walk, what: &str, since: Version, span: Span) {
    if since > FIRST {
        out.uses.push(Use {
            what: what.to_string(),
            at_most: since.clone(),
            since,
            span,
            readings: Vec::new(),
            own_field: false,
        });
    }
}

/// `receiver.name(args)`: a module's function where the receiver names a
/// module that has one (`proc.pipe(...)` parses as a method call on the
/// module's name), and a method call everywhere else.
fn call(out: &mut Walk, receiver: &Expr, name: &str, args: &[Expr], span: Span) {
    if let ExprKind::Ident(module) = &receiver.kind {
        if let Some(since) = out.function_since(module, name) {
            let qualified = format!("{module}.{name}");
            note(out, &qualified, since, span);
            newer_arguments(&qualified, args, span, out);
            return;
        }
    }
    method(out, receiver, name, span);
}

/// A method call. A literal receiver says which method it is, and that
/// one is noted like a function. Any other receiver leaves every method of
/// the name as a reading, and a map's own function of that name as one
/// more, which needs no release.
fn method(out: &mut Walk, receiver: &Expr, name: &str, span: Span) {
    let (receivers, certain): (&[&str], bool) = match &receiver.kind {
        ExprKind::Str(_) => (&RECEIVERS[0..1], true),
        ExprKind::List(_) => (&RECEIVERS[1..2], true),
        ExprKind::Map(entries) => match field(entries, name) {
            Field::Function => return,
            Field::NoFunction => (&RECEIVERS[2..3], true),
            Field::Unknown => (&RECEIVERS[2..3], false),
        },
        // No method on these: such a call stops on every cig.
        ExprKind::Null
        | ExprKind::Bool(_)
        | ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Lambda { .. } => return,
        _ => (&RECEIVERS, false),
    };
    let readings = out.methods_named(name, receivers);
    let (Some((oldest, since)), Some((_, at_most))) =
        (readings.first().cloned(), readings.last().cloned())
    else {
        return;
    };
    if certain {
        note(out, oldest, since, span);
    } else {
        out.uses.push(Use {
            what: format!(".{name}()"),
            since,
            at_most,
            span,
            readings,
            own_field: false,
        });
    }
}

/// What a map literal holds under a name that is being called on it.
enum Field {
    /// A function: the call is the script's own, and no method.
    Function,
    /// Nothing, or a value that is no function: the call is the method.
    NoFunction,
    /// The text does not say: a key is computed, or the value under the
    /// name is.
    Unknown,
}

/// A map that holds a function under the name a call uses is called as a
/// plain function, before any method is looked for.
fn field(entries: &[(MapKey, Expr)], name: &str) -> Field {
    let mut held = Field::NoFunction;
    for (key, value) in entries {
        match key {
            MapKey::Dynamic(_) => return Field::Unknown,
            MapKey::Static(key) if key == name => {
                held = match &value.kind {
                    ExprKind::Lambda { .. } => Field::Function,
                    ExprKind::Null
                    | ExprKind::Bool(_)
                    | ExprKind::Int(_)
                    | ExprKind::Float(_)
                    | ExprKind::Str(_)
                    | ExprKind::List(_)
                    | ExprKind::Map(_) => Field::NoFunction,
                    _ => Field::Unknown,
                };
            }
            MapKey::Static(_) => {}
        }
    }
    held
}

fn block(b: &Block, out: &mut Walk) {
    for s in &b.stmts {
        stmt(s, out);
    }
}

fn stmt(s: &Stmt, out: &mut Walk) {
    match s {
        Stmt::Declare { value, .. } => expr(value, out),
        Stmt::Assign { target, value, .. } => {
            match target {
                AssignTarget::Var(..) => {}
                AssignTarget::Index { object, index } => {
                    if let Some(key) = plain(index) {
                        out.gives(key);
                    }
                    expr(object, out);
                    expr(index, out);
                }
                AssignTarget::Member { object, name, .. } => {
                    out.gives(name);
                    expr(object, out);
                }
            }
            expr(value, out);
        }
        Stmt::Pull(f) => block(&f.body, out),
        Stmt::Chain(c) => c.steps.iter().for_each(|e| expr(e, out)),
        Stmt::Pack(p) => {
            note(out, "pack { }", feature("pack { }"), p.span);
            if let Some(o) = p.options.first() {
                let what = "pack { own_flags: true }";
                note(out, what, feature(what), o.name_span);
            }
            p.roots.iter().for_each(|e| expr(e, out));
        }
        Stmt::Snuff { value, .. } => {
            if let Some(v) = value {
                expr(v, out);
            }
        }
        Stmt::Exhale { values, .. } => values.iter().for_each(|e| expr(e, out)),
        Stmt::Cough { value, .. } => expr(value, out),
        Stmt::If {
            branches,
            otherwise,
            ..
        } => {
            for (c, b) in branches {
                expr(c, out);
                block(b, out);
            }
            if let Some(b) = otherwise {
                block(b, out);
            }
        }
        Stmt::While { cond, body, .. } => {
            expr(cond, out);
            block(body, out);
        }
        Stmt::For { iter, body, .. } => {
            expr(iter, out);
            block(body, out);
        }
        Stmt::Break(_) | Stmt::Continue(_) => {}
        Stmt::Try {
            body,
            handler,
            finally,
            span,
            ..
        } => {
            block(body, out);
            if let Some(h) = handler {
                block(h, out);
            }
            if let Some(f) = finally {
                note(out, "finally", feature("finally"), *span);
                block(f, out);
            }
        }
        Stmt::Burn {
            body,
            unburn,
            state,
            label,
            span,
            ..
        } => {
            // A burn's state map arrived with the compensation that reads
            // it, and is as new without one.
            if state.is_some() && unburn.is_none() {
                note(out, "burn (s) { }", feature("burn (s) { }"), *span);
            }
            if label.is_some() {
                note(
                    out,
                    "burn (s, label) { }",
                    feature("burn (s, label) { }"),
                    *span,
                );
            }
            if unburn.is_some() {
                note(
                    out,
                    "burn (s) { } unburn { }",
                    feature("burn (s) { } unburn { }"),
                    *span,
                );
            }
            block(body, out);
            if let Some(u) = unburn {
                block(u, out);
            }
        }
        Stmt::Expr(e) => expr(e, out),
    }
}

/// What a call's arguments use that arrived after the builtin itself: a
/// hop's options, `fs.write_text`'s third argument, `proc.apply_layer`'s
/// second.
fn newer_arguments(qualified: &str, args: &[Expr], span: Span, out: &mut Walk) {
    if qualified == "proc.apply_layer" {
        if args.len() >= 2 {
            let what = "proc.apply_layer(layer, {home})";
            note(out, what, feature(what), span);
        }
    } else if qualified.starts_with("proc.") {
        // A hop's options are its last argument. Written out as a map,
        // they are read; handed over in a variable, nothing is said.
        if let Some(Expr {
            kind: ExprKind::Map(entries),
            ..
        }) = args.last()
        {
            hop_options(entries, span, out);
        }
    } else if matches!(qualified, "fs.write_text" | "fs.append_text") && args.len() >= 3 {
        let what = "fs.write_text(path, text, {sensitive})";
        note(out, what, feature(what), span);
    }
}

/// A hop's options, written out: every key that arrived after 1.0.0, every
/// key of the box where the map under `box` is written out too, and
/// `reads` as a list of paths, which is newer than `reads: true`.
fn hop_options(entries: &[(MapKey, Expr)], span: Span, out: &mut Walk) {
    let table: Vec<(&'static str, Version)> = rows_of(LATER_OPTIONS).collect();
    for (key, value) in entries {
        let MapKey::Static(key) = key else { continue };
        // A row with a dot in it is an option of the box, found below.
        let row = table
            .iter()
            .find(|(row, _)| row == key && !row.contains('.'));
        if let Some((row, since)) = row {
            // The box is named as it was before it had options of its own.
            let what = if *row == "box" { "box: true" } else { row };
            note(out, what, since.clone(), span);
        }
        match (key.as_str(), &value.kind) {
            ("box", ExprKind::Map(inner)) => {
                for (key, _) in inner {
                    let MapKey::Static(key) = key else { continue };
                    if let Some((_, since)) = table.iter().find(|(row, _)| is_row(row, "box", key))
                    {
                        note(out, &format!("box: {{{key}}}"), since.clone(), span);
                    }
                }
            }
            ("reads", ExprKind::List(_)) => {
                let what = "reads: [paths]";
                note(out, what, feature(what), span);
            }
            _ => {}
        }
    }
}

/// The text of a string literal with nothing interpolated, if `e` is one.
fn plain(e: &Expr) -> Option<&str> {
    match &e.kind {
        ExprKind::Str(pieces) => match pieces.as_slice() {
            [StrPiece::Lit(text)] => Some(text),
            _ => None,
        },
        _ => None,
    }
}

fn feature(name: &str) -> Version {
    FEATURES
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, v)| v.clone())
        .unwrap_or(FIRST)
}

fn expr(e: &Expr, out: &mut Walk) {
    match &e.kind {
        ExprKind::Null | ExprKind::Bool(_) | ExprKind::Int(_) | ExprKind::Float(_) => {}
        ExprKind::Ident(name) => {
            // A builtin that arrived after 1.0.0, called or handed on.
            let since = out.builtins.iter().find(|(row, _)| row == name);
            if let Some((row, since)) = since.cloned() {
                note(out, row, since, e.span);
            }
        }
        ExprKind::Str(pieces) => {
            for p in pieces {
                if let StrPiece::Expr(x) = p {
                    expr(x, out);
                }
            }
        }
        ExprKind::List(items) => items.iter().for_each(|i| expr(i, out)),
        ExprKind::Map(entries) => {
            for (k, v) in entries {
                match k {
                    MapKey::Static(key) => out.gives(key),
                    MapKey::Dynamic(x) => {
                        if let Some(key) = plain(x) {
                            out.gives(key);
                        }
                        expr(x, out);
                    }
                }
                expr(v, out);
            }
        }
        ExprKind::Unary { expr: inner, .. } => expr(inner, out),
        ExprKind::Binary { lhs, rhs, .. } | ExprKind::Pipe { lhs, rhs } => {
            expr(lhs, out);
            expr(rhs, out);
        }
        ExprKind::Call { callee, args } => {
            expr(callee, out);
            args.iter().for_each(|a| expr(a, out));
        }
        ExprKind::Method {
            receiver,
            name,
            args,
            ..
        } => {
            call(out, receiver, name, args, e.span);
            expr(receiver, out);
            args.iter().for_each(|a| expr(a, out));
        }
        ExprKind::Member { object, name, .. } => {
            // A module's function taken as a value (`stick f = proc.pipe`).
            // A method cannot be taken as one.
            if let ExprKind::Ident(module) = &object.kind {
                if let Some(since) = out.function_since(module, name) {
                    note(out, &format!("{module}.{name}"), since, e.span);
                }
            }
            expr(object, out);
        }
        ExprKind::Index { object, index } => {
            expr(object, out);
            expr(index, out);
        }
        ExprKind::Lambda { body, .. } => match body {
            LambdaBody::Expr(x) => expr(x, out),
            LambdaBody::Block(b) => block(b, out),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syntax::parse;

    #[test]
    fn the_table_infers_what_a_script_needs() {
        let p = parse("exhale 1\nstick s = fs.read_text(\"a\")\n").unwrap();
        assert_eq!(minimum(&p), Version(1, 0, 0));
        assert!(uses(&p).is_empty());
        let p = parse("burn { stick r = proc.pipe([[\"ls\"], [\"wc\"]]) }\n").unwrap();
        let u = uses(&p);
        assert_eq!(u.len(), 1);
        assert_eq!(u[0].what, "proc.pipe");
        assert_eq!(minimum(&p), Version(1, 1, 0));
        let p = parse("try { exhale 1 } finally { exhale 2 }\n").unwrap();
        assert_eq!(uses(&p)[0].what, "finally");
        let p =
            parse("pack { \"./build\" }\nburn (s) { s.x = 1 } unburn { exhale s.x }\n").unwrap();
        let found = uses(&p);
        let names: Vec<&str> = found.iter().map(|u| u.what.as_str()).collect();
        assert_eq!(names, vec!["pack { }", "burn (s) { } unburn { }"]);
        // A lambda's own `pack(x) =>` is not the pack statement.
        let p = parse("stick f = pack(x) => x + 1\n").unwrap();
        assert!(uses(&p).is_empty());
        // A burn with a state map and no compensation is 1.1.0's too; a
        // plain burn is as old as cig.
        let p = parse("burn (s) { s.x = 1 }\n").unwrap();
        assert_eq!(uses(&p)[0].what, "burn (s) { }");
        assert_eq!(minimum(&p), Version(1, 1, 0));
        let p = parse("burn { exhale 1 }\n").unwrap();
        assert!(uses(&p).is_empty());
    }

    #[test]
    fn hop_options_and_the_third_argument_count_too() {
        let p = parse(
            "pack { \"./p\" }\nburn {\n  proc.run(\"x\", [], {cwd: \"p\", touches_sealed: [\"*.db\"]})\n  fs.write_text(\"a\", \"b\", {sensitive: true})\n}\n",
        )
        .unwrap();
        let names: Vec<String> = uses(&p).into_iter().map(|u| u.what).collect();
        assert!(names.iter().any(|n| n == "touches_sealed"), "{names:?}");
        assert!(
            names
                .iter()
                .any(|n| n == "fs.write_text(path, text, {sensitive})"),
            "{names:?}"
        );
        assert_eq!(minimum(&p), Version(1, 5, 0));
        let p = parse("pack { \"./p\" }\nburn { proc.run(\"x\", [], {box: true}) }\n").unwrap();
        assert_eq!(minimum(&p), Version(1, 6, 0));
        // The same keys on a map that is not a hop's options are nothing.
        let p = parse("stick m = {box: true, touches_sealed: 1}\n").unwrap();
        assert!(uses(&p).is_empty());
    }

    #[test]
    fn a_pack_option_needs_the_cig_that_reads_it() {
        let p = parse("pack { \".\", own_flags: true }\n").unwrap();
        let names: Vec<String> = uses(&p).into_iter().map(|u| u.what).collect();
        assert_eq!(names, vec!["pack { }", "pack { own_flags: true }"]);
        assert_eq!(minimum(&p), Version(1, 22, 0));
        let p = parse("pack { \".\" }\n").unwrap();
        assert_eq!(minimum(&p), Version(1, 1, 0));
    }

    /// The release that is being made: the next minor one after
    /// `Cargo.toml`'s version, where what is on `main` and in no release
    /// goes.
    fn next_minor() -> Version {
        let now = Version::current();
        Version(now.0, now.1 + 1, 0)
    }

    /// Every name of the library, as the catalogue has it (what
    /// `cig language` lists), with the file its table is in.
    fn library() -> Vec<(&'static str, String)> {
        let mut all: Vec<(&'static str, String)> = Vec::new();
        for (group, rows) in crate::stdlib::catalogue() {
            let file = match group.strip_suffix(" methods") {
                Some(kind) => {
                    assert!(
                        RECEIVERS.contains(&kind),
                        "the catalogue has `{group}` and src/since.rs does not know `{kind}` as a receiver: add it to RECEIVERS, and to `method`, which reads a literal of that kind"
                    );
                    for (name, ..) in &rows {
                        assert!(
                            is_row(name, kind, name.rsplit('.').next().unwrap_or(name)),
                            "`{name}` is among the {group} and is not named `{kind}.<method>`"
                        );
                    }
                    "src/stdlib/methods.rs".to_string()
                }
                None if group == "globals" => "src/stdlib/core.rs".to_string(),
                None => format!("src/stdlib/{group}.rs"),
            };
            all.extend(rows.iter().map(|(name, ..)| (*name, file.clone())));
        }
        // Nothing a script can call is left out of the catalogue.
        for b in crate::stdlib::builtin_catalogue() {
            assert!(all.iter().any(|(name, _)| *name == b.name), "{}", b.name);
        }
        all
    }

    /// The table and the catalogue hold the same names, so the next
    /// builtin, function or method cannot be added without the release it
    /// arrives in (cig-script#352).
    #[test]
    fn the_table_has_a_row_for_every_name_of_the_library_and_no_other() {
        let rows: Vec<&str> = first().chain(later().map(|(row, _)| row)).collect();
        let library = library();
        for (name, file) in &library {
            assert!(
                rows.contains(name),
                "`{name}` is in the library ({file}) and has no row in src/since.rs: add it to `LATER` there, on the line of the release it arrives in ({} for what no release has yet)",
                next_minor()
            );
        }
        for row in &rows {
            assert!(
                library.iter().any(|(name, _)| name == row),
                "src/since.rs has a row for `{row}`, and the library has no builtin, function or method of that name: take the row out of `FIRST_LIBRARY` or `LATER`, or give it the name src/stdlib has"
            );
            assert_eq!(
                rows.iter().filter(|other| *other == row).count(),
                1,
                "src/since.rs has more than one row for `{row}`"
            );
        }
        assert_eq!(rows.len(), library.len());

        a_release_a_line("LATER", LATER);
    }

    /// A table of what arrived after 1.0.0 is a release a line, oldest
    /// first, each written as cig writes a version, and every line is read.
    fn a_release_a_line(name: &str, table: &'static str) {
        let lines: Vec<&str> = table.lines().collect();
        let mut before = FIRST;
        for line in &lines {
            let release = line.split(' ').next().unwrap_or_default();
            let read = Version::parse(release)
                .unwrap_or_else(|| panic!("`{line}` in `{name}` does not start with a release"));
            assert_eq!(read.to_string(), release, "`{line}`");
            assert!(read > before, "`{line}` is not after {before} in `{name}`");
            assert!(line.split(' ').count() > 1, "`{line}` names nothing");
            before = read;
        }
        assert_eq!(
            rows_of(table).count(),
            lines
                .iter()
                .map(|l| l.split(' ').count() - 1)
                .sum::<usize>()
        );
    }

    /// Where a hop's options are read.
    const PROC: &str = include_str!("stdlib/proc.rs");

    /// The keys a match in `src/stdlib/proc.rs` reads, from `from` to the
    /// arm that refuses a key it does not know: the key of every
    /// `("key", ...) =>` arm, each name of an alternation. The keys are
    /// match arms there and nowhere a list, so the source is read: nothing
    /// is written twice, and a new arm is a key this finds.
    fn keys_matched(from: &str) -> Vec<&'static str> {
        let start = PROC.find(from).unwrap_or_else(|| {
            panic!("src/stdlib/proc.rs has no `{from}` any more: this test reads the option keys from the match that follows it, and has to be told where they are read now")
        });
        let mut keys: Vec<&'static str> = Vec::new();
        for line in PROC[start..].lines() {
            let line = line.trim_start();
            if line.starts_with("(other, _) =>") {
                assert!(!keys.is_empty(), "no key is matched after `{from}`");
                return keys;
            }
            let Some(mut rest) = line.strip_prefix('(') else {
                continue;
            };
            while let Some((key, after)) = rest.strip_prefix('"').and_then(|r| r.split_once('"')) {
                if !keys.contains(&key) {
                    keys.push(key);
                }
                match after.trim_start().strip_prefix('|') {
                    Some(more) => rest = more.trim_start(),
                    None => break,
                }
            }
        }
        panic!("src/stdlib/proc.rs has no arm `(other, _) =>` after `{from}`: this test reads the option keys up to the arm that refuses an unknown one")
    }

    /// A cig refuses a hop option it does not know, so every key
    /// `src/stdlib/proc.rs` accepts has the release it arrived in, and the
    /// next one cannot be added without it (cig-script#352).
    #[test]
    fn the_options_table_has_a_row_for_every_key_a_hop_accepts_and_no_other() {
        let hop = keys_matched("impl Options {");
        let of_the_box = keys_matched("fn parse_box_spec(");
        let rows: Vec<&str> = FIRST_OPTIONS
            .split_ascii_whitespace()
            .chain(rows_of(LATER_OPTIONS).map(|(row, _)| row))
            .collect();
        for key in &hop {
            assert!(
                rows.contains(key),
                "`{key}` is an option a hop accepts (`Options::parse`, src/stdlib/proc.rs) and has no row in src/since.rs: add `{key}` to `LATER_OPTIONS` there, on the line of the release it arrives in ({} for what no release has yet)",
                next_minor()
            );
        }
        for key in &of_the_box {
            assert!(
                rows.iter().any(|row| is_row(row, "box", key)),
                "`{key}` is an option the box accepts (`parse_box_spec`, src/stdlib/proc.rs) and has no row in src/since.rs: add `box.{key}` to `LATER_OPTIONS` there, on the line of the release it arrives in ({} for what no release has yet)",
                next_minor()
            );
        }
        for row in &rows {
            let accepted = match row.split_once('.') {
                Some(("box", key)) => of_the_box.contains(&key),
                Some(_) => false,
                None => hop.contains(row),
            };
            assert!(
                accepted,
                "src/since.rs has a row for the hop option `{row}`, and src/stdlib/proc.rs has no arm that reads it (`Options::parse`, or `parse_box_spec` for `box.<key>`): take the row out of `FIRST_OPTIONS` or `LATER_OPTIONS`"
            );
            assert_eq!(
                rows.iter().filter(|other| *other == row).count(),
                1,
                "src/since.rs has more than one row for the hop option `{row}`"
            );
        }
        assert_eq!(rows.len(), hop.len() + of_the_box.len());
        a_release_a_line("LATER_OPTIONS", LATER_OPTIONS);
        // The error for an option a hop does not know lists by hand the
        // ones it does.
        let hint = PROC.split_once("use one of ").expect("the hint");
        let hint = hint.1.split_once('"').expect("its end").0;
        let mut listed: Vec<&str> = hint.split(", ").collect();
        let mut all = hop.clone();
        listed.sort_unstable();
        all.sort_unstable();
        assert_eq!(
            listed, all,
            "the hint of `unknown option` in src/stdlib/proc.rs"
        );
        // The reading itself: it finds what is known to be there, and an
        // alternation's names with it.
        for key in ["cwd", "touches_sealed", "box", "stream", "env_reads"] {
            assert!(hop.contains(&key), "{key}: {hop:?}");
        }
        for key in ["network", "contain", "pass_reads"] {
            assert!(of_the_box.contains(&key), "{key}: {of_the_box:?}");
        }
        assert!(!hop.contains(&"contain") && !of_the_box.contains(&"cwd"));
    }

    /// A row says the release something arrived in. The newest that can
    /// be true is the release being made.
    #[test]
    fn no_row_is_newer_than_the_next_minor_release() {
        let next = next_minor();
        for (row, since) in later().chain(rows_of(LATER_OPTIONS)) {
            assert!(
                since <= next,
                "src/since.rs says `{row}` arrived in {since}, and the next release after {} is {next}",
                Version::current()
            );
        }
        for (feature, since) in FEATURES {
            assert!(
                *since <= next,
                "src/since.rs says `{feature}` arrived in {since}, and the next release after {} is {next}",
                Version::current()
            );
            assert!(*since > FIRST, "`{feature}`");
        }
    }

    fn found(source: &str) -> Vec<(String, Version, Version)> {
        uses(&parse(source).unwrap())
            .into_iter()
            .map(|u| (u.what, u.since, u.at_most))
            .collect()
    }

    fn one(what: &str, since: Version) -> Vec<(String, Version, Version)> {
        vec![(what.to_string(), since.clone(), since)]
    }

    const NEW: Version = Version(1, 26, 0);

    #[test]
    fn a_literal_receiver_says_which_method_is_called() {
        assert_eq!(found("exhale [1].repeat(2)\n"), one("list.repeat", NEW));
        assert_eq!(
            found("exhale \"ab\".count(\"a\")\n"),
            one("string.count", NEW)
        );
        assert_eq!(
            found("stick n = 2\nexhale \"a${n}\".count(\"a\")\n"),
            one("string.count", NEW)
        );
        assert_eq!(found("exhale {a: 1}.inc(\"a\")\n"), one("map.inc", NEW));
        // `string.repeat` is as old as cig, and so is every other method
        // of these three: nothing is said about them.
        assert!(found("exhale \"ab\".repeat(2), [1].len(), {a: 1}.keys()\n").is_empty());
        // A map has no `repeat` and a string no `inc`: the call stops on
        // every cig, and no release has it.
        assert!(found("exhale {a: 1}.repeat(2), \"a\".inc(\"a\")\n").is_empty());
        // Nothing has a method on a number, a bool, null or a function.
        assert!(found("exhale 5.repeat(2), true.count(1), null.inc(1)\n").is_empty());
        let p = parse("exhale [1].repeat(2)\n").unwrap();
        assert_eq!(minimum(&p), NEW);
        assert_eq!(pin(&p), (NEW, Some("list.repeat".to_string())));
    }

    #[test]
    fn a_map_literal_that_holds_a_function_of_the_name_calls_its_own() {
        // The map's function is called before any method is looked for.
        assert!(found("exhale {inc: pack(n) => n + 1}.inc(1)\n").is_empty());
        assert!(found("exhale {inc: pack(n) { snuff n + 1 }, a: 1}.inc(1)\n").is_empty());
        // A value that is no function leaves the method.
        assert_eq!(found("exhale {inc: 5}.inc(\"inc\")\n"), one("map.inc", NEW));
        // The last value under the name is the one the map holds.
        assert_eq!(
            found("exhale {inc: pack(n) => n, inc: 5}.inc(\"inc\")\n"),
            one("map.inc", NEW)
        );
        // A name or a computed key: the text does not say what is held.
        // Under a name the map may hold a function, and the script needs
        // nothing for certain; a computed key says nothing of the kind.
        for (source, since, own_field) in [
            (
                "pull f(n) { snuff n }\nexhale {inc: f}.inc(1)\n",
                FIRST,
                true,
            ),
            (
                "stick k = \"inc\"\nexhale {[k]: 1}.inc(\"a\")\n",
                NEW,
                false,
            ),
        ] {
            let u = uses(&parse(source).unwrap());
            assert_eq!(u.len(), 1, "{source}");
            assert_eq!(u[0].what, ".inc()");
            assert_eq!(u[0].readings, vec![("map.inc", NEW)]);
            assert_eq!((u[0].since.clone(), u[0].at_most.clone()), (since, NEW));
            assert_eq!(u[0].own_field, own_field, "{source}");
        }
    }

    /// Where the script's text gives any map a key or a field of a
    /// method's name, a call of that name on a receiver the text does not
    /// give the kind of may be the script's own function: the script needs
    /// nothing for certain, and a pin still counts the method.
    #[test]
    fn a_field_of_the_methods_name_in_the_scripts_text_answers_the_call() {
        let call = "pull bump(m) { snuff m.inc(\"a\") }\n";
        // Nothing in the text: the method's release, for certain.
        let p = parse(call).unwrap();
        let u = uses(&p);
        assert_eq!((u[0].since.clone(), u[0].own_field), (NEW, false));
        assert_eq!(minimum(&p), NEW);
        for gives in [
            "stick m = {inc: pack(n) => n + 1}\n",
            "stick m = {a: {inc: 1}}\n",
            "stick m = {\"inc\": pack(n) => n + 1}\n",
            "stick m = {[\"inc\"]: pack(n) => n + 1}\n",
            "roll m = {}\nm.inc = pack(n) => n + 1\n",
            "roll m = {}\nm[\"inc\"] = pack(n) => n + 1\n",
            "pull later() {\n  roll m = {}\n  m.inc = 1\n}\n",
        ] {
            // Before the call in the text and after it.
            for source in [format!("{gives}{call}"), format!("{call}{gives}")] {
                let p = parse(&source).unwrap();
                let u = uses(&p);
                assert_eq!(u.len(), 1, "{source}");
                assert_eq!(u[0].what, ".inc()", "{source}");
                assert!(u[0].own_field, "{source}");
                assert_eq!(
                    (u[0].since.clone(), u[0].at_most.clone()),
                    (FIRST, NEW),
                    "{source}"
                );
                assert_eq!(u[0].readings, vec![("map.inc", NEW)], "{source}");
                assert_eq!(minimum(&p), FIRST, "{source}");
                assert_eq!(pin(&p), (NEW, Some("map.inc".to_string())), "{source}");
            }
        }
        // Another name, a computed key, an interpolated one, a variable
        // called `inc`: none of them gives a map that field.
        for other in [
            "stick m = {count: 1}\n",
            "stick k = \"inc\"\nroll m = {}\nm[k] = 1\n",
            "stick k = \"c\"\nroll m = {}\nm[\"in${k}\"] = 1\n",
            "stick inc = 1\n",
        ] {
            let p = parse(&format!("{other}{call}")).unwrap();
            assert_eq!(minimum(&p), NEW, "{other}");
            assert!(!uses(&p)[0].own_field, "{other}");
        }
        // A literal receiver is a method for certain, whatever else the
        // script holds: a list has no fields.
        let p = parse("stick m = {repeat: pack(n) => n}\nexhale [1].repeat(2)\n").unwrap();
        assert_eq!(minimum(&p), NEW);
        assert!(uses(&p).iter().all(|u| !u.own_field));
    }

    #[test]
    fn a_hops_options_count_by_the_release_that_reads_them() {
        let needs = |options: &str| -> (Vec<String>, Version) {
            let p = parse(&format!(
                "pack {{ \"./p\" }}\nburn {{ proc.run(\"x\", [], {options}) }}\n"
            ))
            .unwrap();
            let names = uses(&p)
                .into_iter()
                .map(|u| u.what)
                .filter(|what| what != "pack { }")
                .collect();
            (names, minimum(&p))
        };
        let v = |minor: u64| Version(1, minor, 0);
        // The options of 1.0.0 say nothing; the pack is 1.1.0's.
        assert_eq!(
            needs("{cwd: \"p\", env: {A: \"b\"}, stdin: \"x\", timeout_ms: 5, check: true}"),
            (vec![], v(1))
        );
        for (options, what, since) in [
            ("{ok: [0, 1]}", "ok", v(1)),
            ("{clean_env: true}", "clean_env", v(1)),
            ("{touches: [\"a\"]}", "touches", v(2)),
            ("{touches_sealed: [\"*.db\"]}", "touches_sealed", v(5)),
            ("{box: true}", "box: true", v(6)),
            ("{stream: true}", "stream", v(13)),
            ("{reads: true}", "reads", v(14)),
            ("{skip: [\"b/**\"]}", "skip", v(18)),
            ("{env_reads: [\"HOME\"]}", "env_reads", v(20)),
        ] {
            assert_eq!(needs(options), (vec![what.to_string()], since), "{options}");
        }
        // `reads` as a list of paths is newer than `reads: true`.
        assert_eq!(
            needs("{reads: [\"a.txt\"]}"),
            (
                vec!["reads".to_string(), "reads: [paths]".to_string()],
                v(20)
            )
        );
        // The box's own options, where the map under `box` is written out.
        for (options, what, since) in [
            ("{box: {network: \"off\"}}", "box: {network}", v(11)),
            ("{box: {apply: \"never\"}}", "box: {apply}", v(11)),
            (
                "{box: {contain: true, network: \"off\", pidns: true}}",
                "box: {contain}",
                v(12),
            ),
            ("{box: {quiet: true}}", "box: {quiet}", v(13)),
            ("{box: {watch: true}}", "box: {watch}", v(21)),
            ("{box: {decoys: [\"~/.netrc\"]}}", "box: {decoys}", v(21)),
        ] {
            let (names, min) = needs(options);
            assert_eq!(names[0], "box: true", "{options}");
            assert!(names.iter().any(|n| n == what), "{options}: {names:?}");
            assert_eq!(min, since, "{options}");
        }
        // The newest option decides, wherever in the map it is written.
        assert_eq!(
            needs("{cwd: \"p\", box: {pidns: true, pass_reads: {}}, ok: [0]}").1,
            v(21)
        );
        // Options that are not written out say nothing, whole or in part.
        let p = parse("stick o = {stream: true}\nburn { proc.run(\"x\", [], o) }\n").unwrap();
        assert!(uses(&p).is_empty());
        let p = parse("stick b = {watch: true}\nburn { proc.run(\"x\", [], {box: b}) }\n").unwrap();
        assert_eq!(minimum(&p), v(6));
        // A box option is one under `box`, and nowhere else.
        assert_eq!(needs("{watch: true}"), (vec![], v(1)));
        assert_eq!(needs("{\"box.watch\": true}"), (vec![], v(1)));
        // Every verb that makes a hop reads the same options, last.
        for call in [
            "proc.text(\"x\", [], {stream: true})",
            "proc.lines(\"x\", [], {stream: true})",
            "proc.json(\"x\", [], {stream: true})",
            "proc.csv(\"x\", [], {stream: true})",
            "proc.kv(\"x\", [], {stream: true})",
            "proc.shell(\"x\", {stream: true})",
            "proc.pipe([[\"x\"], [\"y\"]], {stream: true})",
            "\"x\" >> proc.run([], {stream: true})",
        ] {
            let p = parse(&format!("burn {{ {call} }}\n")).unwrap();
            assert_eq!(minimum(&p), v(13), "{call}");
        }
        // `apply_layer`'s map is its own, and a map elsewhere is a map.
        let p = parse("burn { proc.apply_layer(l, {stream: true}) }\n").unwrap();
        assert_eq!(minimum(&p), v(14));
        let p = parse("stick m = {stream: true, box: {watch: true}}\n").unwrap();
        assert!(uses(&p).is_empty());
    }

    /// `repeat` is a string's since 1.0.0 and a list's since 1.26.0. On a
    /// receiver the text does not give the kind of, the script needs the
    /// older for certain and the newer has the call whatever it meets.
    #[test]
    fn a_method_two_receivers_have_since_different_releases_has_both_readings() {
        let p = parse("pull twice(xs) { snuff xs.repeat(2) }\nexhale twice(\"ab\")\n").unwrap();
        let u = uses(&p);
        assert_eq!(u.len(), 1);
        assert_eq!(u[0].what, ".repeat()");
        assert_eq!(
            u[0].readings,
            vec![("string.repeat", FIRST), ("list.repeat", NEW)]
        );
        assert_eq!((u[0].since.clone(), u[0].at_most.clone()), (FIRST, NEW));
        assert_eq!(u[0].row(), "list.repeat");
        assert_eq!(minimum(&p), FIRST);
        assert_eq!(pin(&p), (NEW, Some("list.repeat".to_string())));

        // Every reading of `count` is new, so the script needs 1.26.0 for
        // certain, unless the receiver is a map with a function of its own.
        let p = parse("pull n(xs) { snuff xs.count(1) }\n").unwrap();
        let u = uses(&p);
        assert_eq!(
            u[0].readings,
            vec![("string.count", NEW), ("list.count", NEW)]
        );
        assert_eq!(minimum(&p), NEW);
        assert_eq!(pin(&p), (NEW, Some("list.count".to_string())));

        // A method no release added says nothing, whatever it is called on.
        assert!(found("pull n(xs) { snuff xs.len() + xs.slice(1).len() }\n").is_empty());

        // The literal and the name are two uses, each reported once.
        let p = parse("pull f(xs) { snuff xs.repeat(2) + xs.repeat(3) }\nexhale [1].repeat(2), [2].repeat(2)\n").unwrap();
        let names: Vec<String> = uses(&p).into_iter().map(|u| u.what).collect();
        assert_eq!(names, vec![".repeat()", "list.repeat"]);
        assert_eq!(minimum(&p), NEW);
    }

    #[test]
    fn a_module_function_is_told_from_a_method_by_the_module_having_it() {
        // `text.split` is a function of 1.0.0, `proc.lines` one of 1.1.0.
        assert!(found("exhale text.split(\"a,b\", \",\")\n").is_empty());
        assert_eq!(
            found("burn { stick r = proc.lines(\"ls\", []) }\n"),
            one("proc.lines", Version(1, 1, 0))
        );
        assert_eq!(
            found("exhale cig.version()\n"),
            one("cig.version", Version(1, 2, 0))
        );
        assert_eq!(found("stick f = cig.os\n"), one("cig.os", Version(1, 2, 0)));
        assert_eq!(
            found("stick f = pass.recording\n"),
            one("pass.recording", Version(1, 20, 0))
        );
        // A script's own `text` is a value like any other: `text.count`
        // is no function of the module, so it is a method call.
        let u = uses(&parse("pull n(text) { snuff text.count(\"a\") }\n").unwrap());
        assert_eq!(u[0].what, ".count()");
        // A module's name declared again at the top level is the script's.
        assert!(found("roll proc = {lines: pack() => 3}\nexhale proc.lines()\n").is_empty());
        assert_eq!(builtin_since("proc.pipe"), Version(1, 1, 0));
        assert_eq!(builtin_since("list.repeat"), NEW);
        assert_eq!(builtin_since("fs.read_text"), FIRST);
        assert_eq!(builtin_since("no.such"), FIRST);
    }

    #[test]
    fn the_second_argument_of_apply_layer_counts_too() {
        let p = parse("burn { proc.apply_layer(l) }\n").unwrap();
        assert_eq!(minimum(&p), Version(1, 12, 0));
        let p = parse("burn { proc.apply_layer(l, {home: [\".config\"]}) }\n").unwrap();
        let names: Vec<String> = uses(&p).into_iter().map(|u| u.what).collect();
        assert_eq!(
            names,
            vec!["proc.apply_layer", "proc.apply_layer(layer, {home})"]
        );
        assert_eq!(minimum(&p), Version(1, 14, 0));
        assert_eq!(
            pin(&p),
            (
                Version(1, 14, 0),
                Some("proc.apply_layer(layer, {home})".to_string())
            )
        );
    }

    /// No builtin has arrived since 1.0.0 yet. The walk is given a table
    /// with one, to hold what it does with the next.
    #[test]
    fn a_builtin_that_arrives_later_is_seen_by_its_name() {
        let later = || vec![("span", Version(1, 27, 0)), ("list.repeat", NEW)];
        let by = |source: &str| -> Vec<String> {
            uses_by(&parse(source).unwrap(), later())
                .into_iter()
                .map(|u| format!("{} {}", u.what, u.since))
                .collect()
        };
        assert_eq!(by("exhale span([1, 2])\n"), vec!["span 1.27.0"]);
        assert_eq!(by("exhale [[1], [2]].map(span)\n"), vec!["span 1.27.0"]);
        assert_eq!(
            by("exhale span([1].repeat(2))\n"),
            vec!["span 1.27.0", "list.repeat 1.26.0"]
        );
        // The script's own `span` is what it calls, on every cig.
        assert!(by("pull span(xs) { snuff 1 }\nexhale span([1, 2])\n").is_empty());
        assert!(by("stick span = pack(xs) => 1\nexhale span([1, 2])\n").is_empty());
        assert!(by("exhale len([1, 2])\n").is_empty());
    }

    #[test]
    fn the_first_of_the_newest_uses_decides_a_pin() {
        let p = parse("try { exhale 1 } finally { exhale 2 }\nexhale cig.version(), cig.os()\n")
            .unwrap();
        assert_eq!(pin(&p), (Version(1, 2, 0), Some("cig.version".to_string())));
        let p = parse("exhale 1\n").unwrap();
        assert_eq!(pin(&p), (FIRST, None));
    }
}
